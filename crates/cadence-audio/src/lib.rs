//! Audio capture for Cadence.
//!
//! * Windows: WASAPI loopback of the default output device (cpal opens an
//!   input stream on an output device in loopback mode). No permission needed.
//! * macOS 14.6+: Core Audio process tap on the default output (cpal's
//!   loopback); macOS asks for "System Audio Recording" permission.
//! * Linux: the PulseAudio/PipeWire monitor source of the default sink.
//! * Everywhere: the default microphone, for music in the room.
//!
//! Each capture runs on its own thread that owns the cpal stream (streams are
//! not `Send` on every platform) and pushes 16 kHz mono into a shared [`Ring`].

use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cadence_core::config::AudioInput;
use cadence_core::resample::Resampler;
use cadence_core::{AudioSource, Ring};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};

/// Seconds of audio kept for recognition.
pub const RING_SECONDS: f64 = 14.0;

/// A stream that ran at least this long was healthy: its death resets the backoff.
const STABLE: Duration = Duration::from_secs(5);
/// Failed reopens in a row before the user is told (about 4 s of trying).
const FAILURES_BEFORE_TELLING: u32 = 3;
/// How often to check whether the default device moved to another endpoint.
const WATCH_EVERY: Duration = Duration::from_secs(1);

/// An open capture stream and which endpoint it is on.
struct Opened<S> {
    stream: S,
    name: String,
    /// The endpoint's id, when the platform can tell us which default it
    /// followed (Windows). Compared against the current default to notice a switch.
    id: Option<String>,
}

pub struct Capture {
    ring: Arc<Ring>,
    ctl: mpsc::Sender<Ctl>,
    thread: Option<JoinHandle<()>>,
    pub device_name: String,
    pub input: AudioInput,
}

enum Ctl {
    Stop,
    /// The stream died, the device went away or the default changed: reopen
    /// on whatever the default is now.
    Reopen,
}

impl Capture {
    /// Start capturing; fails if the stream can't be opened right now.
    /// Once running, the capture survives device changes (see [`Capture::start_or_retry`]).
    pub fn start(input: AudioInput) -> Result<Capture, String> {
        Self::spawn(input, false)
    }

    /// Like [`Capture::start`], but if no stream can be opened yet (device
    /// asleep, Bluetooth still connecting) keep trying in the background
    /// instead of failing. Only fails if the capture thread can't be created.
    pub fn start_or_retry(input: AudioInput) -> Result<Capture, String> {
        Self::spawn(input, true)
    }

    fn spawn(input: AudioInput, retry_first: bool) -> Result<Capture, String> {
        let ring = Arc::new(Ring::new(RING_SECONDS));
        let (ctl_tx, ctl_rx) = mpsc::channel::<Ctl>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<String, String>>();
        let r = ring.clone();
        let reopen = ctl_tx.clone();
        let thread = std::thread::Builder::new()
            .name("cadence-capture".into())
            .spawn(move || match open(input, r.clone(), reopen.clone()) {
                Ok(o) => {
                    let _ = ready_tx.send(Ok(o.name.clone()));
                    supervise(
                        input,
                        &r,
                        ctl_rx,
                        Some(o),
                        || open(input, r.clone(), reopen.clone()),
                        || default_id(input),
                    );
                }
                Err(e) if retry_first => {
                    log::warn!("capture couldn't start ({e}); retrying");
                    let _ = ready_tx.send(Ok(String::new()));
                    supervise(
                        input,
                        &r,
                        ctl_rx,
                        None,
                        || open(input, r.clone(), reopen.clone()),
                        || default_id(input),
                    );
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                }
            })
            .map_err(|e| e.to_string())?;
        let name = match ready_rx.recv().map_err(|e| e.to_string())? {
            Ok(n) => n,
            Err(e) => {
                let _ = thread.join();
                return Err(friendly_start_error(input, &e));
            }
        };
        if !name.is_empty() {
            log::info!("capturing {input:?} from {name}");
        }
        Ok(Capture {
            ring,
            ctl: ctl_tx,
            thread: Some(thread),
            device_name: name,
            input,
        })
    }

    pub fn source(&self) -> Arc<dyn AudioSource> {
        self.ring.clone()
    }

