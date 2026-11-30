//! Cadence spike and diagnostic tools.

mod decode;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cadence_core::config::{AudioInput, DetectionMode, Settings};
use cadence_core::engine::{Command, Engine, EngineConfig, LyricsService, Phase, Snapshot};
use cadence_core::provider::{LyricsChain, RecognizerChain};
use cadence_core::{AudioClip, AudioSource, LyricsProvider, Recognizer, SAMPLE_RATE, Track};
use clap::{Parser, Subcommand};
use tokio::sync::{mpsc, watch};

#[derive(Parser)]
#[command(name = "cadence-cli", about = "Cadence spike and diagnostic tools")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List audio devices.
    Devices,
    /// Print what the OS media session says is playing.
    Nowplaying,
    /// Compare the player's reported position with Shazam's, a few times.
    PlayerCheck {
        #[arg(long, default_value_t = 3)]
        rounds: usize,
    },
    /// Record system audio (or the mic) to a 16 kHz mono WAV.
    Capture {
        #[arg(long, default_value_t = 10.0)]
        seconds: f64,
        #[arg(long, default_value = "capture.wav")]
        out: PathBuf,
        #[arg(long)]
        mic: bool,
        /// Also send the recording to Shazam.
        #[arg(long)]
        recognize: bool,
    },
    /// Recognise a slice of an audio file.
    Recognize {
        file: PathBuf,
        #[arg(long, default_value_t = 60.0)]
        start: f64,
        #[arg(long, default_value_t = 8.0)]
        len: f64,
        /// shazam or audd (needs AUDD_API_TOKEN).
        #[arg(long, default_value = "shazam")]
        provider: String,
        #[arg(long)]
        raw: bool,
        /// Scale the audio first, e.g. 0.01 to mimic a quiet microphone.
        #[arg(long, default_value_t = 1.0)]
        gain: f32,
        /// Play the slice at this speed (0.9 = 10% slower and lower, like a
        /// "slowed" remix).
        #[arg(long, default_value_t = 1.0)]
        speed: f64,
    },
    /// Measure recognition offset accuracy: cut clips at known points and compare.
    OffsetTest {
        files: Vec<PathBuf>,
        /// Clip start points, in seconds.
        #[arg(long, value_delimiter = ',', default_value = "20,65,110,150")]
        points: Vec<f64>,
        #[arg(long, default_value_t = 8.0)]
        len: f64,
        #[arg(long, default_value = "shazam")]
        provider: String,
    },
    /// Fetch lyrics from LRCLIB.
    Lyrics {
        #[arg(long)]
        artist: String,
        #[arg(long)]
        title: String,
        #[arg(long)]
        duration: Option<f64>,
    },
    /// Simulate live listening from a file in real time and measure sync error.
    SyncTest {
        file: PathBuf,
        #[arg(long, default_value_t = 30.0)]
        start: f64,
        #[arg(long, default_value_t = 75.0)]
        seconds: f64,
        /// Jump the "playback" to --seek-to at this many seconds in.
        #[arg(long)]
        seek_at: Option<f64>,
        #[arg(long)]
        seek_to: Option<f64>,
        /// Go silent at this many seconds in, for --pause-for seconds.
        #[arg(long)]
        pause_at: Option<f64>,
        #[arg(long, default_value_t = 5.0)]
        pause_for: f64,
        /// Re-check interval.
        #[arg(long, default_value_t = 20.0)]
        recheck: f64,
        /// Switch to this file (from its start) at --next-at seconds, after a short gap.
        #[arg(long)]
        next: Option<PathBuf>,
        #[arg(long, default_value_t = 30.0)]
        next_at: f64,
        /// Play at this speed, like a slowed or sped-up remix.
        #[arg(long, default_value_t = 1.0)]
        speed: f64,
    },
    /// Listen live and print each lyric line as it is sung.
    Listen {
        #[arg(long)]
        mic: bool,
    },
}

