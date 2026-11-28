//! The listening engine: decides when to recognise, keeps the clock, fetches
//! lyrics, and publishes a [`Snapshot`] for whatever draws the UI.
//!
//! Phases: Listening → Identifying → Synced ⇄ Paused, with NotFound when
//! recognition gives up. Recognition and lyrics calls run as background tasks
//! so the loop never blocks.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::sync::{mpsc, watch};

use crate::audio::{AudioClip, AudioSource};
use crate::cache::{Cached, LyricsCache};
use crate::clock::{Correction, SyncClock};
use crate::lrc::Lyrics;
use crate::provider::{LyricsChain, ProviderError, RecognizerChain};
use crate::types::{Recognition, Track};

/// Timings, in seconds. Defaults follow the plan; tests shrink them.
#[derive(Clone, Debug)]
pub struct EngineConfig {
    /// Continuous sound needed before the first attempt.
    pub first_clip: f64,
    /// Longest clip ever sent.
    pub max_clip: f64,
    /// Extra waits before the 2nd and 3rd attempt (so attempts at ~8, 12, 20 s).
    pub retry_delays: Vec<f64>,
    /// After giving up, try again this long later if the music continues.
    pub not_found_cooldown: f64,
    pub recheck_every: f64,
    pub recheck_clip: f64,
    /// Below this RMS counts as silence.
    pub silence_rms: f32,
    /// Silence this long pauses the clock.
    pub pause_after: f64,
    /// Paused this long drops the song and goes back to listening.
    pub forget_after: f64,
    /// Wait after a rate-limit answer.
    pub rate_limit_backoff: f64,
    pub tick: Duration,
    pub lead: f64,
    pub output_latency: f64,
    pub nudge: f64,
}