    pub fn ring(&self) -> Arc<Ring> {
        self.ring.clone()
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.ctl.send(Ctl::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// How long to wait before the next reopen after `failures` bad attempts in a row.
fn backoff(failures: u32) -> Duration {
    match failures {
        // A device change usually arrives as a burst of notifications: let it settle.
        0 => Duration::from_millis(400),
        n => Duration::from_millis(500u64 << (n - 1).min(5)).min(Duration::from_secs(10)),
    }
}

/// Owns the stream for the life of the capture: whenever it dies or the
/// default device moves to another endpoint, reopen on the current default,
/// backing off while that keeps failing. Never gives up; returns only on Stop.
///
/// `default_id` names the current default endpoint (None where the platform
/// can't say); it's checked every [`WATCH_EVERY`] because streams are opened
/// on the concrete endpoint, which doesn't follow the default by itself.
fn supervise<S>(
    input: AudioInput,
    ring: &Ring,
    ctl: mpsc::Receiver<Ctl>,
    opened: Option<Opened<S>>,
    mut open: impl FnMut() -> Result<Opened<S>, String>,
    mut default_id: impl FnMut() -> Option<String>,
) {
    let start_failed = opened.is_none();
    let (mut stream, mut device, mut id) = match opened {
        Some(o) => (Some(o.stream), o.name, o.id),
        None => (None, String::new(), None),
    };
    let mut opened_at = Instant::now();
    let mut failures: u32 = u32::from(start_failed);
    // When set, reopen at this instant.
    let mut due: Option<Instant> = start_failed.then(|| Instant::now() + backoff(failures));
    loop {
        let wait = due.map_or(WATCH_EVERY, |at| {
            at.saturating_duration_since(Instant::now())
        });
        let msg = match ctl.recv_timeout(wait) {
            Ok(m) => Some(m),
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => None,
        };
        match msg {
            Some(Ctl::Stop) => return,
            Some(Ctl::Reopen) => {
                // Already scheduled: this is part of the same burst.
                if due.is_some() {
                    continue;
                }
                if stream.take().is_some() {
                    if opened_at.elapsed() < STABLE {
                        // It died soon after opening: don't spin on a broken device.
                        failures += 1;
                        if failures >= FAILURES_BEFORE_TELLING {
                            ring.set_error(lost_device(input, &device));
                        }
                    } else {
                        failures = 0;
                    }
                }
                due = Some(Instant::now() + backoff(failures));
            }
            // Nothing due: just see whether the default moved elsewhere.
            None if due.is_none() => {
                let Some(current) = id.as_ref() else { continue };
                if let Some(now) = default_id().filter(|now| now != current) {
                    log::info!("default output changed to {now}; following it");
                    stream = None;
                    failures = 0;
                    due = Some(Instant::now() + backoff(0));
                }
            }
            None => {
                due = None;
                match open() {
                    Ok(o) => {
                        log::info!("capture reopened on {}", o.name);
                        ring.clear_error();
                        stream = Some(o.stream);
                        opened_at = Instant::now();
                        device = o.name;
                        id = o.id;
                    }
                    Err(e) => {
                        failures += 1;
                        log::warn!("capture reopen failed (attempt {failures}): {e}");
                        if failures >= FAILURES_BEFORE_TELLING {
                            ring.set_error(lost_device(input, &device));
                        }
                        due = Some(Instant::now() + backoff(failures));
                    }
                }
            }
        }
    }
}

/// What to tell the user while capture keeps failing. Short, so it fits the
/// compact window; the OS detail goes to the log.
fn lost_device(input: AudioInput, device: &str) -> String {
    match (input, device.is_empty()) {
        (AudioInput::Microphone, _) => "Can't reach the microphone. Retrying…".into(),
        (AudioInput::System, true) => "Can't hear your speakers. Retrying…".into(),
        (AudioInput::System, false) => format!("Lost {device}. Retrying…"),
    }
}

fn friendly_start_error(input: AudioInput, raw: &str) -> String {
    log::warn!("capture failed to start: {raw}");
    match input {
        AudioInput::Microphone => "Couldn't open the microphone.".into(),
        AudioInput::System => "Couldn't listen to your speakers.".into(),
    }
}

fn host() -> cpal::Host {
    #[cfg(target_os = "linux")]
    {
        if let Ok(h) = cpal::host_from_id(cpal::HostId::PulseAudio) {
            return h;
        }
    }
    cpal::default_host()
}

fn describe(d: &cpal::Device) -> String {
    d.description()
        .map(|x| x.name().to_string())
        .or_else(|_| d.id().map(|i| i.to_string()))
        .unwrap_or_else(|_| "unknown device".into())
}

fn is_bluetooth(d: &cpal::Device) -> bool {
    let Ok(desc) = d.description() else {
        return false;
    };
    if desc.interface_type() == cpal::InterfaceType::Bluetooth {
        return true;
    }
    // Bluetooth LE Audio and some drivers don't report it; the name often does.
    let n = desc.name().to_lowercase();
    n.contains("bluetooth") || n.contains("airpods") || n.contains("hands-free")
}

fn pick_device(
    input: AudioInput,
    host: &cpal::Host,
) -> Result<(cpal::Device, cpal::SupportedStreamConfig), String> {
    match input {
        AudioInput::Microphone => {
            let d = host.default_input_device().ok_or("No microphone found")?;
            let d = concrete(host, d);
            let c = d
                .default_input_config()
                .map_err(|e| format!("Microphone unavailable: {e}"))?;
            Ok((d, c))
        }
        AudioInput::System => {
            #[cfg(target_os = "linux")]
            {
                // The monitor of the default sink is an ordinary input device.
                let sink = host
                    .default_output_device()
                    .and_then(|d| d.id().ok())
                    .map(|i| i.to_string());
                let monitors: Vec<cpal::Device> = host
                    .input_devices()
                    .map_err(|e| e.to_string())?
                    .filter(|d| d.id().is_ok_and(|i| i.to_string().ends_with(".monitor")))
                    .collect();
                let chosen = monitors
                    .iter()
                    .find(|d| {
                        sink.as_ref().is_some_and(|s| {
                            d.id().is_ok_and(|i| i.to_string().contains(s.as_str()))
                        })
                    })
                    .or(monitors.first())
                    .cloned()
                    .ok_or("No PulseAudio/PipeWire monitor source found for system audio")?;
                let c = chosen.default_input_config().map_err(|e| e.to_string())?;
                Ok((chosen, c))
            }
            #[cfg(not(target_os = "linux"))]
            {
                let d = host
                    .default_output_device()
                    .ok_or("No output device found")?;
                let d = concrete(host, d);
                let c = d
                    .default_output_config()
                    .map_err(|e| format!("Can't open system audio: {e}"))?;
                Ok((d, c))
            }
        }
    }
}

/// On Windows, swap cpal's "whatever is the default" device for the endpoint
/// that is the default right now.
///
/// cpal's default-device handle activates through ActivateAudioInterfaceAsync
/// and watches for default changes with a callback that initialises COM as
/// single-threaded on a Windows thread-pool thread. After a speaker switch
/// that can leave pool threads in the wrong COM mode, and then every activation
/// fails with RPC_E_CHANGED_MODE until the app restarts (seen 2026-12-05). A concrete endpoint
/// opens with a plain IMMDevice::Activate, and `supervise` follows the
/// default itself.
fn concrete(host: &cpal::Host, default: cpal::Device) -> cpal::Device {
    #[cfg(windows)]
    {
        let Ok(want) = default.id() else {
            return default;
        };
        let all = if default.supports_output() {
            host.output_devices()
        } else {
            host.input_devices()
        };
        if let Some(d) = all
            .ok()
            .and_then(|mut ds| ds.find(|d| d.id().is_ok_and(|i| i == want)))
        {
            return d;
        }
        default
    }
    #[cfg(not(windows))]
    {
        let _ = host;
        default
    }
}

/// The id of the current default endpoint for `input`, where we open
/// concrete endpoints and so must follow the default ourselves (Windows).
fn default_id(input: AudioInput) -> Option<String> {
    if !cfg!(windows) {
        return None;
    }
    let h = host();
    let d = match input {
        AudioInput::System => h.default_output_device(),
        AudioInput::Microphone => h.default_input_device(),
    }?;
    d.id().ok().map(|i| i.to_string())
}

fn open(
    input: AudioInput,
    ring: Arc<Ring>,
    ctl: mpsc::Sender<Ctl>,
) -> Result<Opened<cpal::Stream>, String> {
    let host = host();
    let (device, cfg) = pick_device(input, &host)?;
    let name = describe(&device);
    let bt = is_bluetooth(&device);
    ring.set_bluetooth(input == AudioInput::System && bt);
    ring.set_microphone(input == AudioInput::Microphone);
    if bt {
        log::info!("{name} is Bluetooth; compensating for its extra delay");
    }
    let fmt = cfg.sample_format();
    let sc: cpal::StreamConfig = cfg.into();
    let stream = match fmt {
        SampleFormat::F32 => build::<f32>(&device, &sc, ring, ctl.clone()),
        SampleFormat::I16 => build::<i16>(&device, &sc, ring, ctl.clone()),
        SampleFormat::I32 => build::<i32>(&device, &sc, ring, ctl.clone()),
        SampleFormat::U16 => build::<u16>(&device, &sc, ring, ctl.clone()),
        SampleFormat::I8 => build::<i8>(&device, &sc, ring, ctl.clone()),
        other => return Err(format!("Unsupported sample format {other}")),
    }
    .map_err(|e| format!("Couldn't start capture on {name}: {e}"))?;
    stream
        .play()
        .map_err(|e| format!("Couldn't start capture on {name}: {e}"))?;
    let id = cfg!(windows)
        .then(|| device.id().ok().map(|i| i.to_string()))
        .flatten();
    Ok(Opened { stream, name, id })
}

fn build<T>(
    device: &cpal::Device,
    sc: &cpal::StreamConfig,
    ring: Arc<Ring>,
    ctl: mpsc::Sender<Ctl>,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample + Send + 'static,
    f32: FromSample<T>,
{
    let mut rs = Resampler::new(sc.sample_rate, sc.channels);
    let mut conv: Vec<f32> = Vec::new();
    let mut out: Vec<f32> = Vec::new();
    let err_ring = ring.clone();
    device.build_input_stream::<T, _, _>(
        *sc,
        move |data: &[T], _| {
            conv.clear();
            conv.extend(data.iter().map(|s| s.to_sample::<f32>()));
            out.clear();
            rs.process(&conv, &mut out);
            ring.push(&out, Instant::now());
        },
        move |e: cpal::Error| {
            use cpal::ErrorKind as K;
            match e.kind() {
                // Glitches, not failures.
                K::Xrun | K::RealtimeDenied => log::debug!("capture: {e}"),
                K::PermissionDenied => err_ring.set_error(
                    "Cadence isn't allowed to record audio. Allow it in your system's privacy settings.",
                ),
                // Anything else ends the stream (on WASAPI the stream thread
                // exits after reporting it). Bluetooth switching profiles, for
                // one, surfaces as AUDCLNT_E_WRONG_ENDPOINT_TYPE. Open a fresh
                // stream instead of going quiet.
                kind => {
                    log::warn!("capture stream stopped ({kind:?}): {e}; reopening");
                    let _ = ctl.send(Ctl::Reopen);
                }
            }
        },
        None,
    )
}

/// Names of devices, for diagnostics.
pub fn list_devices() -> Vec<String> {
    let h = host();
    let mut v = vec![format!("host: {:?}", h.id())];
    if let Some(d) = h.default_output_device() {
        let bt = if is_bluetooth(&d) { " (Bluetooth)" } else { "" };
        v.push(format!("default output: {}{bt}", describe(&d)));
    }
    if let Some(d) = h.default_input_device() {
        v.push(format!("default input: {}", describe(&d)));
    }
    if let Ok(ds) = h.input_devices() {
        for d in ds {
            v.push(format!(
                "input: {} [{}]",
                describe(&d),
                d.id().map(|i| i.to_string()).unwrap_or_default()
            ));
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Runs `supervise` with a scripted opener: `true` opens a fake stream on
    /// whatever `default` holds, `false` (or running out of script) fails like
    /// WASAPI does. Returns the control channel, the ring, the open-attempt
    /// counter, the settable default endpoint id and the thread.
    #[allow(clippy::type_complexity)]
    fn harness(
        script: Vec<bool>,
        start_open: bool,
    ) -> (
        mpsc::Sender<Ctl>,
        Arc<Ring>,
        Arc<AtomicUsize>,
        Arc<std::sync::Mutex<String>>,
        JoinHandle<()>,
    ) {
        let ring = Arc::new(Ring::new(1.0));
        let (tx, rx) = mpsc::channel();
        let tries = Arc::new(AtomicUsize::new(0));
        let default = Arc::new(std::sync::Mutex::new("speaker-1".to_string()));
        let (r, t, d1, d2) = (
            ring.clone(),
            tries.clone(),
            default.clone(),
            default.clone(),
        );
        let h = std::thread::spawn(move || {
            let mut script = script.into_iter();
            let fake = |id: String| Opened {
                stream: (),
                name: "Speaker".to_string(),
                id: Some(id),
            };
            let opened = start_open.then(|| fake("speaker-1".into()));
            supervise(
                AudioInput::System,
                &r,
                rx,
                opened,
                || {
                    t.fetch_add(1, Ordering::SeqCst);
                    match script.next() {
                        Some(true) => Ok(fake(d1.lock().unwrap().clone())),
                        _ => Err("OS Error -2004287485".to_string()),
                    }
                },
                || Some(d2.lock().unwrap().clone()),
            );
        });
        (tx, ring, tries, default, h)
    }

    fn ms(n: u64) {
        std::thread::sleep(Duration::from_millis(n));
    }

    #[test]
    fn backoff_grows_and_caps() {
        assert_eq!(backoff(0), Duration::from_millis(400));
        assert_eq!(backoff(1), Duration::from_millis(500));
        assert_eq!(backoff(2), Duration::from_secs(1));
        assert_eq!(backoff(4), Duration::from_secs(4));
        assert_eq!(backoff(30), Duration::from_secs(10));
    }

    #[test]
    fn a_dead_stream_is_reopened_once_per_burst() {
        let (tx, ring, t, _, h) = harness(vec![true], true);
        for _ in 0..5 {
            tx.send(Ctl::Reopen).unwrap();
        }
        ms(700);
        assert_eq!(t.load(Ordering::SeqCst), 1);
        assert_eq!(ring.error(), None);
        tx.send(Ctl::Stop).unwrap();
        h.join().unwrap();
    }

    #[test]
    fn keeps_retrying_tells_the_user_plainly_then_recovers() {
        // The stream dies right after opening, so it counts as one failure:
        // reopens at 0.5 s and 1.5 s fail, the one at 3.5 s succeeds.
        let (tx, ring, t, _, h) = harness(vec![false, false, true], true);
        tx.send(Ctl::Reopen).unwrap();
        ms(1000);
        assert_eq!(t.load(Ordering::SeqCst), 1);
        assert_eq!(ring.error(), None, "a short glitch shouldn't alarm anyone");
        ms(1000);
        assert_eq!(t.load(Ordering::SeqCst), 2);
        let msg = ring.error().expect("told after repeated failures");
        assert_eq!(msg, "Lost Speaker. Retrying…");
        ms(1900);
        assert_eq!(t.load(Ordering::SeqCst), 3);
        assert_eq!(ring.error(), None, "recovered");
        tx.send(Ctl::Stop).unwrap();
        h.join().unwrap();
    }

    #[test]
    fn a_failed_start_retries_in_the_background() {
        let (tx, ring, t, _, h) = harness(vec![true], false);
        ms(800);
        assert_eq!(t.load(Ordering::SeqCst), 1);
        assert_eq!(ring.error(), None);
        tx.send(Ctl::Stop).unwrap();
        h.join().unwrap();
    }

    #[test]
    fn stop_interrupts_a_pending_retry() {
        let (tx, _ring, t, _, h) = harness(vec![], true);
        tx.send(Ctl::Reopen).unwrap();
        ms(50);
        let at = Instant::now();
        tx.send(Ctl::Stop).unwrap();
        h.join().unwrap();
        assert!(at.elapsed() < Duration::from_millis(200));
        assert_eq!(t.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn follows_the_default_to_a_new_speaker() {
        let (tx, ring, t, default, h) = harness(vec![true], true);
        ms(1200);
        assert_eq!(t.load(Ordering::SeqCst), 0, "same default: leave it alone");
        *default.lock().unwrap() = "speaker-2".into();
        ms(1700);
        assert_eq!(t.load(Ordering::SeqCst), 1, "reopened on the new default");
        ms(1200);
        assert_eq!(t.load(Ordering::SeqCst), 1, "and stays there");
        assert_eq!(ring.error(), None);
        tx.send(Ctl::Stop).unwrap();
        h.join().unwrap();
    }
}