#[tokio::main]
async fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let cli = Cli::parse();
    let r = match cli.cmd {
        Cmd::PlayerCheck { rounds } => player_check(rounds).await,
        Cmd::Nowplaying => {
            println!("{:?}", cadence_nowplaying::current());
            Ok(())
        }
        Cmd::Devices => {
            for d in cadence_audio::list_devices() {
                println!("{d}");
            }
            Ok(())
        }
        Cmd::Capture {
            seconds,
            out,
            mic,
            recognize,
        } => capture(seconds, out, mic, recognize).await,
        Cmd::Recognize {
            file,
            start,
            len,
            provider,
            raw,
            gain,
            speed,
        } => recognize_file(file, start, len, &provider, raw, gain, speed).await,
        Cmd::OffsetTest {
            files,
            points,
            len,
            provider,
        } => offset_test(files, points, len, &provider).await,
        Cmd::Lyrics {
            artist,
            title,
            duration,
        } => lyrics(artist, title, duration).await,
        Cmd::SyncTest {
            file,
            start,
            seconds,
            seek_at,
            seek_to,
            pause_at,
            pause_for,
            recheck,
            next,
            next_at,
            speed,
        } => {
            sync_test(
                file,
                start,
                seconds,
                seek_at.zip(seek_to),
                pause_at.map(|p| (p, pause_for)),
                recheck,
                next.map(|n| (n, next_at)),
                speed,
            )
            .await
        }
        Cmd::Listen { mic } => listen(mic).await,
    };
    if let Err(e) = r {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn recognizer(name: &str) -> Result<Arc<dyn Recognizer>, String> {
    match name {
        "shazam" => Ok(Arc::new(cadence_shazam::Shazam::new())),
        "audd" => {
            let token = std::env::var("AUDD_API_TOKEN").map_err(|_| "set AUDD_API_TOKEN")?;
            Ok(Arc::new(cadence_providers::audd::Audd::new(
                "https://api.audd.io/",
                &token,
            )))
        }
        other => Err(format!("unknown provider {other}")),
    }
}

fn fmt_time(s: f64) -> String {
    format!("{}:{:05.2}", (s / 60.0).floor() as i64, s % 60.0)
}

async fn capture(seconds: f64, out: PathBuf, mic: bool, recognize: bool) -> Result<(), String> {
    let input = if mic {
        AudioInput::Microphone
    } else {
        AudioInput::System
    };
    let cap = cadence_audio::Capture::start(input)?;
    println!(
        "Capturing {:?} from \"{}\" for {seconds} s…",
        input, cap.device_name
    );
    let src = cap.source();
    let t = Instant::now();
    let mut peak = 0f32;
    while t.elapsed().as_secs_f64() < seconds {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let l = src.level();
        peak = peak.max(l);
        print!(
            "\r  level {:>6.4} {}",
            l,
            "#".repeat((l * 200.0).min(40.0) as usize)
        );
        use std::io::Write;
        let _ = std::io::stdout().flush();
    }
    println!();
    // Samples delivered vs wall time: a device whose real rate differs from
    // the one it reports would make clips the wrong length.
    if let Some(all) = src.latest(cadence_audio::RING_SECONDS) {
        let wall = t.elapsed().as_secs_f64().min(cadence_audio::RING_SECONDS);
        println!(
            "  received {:.2} s of audio in {wall:.2} s",
            all.duration_secs()
        );
    }
    let clip = src
        .latest(seconds)
        .ok_or("no audio arrived from the capture stream")?;
    if let Some(e) = src.error() {
        println!("  capture reported: {e}");
    }
    std::fs::write(&out, clip.to_wav()).map_err(|e| e.to_string())?;
    println!(
        "Wrote {} ({:.1} s at {} Hz mono, rms {:.4}, peak level {:.4})",
        out.display(),
        clip.duration_secs(),
        SAMPLE_RATE,
        clip.rms(),
        peak
    );
    if clip.rms() < 0.002 {
        println!("  The recording is silent. Is something playing on the default output device?");
    }
    if recognize {
        let r = recognizer("shazam")?;
        let t = Instant::now();
        match r.recognize(&clip).await.map_err(|e| e.to_string())? {
            Some(rec) => println!(
                "Recognised: {} – {} at {} (took {} ms)",
                rec.track.artist,
                rec.track.title,
                fmt_time(rec.offset_secs),
                t.elapsed().as_millis()
            ),
            None => println!("No match."),
        }
    }
    Ok(())
}

async fn recognize_file(
    file: PathBuf,
    start: f64,
    len: f64,
    provider: &str,
    raw: bool,
    gain: f32,
    speed: f64,
) -> Result<(), String> {
    let all = decode::decode_16k_mono(&file)?;
    let mut clip = cut(&all, start, len * speed)?;
    if speed != 1.0 {
        // Pretend the 16 kHz audio was recorded at 16 kHz × speed and resample.
        clip.samples =
            cadence_core::resample::to_16k_mono(&clip.samples, (16_000.0 * speed) as u32, 1);
    }
    if gain != 1.0 {
        clip.samples.iter_mut().for_each(|s| *s *= gain);
        if std::env::var("CADENCE_NORMALIZE").is_ok() {
            clip = clip.normalized();
        }
    }
    if raw && provider == "shazam" {
        let v = cadence_shazam::Shazam::new()
            .query(&clip)
            .await
            .map_err(|e| e.to_string())?;
        println!("{}", serde_json::to_string_pretty(&v).unwrap());
        return Ok(());
    }
    let r = recognizer(provider)?;
    match r.recognize(&clip).await.map_err(|e| e.to_string())? {
        Some(rec) => {
            println!("{}", serde_json::to_string_pretty(&rec).unwrap());
            println!(
                "true end position {:.2}, reported {:.2}, error {:+.0} ms",
                start + len,
                rec.offset_secs,
                (rec.offset_secs - start - len) * 1000.0
            );
        }
        None => println!("No match."),
    }
    Ok(())
}

fn cut(all: &[f32], start: f64, len: f64) -> Result<AudioClip, String> {
    let a = (start * SAMPLE_RATE as f64) as usize;
    let b = ((start + len) * SAMPLE_RATE as f64) as usize;
    if b > all.len() {
        return Err(format!(
            "file is only {:.1} s long",
            all.len() as f64 / SAMPLE_RATE as f64
        ));
    }
    Ok(AudioClip {
        samples: all[a..b].to_vec(),
        end: Instant::now(),
    })
}

async fn offset_test(
    files: Vec<PathBuf>,
    points: Vec<f64>,
    len: f64,
    provider: &str,
) -> Result<(), String> {
    let r = recognizer(provider)?;
    let mut errors = Vec::new();
    let (mut tried, mut hits, mut wrong) = (0, 0, 0);
    let mut latencies = Vec::new();
    for f in &files {
        let all = decode::decode_16k_mono(f)?;
        let name = f
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let dur = all.len() as f64 / SAMPLE_RATE as f64;
        let mut first: Option<Track> = None;
        for &p in &points {
            if p + len > dur {
                continue;
            }
            tried += 1;
            let clip = cut(&all, p, len)?;
            let t = Instant::now();
            let res = r.recognize(&clip).await;
            latencies.push(t.elapsed().as_millis() as f64);
            match res {
                Ok(Some(rec)) => {
                    let err = rec.offset_secs - (p + len);
                    let same = first.as_ref().is_none_or(|t| t.same_song(&rec.track));
                    if !same {
                        wrong += 1;
                    }
                    first.get_or_insert(rec.track.clone());
                    hits += 1;
                    errors.push(err);
                    println!(
                        "{name:<45} @{:>6}  {:+7.0} ms  {} – {}{}",
                        fmt_time(p),
                        err * 1000.0,
                        rec.track.artist,
                        rec.track.title,
                        if same { "" } else { "  (DIFFERENT SONG)" }
                    );
                }
                Ok(None) => println!("{name:<45} @{:>6}  no match", fmt_time(p)),
                Err(e) => println!("{name:<45} @{:>6}  error: {e}", fmt_time(p)),
            }
            // Be polite to a free, unofficial endpoint.
            tokio::time::sleep(Duration::from_millis(1500)).await;
        }
    }
    let mut abs: Vec<f64> = errors.iter().map(|e| e.abs()).collect();
    abs.sort_by(f64::total_cmp);
    let pct = |q: f64| {
        abs.get(((abs.len() as f64 - 1.0) * q).round() as usize)
            .copied()
            .unwrap_or(f64::NAN)
            * 1000.0
    };
    let within = abs.iter().filter(|e| **e <= 0.2).count();
    latencies.sort_by(f64::total_cmp);
    println!(
        "\n{provider}: {hits}/{tried} clips matched ({wrong} inconsistent). Offset |error|: median {:.0} ms, p90 {:.0} ms, max {:.0} ms. Within 200 ms: {within}/{tried} ({:.0}%). Median request time {:.0} ms.",
        pct(0.5),
        pct(0.9),
        pct(1.0),
        100.0 * within as f64 / tried.max(1) as f64,
        latencies.get(latencies.len() / 2).copied().unwrap_or(0.0)
    );
    Ok(())
}

async fn lyrics(artist: String, title: String, duration: Option<f64>) -> Result<(), String> {
    let p = cadence_providers::lrclib::Lrclib::new("https://lrclib.net");
    let t = Track {
        title,
        artist,
        album: None,
        duration_secs: duration,
        isrc: None,
        cover_url: None,
        provider: "cli".into(),
        provider_track_id: None,
    };
    match p.lyrics(&t).await.map_err(|e| e.to_string())? {
        Some(l) => {
            println!(
                "source {} · synced lines {} · duration {:?} · instrumental {}",
                l.source,
                l.synced.len(),
                l.duration_secs,
                l.instrumental
            );
            for line in l.synced.iter().take(12) {
                println!("  [{}] {}", fmt_time(line.time), line.text);
            }
            if !l.is_synced() {
                println!("{}", l.plain.unwrap_or_default());
            }
        }
        None => println!("No lyrics found."),
    }
    Ok(())
}

/// Plays a decoded file into the engine in real time, as if captured.
struct FilePlayback {
    /// Pretend to be a microphone (quiet room audio).
    mic: bool,
    samples: Mutex<Vec<f32>>,
    state: Mutex<Play>,
}

struct Play {
    /// Song position (s) at `since`.
    pos: f64,
    since: Instant,
    silent_until: Option<Instant>,
}

impl FilePlayback {
    fn position(&self, now: Instant) -> f64 {
        let s = self.state.lock().unwrap();
        s.pos + (now - s.since).as_secs_f64()
    }
    fn seek(&self, to: f64) {
        let mut s = self.state.lock().unwrap();
        s.pos = to;
        s.since = Instant::now();
    }
    fn pause(&self, secs: f64) {
        let mut s = self.state.lock().unwrap();
        let now = Instant::now();
        s.pos += (now - s.since).as_secs_f64();
        s.since = now + Duration::from_secs_f64(secs);
        s.silent_until = Some(s.since);
    }
}

impl AudioSource for FilePlayback {
    fn latest(&self, secs: f64) -> Option<AudioClip> {
        let now = Instant::now();
        let s = self.state.lock().unwrap();
        let pos = s.pos + now.saturating_duration_since(s.since).as_secs_f64();
        let samples = self.samples.lock().unwrap();
        let end = ((pos * SAMPLE_RATE as f64) as usize).min(samples.len());
        let n = (secs * SAMPLE_RATE as f64) as usize;
        let mut v = samples[end.saturating_sub(n)..end].to_vec();
        if s.silent_until.is_some_and(|u| now < u) {
            v.iter_mut().for_each(|x| *x = 0.0);
        }
        Some(AudioClip {
            samples: v,
            end: now,
        })
    }

    fn is_microphone(&self) -> bool {
        self.mic
    }
}

#[allow(clippy::too_many_arguments)] // a diagnostic tool mirroring its CLI flags
async fn sync_test(
    file: PathBuf,
    start: f64,
    seconds: f64,
    seek: Option<(f64, f64)>,
    pause: Option<(f64, f64)>,
    recheck: f64,
    next: Option<(PathBuf, f64)>,
    speed: f64,
) -> Result<(), String> {
    // Harness switches (env, to keep the flag list short):
    //   CADENCE_SEEK_GAP=0.4   silence after a seek, as players do
    //   CADENCE_PLAYER=1       also feed player info like Windows media controls
    //   CADENCE_MIC_GAIN=0.02  play quietly and present as a microphone
    let env_f = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<f64>().ok());
    let seek_gap = env_f("CADENCE_SEEK_GAP").unwrap_or(0.0);
    let player = std::env::var("CADENCE_PLAYER").is_ok();
    //   CADENCE_PLAYER_SHIFT=20  the player's timeline runs 20 s ahead (a video intro)
    let player_shift = env_f("CADENCE_PLAYER_SHIFT").unwrap_or(0.0);
    let mic_gain = env_f("CADENCE_MIC_GAIN");
    let title_of = |f: &PathBuf| {
        let stem = f
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        stem.split_once(" - ")
            .map(|(_, t)| t.to_string())
            .unwrap_or(stem)
    };
    let mut title = title_of(&file);
    let mut samples = decode::decode_16k_mono(&file)?;
    if let Some(g) = mic_gain {
        samples.iter_mut().for_each(|x| *x *= g as f32);
    }
    if speed != 1.0 {
        samples = cadence_core::resample::to_16k_mono(&samples, (16_000.0 * speed) as u32, 1);
    }
    // `start` and the truth are in the original recording's time.
    let start = start / speed;
    let next = match next {
        Some((f, at)) => Some((decode::decode_16k_mono(&f)?, at, title_of(&f))),
        None => None,
    };
    let mut resume_hint_at: Option<f64> = None;
    let mut did_next = false;
    let play = Arc::new(FilePlayback {
        mic: mic_gain.is_some(),
        samples: Mutex::new(samples),
        state: Mutex::new(Play {
            pos: start,
            since: Instant::now(),
            silent_until: None,
        }),
    });
    let mut settings = Settings::default();
    // A recognition test tool: it always listens.
    settings.detection.mode = DetectionMode::Shazam;
    let cfg = EngineConfig {
        lead: 0.0,
        output_latency: 0.0,
        recheck_every: recheck,
        ..EngineConfig::default()
    };
    let engine = Engine::new(
        cfg,
        play.clone(),
        cadence_providers::recognizers(&settings),
        LyricsService {
            chain: cadence_providers::lyrics(&settings),
            cache: None,
        },
    );
    let (cmd_tx, cmd_rx) = mpsc::channel(4);
    let (tx, mut rx) = watch::channel(initial());
    let h = tokio::spawn(engine.run(cmd_rx, tx));
    let hint = |title: &str, pos: f64, playing: bool| {
        Command::NowPlaying(Some(cadence_core::engine::MediaHint {
            duration: None,
            position: Some(pos + player_shift),
            playing: Some(playing),
            at: Instant::now(),
            ..cadence_core::engine::MediaHint::titled(title, "Glass Animals")
        }))
    };
    if player {
        let _ = cmd_tx.send(hint(&title, start, true)).await;
    }
    let t0 = Instant::now();
    let mut errors: Vec<f64> = Vec::new();
    let mut synced_at = None;
    let (mut did_seek, mut did_pause) = (false, false);
    let mut last_phase = None;
    while t0.elapsed().as_secs_f64() < seconds {
        let _ = tokio::time::timeout(Duration::from_millis(250), rx.changed()).await;
        let el = t0.elapsed().as_secs_f64();
        if let Some((at, to)) = seek.filter(|_| !did_seek).filter(|(at, _)| el >= *at) {
            println!(
                "{el:6.1}s  >> seeking playback from {} to {}",
                fmt_time(play.position(Instant::now())),
                fmt_time(to)
            );
            let _ = at;
            play.seek(to);
            if seek_gap > 0.0 {
                play.pause(seek_gap);
            }
            if player {
                let _ = cmd_tx.send(hint(&title, to, true)).await;
            }
            did_seek = true;
        }
        if let Some((n, _, next_title)) = next
            .as_ref()
            .filter(|_| !did_next)
            .filter(|(_, at, _)| el >= *at)
        {
            println!("{el:6.1}s  >> next track (after a 0.6 s gap)");
            *play.samples.lock().unwrap() = n.clone();
            play.seek(0.0);
            play.pause(0.6);
            if player {
                title = next_title.clone();
                let _ = cmd_tx.send(hint(&title, 0.0, true)).await;
            }
            did_next = true;
        }
        if let Some((_, len)) = pause.filter(|_| !did_pause).filter(|(at, _)| el >= *at) {
            println!("{el:6.1}s  >> pausing playback for {len} s");
            play.pause(len);
            if player {
                let _ = cmd_tx
                    .send(hint(&title, play.position(Instant::now()), false))
                    .await;
                resume_hint_at = Some(el + len);
            }
            did_pause = true;
        }
        if let Some(r) = resume_hint_at.filter(|r| el >= *r) {
            let _ = r;
            let _ = cmd_tx
                .send(hint(&title, play.position(Instant::now()), true))
                .await;
            resume_hint_at = None;
        }
        let s: Snapshot = rx.borrow().clone();
        if last_phase != Some(s.phase) {
            println!(
                "{el:6.1}s  phase {:?}{}",
                s.phase,
                s.track
                    .as_ref()
                    .map(|t| format!(" · {} – {}", t.artist, t.title))
                    .unwrap_or_default()
            );
            if s.phase == Phase::Synced && synced_at.is_none() {
                synced_at = Some(el);
            }
            last_phase = Some(s.phase);
        }
        if s.phase == Phase::Synced
            && let Some(p) = s.position
        {
            // Snapshot position was computed when it was sent; compare at the same instant.
            let at = s.at.unwrap_or_else(Instant::now);
            let truth = play.position(at) * speed;
            errors.push(p - truth);
            if std::env::var("CADENCE_TRACE").is_ok() {
                println!(
                    "{el:6.1}s  err {:+.0} ms  age {} ms",
                    (p - truth) * 1000.0,
                    at.elapsed().as_millis()
                );
            }
        }
    }
    let _ = cmd_tx.send(Command::Shutdown).await;
    let _ = h.await;
    let n = errors.len();
    let mut abs: Vec<f64> = errors.iter().map(|e| e.abs()).collect();
    abs.sort_by(f64::total_cmp);
    let q = |x: f64| {
        abs.get(((n as f64 - 1.0) * x).round() as usize)
            .copied()
            .unwrap_or(f64::NAN)
            * 1000.0
    };
    println!(
        "\nTime to sync: {}. Samples while synced: {n}. Clock |error| vs truth: median {:.0} ms, p90 {:.0} ms, max {:.0} ms (max includes the moments right after a seek).",
        synced_at
            .map(|s| format!("{s:.1} s"))
            .unwrap_or("never".into()),
        q(0.5),
        q(0.9),
        q(1.0)
    );
    Ok(())
}