impl Default for EngineConfig {
    fn default() -> Self {
        EngineConfig {
            first_clip: 8.0,
            max_clip: 12.0,
            retry_delays: vec![4.0, 8.0],
            not_found_cooldown: 30.0,
            recheck_every: 45.0,
            recheck_clip: 6.0,
            silence_rms: 0.002,
            pause_after: 1.2,
            forget_after: 30.0,
            rate_limit_backoff: 20.0,
            tick: Duration::from_millis(100),
            lead: 0.15,
            output_latency: 0.03,
            nudge: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Listening,
    Identifying,
    Synced,
    Paused,
    NotFound,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub phase: Phase,
    pub track: Option<Track>,
    pub lyrics: Option<Arc<Lyrics>>,
    /// True while lyrics for `track` are being fetched.
    pub lyrics_loading: bool,
    /// Where to draw, in song seconds, at the moment this snapshot was made:
    /// clock − output latency + lead + nudge.
    pub position: Option<f64>,
    /// Song seconds per second; 0 when paused. The UI extrapolates with it.
    pub rate: f64,
    pub level: f32,
    pub nudge_ms: i64,
    /// A problem worth telling the user about (offline, capture failed).
    pub problem: Option<String>,
    /// Bumps whenever track or lyrics change, so a UI can skip re-rendering.
    pub content_rev: u64,
    /// When `position` was computed (monotonic). Not serialised: a UI uses
    /// its own receipt time.
    #[serde(skip)]
    pub at: Option<Instant>,
}

pub enum Command {
    /// Forget the song and listen again now.
    Retry,
    /// Shift timing by this many ms (positive = lyrics earlier).
    Nudge(i64),
    SetNudge(i64),
    /// Swap the audio input (system ⇄ microphone).
    SetSource(Arc<dyn AudioSource>, f64),
    Shutdown,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Purpose {
    Initial,
    Recheck,
}

struct Outcome {
    purpose: Purpose,
    clip_end: Instant,
    result: Result<Option<Recognition>, ProviderError>,
}

struct Current {
    track: Track,
    clock: SyncClock,
    lyrics: Option<Arc<Lyrics>>,
    lyrics_loading: bool,
    misses: u32,
}

pub struct LyricsService {
    pub chain: LyricsChain,
    pub cache: Option<LyricsCache>,
}

impl LyricsService {
    pub async fn get(&self, track: &Track) -> Result<Option<Lyrics>, ProviderError> {
        if let Some(c) = &self.cache {
            match c.get(track) {
                Cached::Hit(l) => return Ok(Some(l)),
                Cached::KnownMiss => return Ok(None),
                Cached::Unknown => {}
            }
        }
        let mut found = self.chain.lyrics(track).await?;
        if let Some(l) = &mut found {
            // Timings for a different cut of the song are worse than none.
            if let (Some(a), Some(b)) = (track.duration_secs, l.duration_secs)
                && (a - b).abs() > 3.0
                && l.is_synced()
            {
                log::info!("lyrics timed for {b:.0}s but track is {a:.0}s; showing plain");
                if l.plain.is_none() {
                    l.plain = Some(
                        l.synced
                            .iter()
                            .map(|x| x.text.as_str())
                            .collect::<Vec<_>>()
                            .join("\n"),
                    );
                }
                l.synced.clear();
            }
        }
        if let Some(c) = &self.cache {
            c.put(track, found.as_ref());
        }
        Ok(found)
    }
}

pub struct Engine {
    cfg: EngineConfig,
    source: Arc<dyn AudioSource>,
    recognizers: Arc<RecognizerChain>,
    lyrics: Arc<LyricsService>,
    t0: Instant,
    phase: Phase,
    current: Option<Current>,
    sound_since: Option<Instant>,
    silent_since: Option<Instant>,
    attempts: usize,
    next_attempt: Instant,
    in_flight: bool,
    last_check: Instant,
    problem: Option<String>,
    content_rev: u64,
    results_tx: mpsc::UnboundedSender<Outcome>,
    results_rx: mpsc::UnboundedReceiver<Outcome>,
    lyrics_tx: mpsc::UnboundedSender<(String, Result<Option<Lyrics>, ProviderError>)>,
    lyrics_rx: mpsc::UnboundedReceiver<(String, Result<Option<Lyrics>, ProviderError>)>,
}

impl Engine {
    pub fn new(
        cfg: EngineConfig,
        source: Arc<dyn AudioSource>,
        recognizers: RecognizerChain,
        lyrics: LyricsService,
    ) -> Self {
        let now = Instant::now();
        let (results_tx, results_rx) = mpsc::unbounded_channel();
        let (lyrics_tx, lyrics_rx) = mpsc::unbounded_channel();
        Engine {
            cfg,
            source,
            recognizers: Arc::new(recognizers),
            lyrics: Arc::new(lyrics),
            t0: now,
            phase: Phase::Listening,
            current: None,
            sound_since: None,
            silent_since: Some(now),
            attempts: 0,
            next_attempt: now,
            in_flight: false,
            last_check: now,
            problem: None,
            content_rev: 0,
            results_tx,
            results_rx,
            lyrics_tx,
            lyrics_rx,
        }
    }

    fn secs(&self, t: Instant) -> f64 {
        t.saturating_duration_since(self.t0).as_secs_f64()
    }

    pub async fn run(mut self, mut cmds: mpsc::Receiver<Command>, out: watch::Sender<Snapshot>) {
        let mut tick = tokio::time::interval(self.cfg.tick);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut last_pub = Instant::now();
        let mut last_key = None;
        loop {
            tokio::select! {
                _ = tick.tick() => self.tick(Instant::now()),
                Some(o) = self.results_rx.recv() => self.on_recognition(o, Instant::now()),
                Some((id, r)) = self.lyrics_rx.recv() => self.on_lyrics(id, r),
                c = cmds.recv() => match c {
                    None | Some(Command::Shutdown) => return,
                    Some(c) => self.command(c, Instant::now()),
                },
            }
            let snap = self.snapshot(Instant::now());
            let key = (
                snap.phase,
                snap.content_rev,
                snap.nudge_ms,
                snap.problem.clone(),
                snap.rate == 0.0,
            );
            // Publish on any visible change, and at 4 Hz so the meter moves and the UI's clock stays honest.
            if Some(&key) != last_key.as_ref() || last_pub.elapsed() >= Duration::from_millis(250) {
                last_key = Some(key);
                last_pub = Instant::now();
                if out.send(snap).is_err() {
                    return;
                }
            }
        }
    }

    pub fn snapshot(&self, now: Instant) -> Snapshot {
        let c = self.current.as_ref();
        let playing = self.phase == Phase::Synced;
        Snapshot {
            phase: self.phase,
            track: c.map(|c| c.track.clone()),
            lyrics: c.and_then(|c| c.lyrics.clone()),
            lyrics_loading: c.is_some_and(|c| c.lyrics_loading),
            position: c.map(|c| {
                c.clock.position(self.secs(now)) - self.cfg.output_latency
                    + self.cfg.lead
                    + self.cfg.nudge
            }),
            rate: if playing {
                c.map_or(0.0, |c| c.clock.rate())
            } else {
                0.0
            },
            level: self.source.level(),
            nudge_ms: (self.cfg.nudge * 1000.0).round() as i64,
            problem: self.problem.clone().or_else(|| self.source.error()),
            content_rev: self.content_rev,
            at: Some(now),
        }
    }

    fn command(&mut self, c: Command, now: Instant) {
        match c {
            Command::Retry => self.reset_listening(now),
            Command::Nudge(ms) => self.cfg.nudge += ms as f64 / 1000.0,
            Command::SetNudge(ms) => self.cfg.nudge = ms as f64 / 1000.0,
            Command::SetSource(s, latency) => {
                self.source = s;
                self.cfg.output_latency = latency;
                self.reset_listening(now);
            }
            Command::Shutdown => {}
        }
    }

    fn reset_listening(&mut self, now: Instant) {
        if self.current.take().is_some() {
            self.content_rev += 1;
        }
        self.phase = Phase::Listening;
        self.attempts = 0;
        self.next_attempt = now;
        self.problem = None;
    }

    pub fn tick(&mut self, now: Instant) {
        let silent = self.source.level() < self.cfg.silence_rms;
        if silent {
            self.sound_since = None;
            self.silent_since.get_or_insert(now);
        } else {
            if self.sound_since.is_none()
                && matches!(self.phase, Phase::NotFound | Phase::Listening)
            {
                // New sound after silence: start fresh.
                self.attempts = 0;
                self.next_attempt = now;
            }
            self.sound_since.get_or_insert(now);
            self.silent_since = None;
        }
        let sound_for = self.sound_since.map_or(0.0, |s| (now - s).as_secs_f64());
        let silent_for = self.silent_since.map_or(0.0, |s| (now - s).as_secs_f64());

        match self.phase {
            Phase::Listening | Phase::NotFound | Phase::Identifying => {
                if !self.in_flight && sound_for >= self.cfg.first_clip && now >= self.next_attempt {
                    let len = sound_for.min(self.cfg.max_clip);
                    self.start(Purpose::Initial, len);
                    self.phase = Phase::Identifying;
                } else if !self.in_flight
                    && self.phase == Phase::Identifying
                    && silent_for > self.cfg.pause_after
                {
                    self.phase = Phase::Listening;
                }
            }
            Phase::Synced => {
                let t = self.secs(now);
                let silence_started = self.silent_since.map(|s| self.secs(s));
                let cur = self.current.as_mut().unwrap();
                let end = cur
                    .track
                    .duration_secs
                    .or(cur.lyrics.as_ref().and_then(|l| l.duration_secs));
                if end.is_some_and(|d| cur.clock.position(t) > d + 2.0) {
                    self.reset_listening(now);
                } else if silent_for >= self.cfg.pause_after {
                    cur.clock.pause(silence_started.unwrap_or(t));
                    self.phase = Phase::Paused;
                } else if !self.in_flight
                    && (now - self.last_check).as_secs_f64() >= self.cfg.recheck_every
                    && sound_for >= self.cfg.recheck_clip
                {
                    self.start(Purpose::Recheck, self.cfg.recheck_clip);
                }
            }
            Phase::Paused => {
                if !silent {
                    let t = self.secs(now);
                    self.current.as_mut().unwrap().clock.resume(t);
                    self.phase = Phase::Synced;
                    // Confirm position once enough fresh audio exists, since
                    // the user may have seeked while paused.
                    self.last_check = now
                        - Duration::from_secs_f64(
                            (self.cfg.recheck_every - self.cfg.recheck_clip).max(0.0),
                        );
                } else if silent_for >= self.cfg.forget_after {
                    self.reset_listening(now);
                }
            }
        }
    }

    fn start(&mut self, purpose: Purpose, secs: f64) {
        let Some(clip) = self.source.latest(secs) else {
            return;
        };
        self.in_flight = true;
        self.last_check = Instant::now();
        let tx = self.results_tx.clone();
        let rec = self.recognizers.clone();
        tokio::spawn(async move {
            let clip: AudioClip = clip;
            let result = rec.recognize(&clip).await;
            let _ = tx.send(Outcome {
                purpose,
                clip_end: clip.end,
                result,
            });
        });
    }

    fn on_recognition(&mut self, o: Outcome, now: Instant) {
        self.in_flight = false;
        let t = self.secs(o.clip_end);
        match o.result {
            Ok(Some(rec)) => {
                self.problem = None;
                let same = self
                    .current
                    .as_ref()
                    .is_some_and(|c| c.track.same_song(&rec.track));
                if same {
                    let c = self.current.as_mut().unwrap();
                    c.misses = 0;
                    match c.clock.observe(rec.offset_secs, t) {
                        Correction::Fold { error } => {
                            log::debug!("recheck error {:+.0} ms", error * 1000.0)
                        }
                        Correction::Seek { error } => log::info!("seek detected ({error:+.1} s)"),
                    }
                    if self.phase != Phase::Paused {
                        self.phase = Phase::Synced;
                    }
                } else {
                    log::info!(
                        "recognised {} – {} at {:.2}s via {}",
                        rec.track.artist,
                        rec.track.title,
                        rec.offset_secs,
                        rec.track.provider
                    );
                    let id = rec.track.identity();
                    let track = rec.track.clone();
                    self.current = Some(Current {
                        track: rec.track,
                        clock: SyncClock::new(rec.offset_secs, t),
                        lyrics: None,
                        lyrics_loading: true,
                        misses: 0,
                    });
                    self.content_rev += 1;
                    self.phase = Phase::Synced;
                    self.last_check = now;
                    let svc = self.lyrics.clone();
                    let tx = self.lyrics_tx.clone();
                    tokio::spawn(async move {
                        let r = svc.get(&track).await;
                        let _ = tx.send((id, r));
                    });
                }
                self.attempts = 0;
            }
            Ok(None) | Err(_) => {
                if let Err(e) = &o.result {
                    self.problem = Some(match e {
                        ProviderError::RateLimited(_) => {
                            "Recognition is rate limited for now. Trying again shortly.".into()
                        }
                        _ => "Can't reach the recognition service. Check your connection.".into(),
                    });
                }
                if matches!(o.result, Err(ProviderError::RateLimited(_))) {
                    // Back off without using up attempts; the free endpoint
                    // throttles bursts (seen after ~20 requests in a minute).
                    let wait = Duration::from_secs_f64(self.cfg.rate_limit_backoff);
                    self.next_attempt = now + wait;
                    self.last_check = now + wait;
                    return;
                }
                match o.purpose {
                    Purpose::Initial => {
                        if self.attempts < self.cfg.retry_delays.len() {
                            self.next_attempt =
                                now + Duration::from_secs_f64(self.cfg.retry_delays[self.attempts]);
                            self.attempts += 1;
                        } else {
                            self.phase = Phase::NotFound;
                            self.attempts = 0;
                            self.next_attempt =
                                now + Duration::from_secs_f64(self.cfg.not_found_cooldown);
                        }
                    }
                    Purpose::Recheck => {
                        if let Some(c) = self.current.as_mut() {
                            c.misses += u32::from(o.result.is_ok());
                            // Three unrecognisable checks in a row: the song changed to something unknown.
                            if c.misses >= 3 {
                                self.reset_listening(now);
                            }
                        }
                    }
                }
            }
        }
    }

    fn on_lyrics(&mut self, id: String, r: Result<Option<Lyrics>, ProviderError>) {
        let Some(c) = self.current.as_mut() else {
            return;
        };
        if c.track.identity() != id {
            return;
        }
        c.lyrics_loading = false;
        match r {
            Ok(l) => c.lyrics = l.map(Arc::new),
            Err(e) => {
                log::warn!("lyrics fetch failed: {e}");
                self.problem = Some("Couldn't load lyrics. Check your connection.".into());
            }
        }
        self.content_rev += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{LyricsProvider, Recognizer};
    use async_trait::async_trait;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    /// A "player" at a known position that can go silent.
    struct FakeSource {
        silent: AtomicBool,
    }
    impl AudioSource for FakeSource {
        fn latest(&self, secs: f64) -> Option<AudioClip> {
            if self.silent.load(Ordering::SeqCst) {
                return None;
            }
            Some(AudioClip {
                samples: vec![0.1; (secs * 16_000.0) as usize],
                end: Instant::now(),
            })
        }
    }

    /// Recognises by reading the true position off the fake player's clock.
    struct FakeRecognizer {
        start: Instant,
        song_start_pos: f64,
        calls: AtomicUsize,
        answer: Mutex<bool>,
    }
    #[async_trait]
    impl Recognizer for FakeRecognizer {
        fn id(&self) -> &'static str {
            "fake"
        }
        async fn recognize(&self, clip: &AudioClip) -> Result<Option<Recognition>, ProviderError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(30)).await;
            if !*self.answer.lock().unwrap() {
                return Ok(None);
            }
            Ok(Some(Recognition {
                track: track(),
                offset_secs: self.song_start_pos + (clip.end - self.start).as_secs_f64(),
            }))
        }
    }

    struct FakeLyrics;
    #[async_trait]
    impl LyricsProvider for FakeLyrics {
        fn id(&self) -> &'static str {
            "fake"
        }
        async fn lyrics(&self, _: &Track) -> Result<Option<Lyrics>, ProviderError> {
            Ok(Some(Lyrics {
                synced: crate::lrc::parse_lrc("[00:10.00]a\n[00:20.00]b"),
                source: "fake".into(),
                ..Default::default()
            }))
        }
    }

