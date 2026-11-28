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
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Instant;

use cadence_core::config::AudioInput;
use cadence_core::resample::Resampler;
use cadence_core::{AudioSource, Ring};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};

/// Seconds of audio kept for recognition.
pub const RING_SECONDS: f64 = 14.0;

pub struct Capture {
    ring: Arc<Ring>,
    ctl: mpsc::Sender<Ctl>,
    thread: Option<JoinHandle<()>>,
    pub device_name: String,
    pub input: AudioInput,
}

enum Ctl {
    Stop,
    /// The device went away or the default changed: reopen on the new default.
    Reopen,
}

impl Capture {
    /// Start capturing. Returns once the stream is running (or failed to start).
    /// If the device later disappears or the default output changes, the
    /// capture thread reopens on the new default by itself.
    pub fn start(input: AudioInput) -> Result<Capture, String> {
        let ring = Arc::new(Ring::new(RING_SECONDS));
        let (ctl_tx, ctl_rx) = mpsc::channel::<Ctl>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<String, String>>();
        let r = ring.clone();
        let reopen = ctl_tx.clone();
        let thread = std::thread::Builder::new()
            .name("cadence-capture".into())
            .spawn(move || {
                let mut stream = match open(input, r.clone(), reopen.clone()) {
                    Ok((stream, name)) => {
                        let _ = ready_tx.send(Ok(name));
                        Some(stream)
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                loop {
                    match ctl_rx.recv() {
                        Ok(Ctl::Reopen) => {
                            drop(stream.take());
                            // Collapse a burst of change notifications into one reopen.
                            std::thread::sleep(std::time::Duration::from_millis(400));
                            while let Ok(c) = ctl_rx.try_recv() {
                                if matches!(c, Ctl::Stop) {
                                    return;
                                }
                            }
                            match open(input, r.clone(), reopen.clone()) {
                                Ok((s, name)) => {
                                    log::info!("capture reopened on {name}");
                                    stream = Some(s);
                                }
                                Err(e) => {
                                    log::warn!("reopen failed: {e}; retrying");
                                    r.set_error(e);
                                    let again = reopen.clone();
                                    std::thread::spawn(move || {
                                        std::thread::sleep(std::time::Duration::from_secs(2));
                                        let _ = again.send(Ctl::Reopen);
                                    });
                                }
                            }
                        }
                        Ok(Ctl::Stop) | Err(_) => return,
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        let name = ready_rx.recv().map_err(|e| e.to_string())??;
        log::info!("capturing {input:?} from {name}");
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
                let c = d
                    .default_output_config()
                    .map_err(|e| format!("Can't open system audio: {e}"))?;
                Ok((d, c))
            }
        }
    }
}

fn open(
    input: AudioInput,
    ring: Arc<Ring>,
    ctl: mpsc::Sender<Ctl>,
) -> Result<(cpal::Stream, String), String> {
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
    Ok((stream, name))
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
                K::DeviceChanged | K::DeviceNotAvailable | K::StreamInvalidated => {
                    log::info!("capture device changed: {e}");
                    let _ = ctl.send(Ctl::Reopen);
                }
                K::PermissionDenied => err_ring.set_error(
                    "Cadence isn't allowed to record audio. Allow it in your system's privacy settings.",
                ),
                _ => err_ring.set_error(format!("Audio capture stopped: {e}")),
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