fn initial() -> Snapshot {
    Snapshot {
        phase: Phase::Listening,
        track: None,
        lyrics: None,
        lyrics_loading: false,
        position: None,
        rate: 0.0,
        level: 0.0,
        nudge_ms: 0,
        latency_ms: 0,
        problem: None,
        content_rev: 0,
        at: None,
    }
}

async fn listen(mic: bool) -> Result<(), String> {
    let mut settings = Settings::load(
        &cadence_core::config::Paths::system()
            .ok_or("no config dir")?
            .config_file,
    );
    // `listen` is the by-ear tool, whatever the app's detection mode is.
    if !settings.detection.mode.listens() {
        settings.detection.mode = DetectionMode::Shazam;
    }
    let input = if mic {
        AudioInput::Microphone
    } else {
        AudioInput::System
    };
    let cap = cadence_audio::Capture::start(input)?;
    println!(
        "Listening to \"{}\"… play some music. Ctrl+C to quit.",
        cap.device_name
    );
    let cache = cadence_core::config::Paths::system()
        .map(|p| cadence_core::cache::LyricsCache::new(p.cache_dir));
    let cfg = EngineConfig {
        output_latency: if mic {
            0.0
        } else {
            settings.sync.output_latency_ms as f64 / 1000.0
        },
        lead: settings.sync.lead_ms as f64 / 1000.0,
        nudge: settings.sync.nudge_ms as f64 / 1000.0,
        ..EngineConfig::default()
    };
    let chain: RecognizerChain = cadence_providers::recognizers(&settings);
    let lchain: LyricsChain = cadence_providers::lyrics(&settings);
    let engine = Engine::new(
        cfg,
        cap.source(),
        chain,
        LyricsService {
            chain: lchain,
            cache,
        },
    );
    let (cmd_tx, cmd_rx) = mpsc::channel(4);
    let (tx, mut rx) = watch::channel(initial());
    tokio::spawn(engine.run(cmd_rx, tx));
    // Same as the app: the player's session is the first source.
    let hint_tx = cmd_tx.clone();
    let _stop = cadence_nowplaying::watch(move |np| {
        let hint = np.map(|n| cadence_core::engine::MediaHint {
            title: n.title,
            artist: n.artist,
            album: n.album,
            duration: n.duration,
            position: n.position,
            playing: n.playing,
            at: n.at,
        });
        let _ = hint_tx.blocking_send(Command::NowPlaying(hint));
    });
    let mut last_line = None;
    let mut last_phase = None;
    let mut last_rev = u64::MAX;
    loop {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let _ = rx.has_changed();
        let s = rx.borrow_and_update().clone();
        if last_phase != Some(s.phase) {
            println!(
                "— {:?}{}",
                s.phase,
                s.problem
                    .as_ref()
                    .map(|p| format!(" ({p})"))
                    .unwrap_or_default()
            );
            last_phase = Some(s.phase);
        }
        if s.content_rev != last_rev {
            last_rev = s.content_rev;
            last_line = None;
            if let Some(t) = &s.track {
                let l = s.lyrics.as_ref().map(|l| {
                    if l.is_synced() {
                        "synced lyrics"
                    } else {
                        "plain lyrics only"
                    }
                });
                println!(
                    "♪ {} – {} ({})",
                    t.artist,
                    t.title,
                    if s.lyrics_loading {
                        "loading lyrics"
                    } else {
                        l.unwrap_or("no lyrics")
                    }
                );
            }
        }
        if let (Some(l), Some(p)) = (&s.lyrics, s.position) {
            let idx = l.line_at(p);
            if idx != last_line {
                if let Some(i) = idx {
                    println!("  [{}] {}", fmt_time(l.synced[i].time), l.synced[i].text);
                }
                last_line = idx;
            }
        }
    }
}

async fn player_check(rounds: usize) -> Result<(), String> {
    let cap = cadence_audio::Capture::start(AudioInput::System)?;
    let src = cap.source();
    let r = recognizer("shazam")?;
    tokio::time::sleep(Duration::from_secs(6)).await;
    for _ in 0..rounds {
        let clip = src.latest(5.0).ok_or("no audio")?;
        let np = cadence_nowplaying::current().ok_or("no player session")?;
        let player = np
            .position_at(clip.end)
            .ok_or("player reports no position")?;
        match r.recognize(&clip).await.map_err(|e| e.to_string())? {
            Some(rec) => println!(
                "player {:.2}s ({})  shazam {:.2}s ({})  player − shazam = {:+.0} ms",
                player,
                np.title,
                rec.offset_secs,
                rec.track.title,
                (player - rec.offset_secs) * 1000.0
            ),
            None => println!("no match"),
        }
        tokio::time::sleep(Duration::from_secs(4)).await;
    }
    Ok(())
}