    fn track() -> Track {
        Track {
            title: "T".into(),
            artist: "A".into(),
            album: None,
            duration_secs: Some(200.0),
            isrc: None,
            cover_url: None,
            provider: "fake".into(),
            provider_track_id: None,
        }
    }

    fn cfg() -> EngineConfig {
        EngineConfig {
            first_clip: 0.3,
            retry_delays: vec![0.2],
            not_found_cooldown: 5.0,
            recheck_every: 60.0,
            recheck_clip: 0.2,
            pause_after: 0.3,
            tick: Duration::from_millis(20),
            lead: 0.0,
            output_latency: 0.0,
            ..EngineConfig::default()
        }
    }

    async fn wait_for(rx: &mut watch::Receiver<Snapshot>, phase: Phase) -> Snapshot {
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if rx.borrow().phase == phase {
                    return rx.borrow().clone();
                }
                rx.changed().await.unwrap();
            }
        })
        .await
        .unwrap_or_else(|_| panic!("never reached {phase:?}, stuck in {:?}", rx.borrow().phase))
    }

    #[tokio::test]
    async fn listens_syncs_pauses_and_resumes() {
        let start = Instant::now();
        let src = Arc::new(FakeSource {
            silent: AtomicBool::new(false),
        });
        let rec = Arc::new(FakeRecognizer {
            start,
            song_start_pos: 50.0,
            calls: AtomicUsize::new(0),
            answer: Mutex::new(true),
        });
        let engine = Engine::new(
            cfg(),
            src.clone(),
            RecognizerChain {
                recognizers: vec![rec.clone()],
                fallback_on_no_match: false,
            },
            LyricsService {
                chain: LyricsChain {
                    providers: vec![Arc::new(FakeLyrics)],
                },
                cache: None,
            },
        );
        let (cmd_tx, cmd_rx) = mpsc::channel(4);
        let (tx, mut rx) = watch::channel(engine.snapshot(Instant::now()));
        let h = tokio::spawn(engine.run(cmd_rx, tx));

        let s = wait_for(&mut rx, Phase::Synced).await;
        assert_eq!(s.track.unwrap().title, "T");
        // Lyrics arrive right after.
        tokio::time::sleep(Duration::from_millis(100)).await;
        let s = rx.borrow().clone();
        assert!(s.lyrics.is_some());
        let truth = 50.0 + (s.at.unwrap() - start).as_secs_f64();
        assert!(
            (s.position.unwrap() - truth).abs() < 0.01,
            "position {:?} vs {truth}",
            s.position
        );

        src.silent.store(true, Ordering::SeqCst);
        let paused = wait_for(&mut rx, Phase::Paused).await;
        assert_eq!(paused.rate, 0.0);

        src.silent.store(false, Ordering::SeqCst);
        wait_for(&mut rx, Phase::Synced).await;

        cmd_tx.send(Command::Nudge(-200)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(rx.borrow().nudge_ms, -200);

        cmd_tx.send(Command::Shutdown).await.unwrap();
        h.await.unwrap();
    }

    #[tokio::test]
    async fn gives_up_after_retries_without_hammering() {
        let start = Instant::now();
        let src = Arc::new(FakeSource {
            silent: AtomicBool::new(false),
        });
        let rec = Arc::new(FakeRecognizer {
            start,
            song_start_pos: 0.0,
            calls: AtomicUsize::new(0),
            answer: Mutex::new(false),
        });
        let engine = Engine::new(
            cfg(),
            src,
            RecognizerChain {
                recognizers: vec![rec.clone()],
                fallback_on_no_match: false,
            },
            LyricsService {
                chain: LyricsChain { providers: vec![] },
                cache: None,
            },
        );
        let (cmd_tx, cmd_rx) = mpsc::channel(4);
        let (tx, mut rx) = watch::channel(engine.snapshot(Instant::now()));
        let h = tokio::spawn(engine.run(cmd_rx, tx));
        wait_for(&mut rx, Phase::NotFound).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(
            rec.calls.load(Ordering::SeqCst),
            2,
            "one try plus one retry, then cooldown"
        );
        cmd_tx.send(Command::Shutdown).await.unwrap();
        h.await.unwrap();
    }
}
