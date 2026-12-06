//! The listening engine: decides when to recognise, keeps the clock, fetches
//! lyrics, and publishes a [`Snapshot`] for whatever draws the UI.
//!
//! Phases: Listening → Identifying → Synced ⇄ Paused, with NotFound when
//! recognition gives up. Recognition and lyrics calls run as background tasks
//! so the loop never blocks.
//!
//! Song changes are caught three ways, fastest first:
//! 1. the OS now-playing title changes ([`Command::NowPlaying`]): drop the old
//!    lyrics at once and identify from audio recorded after the change;
//! 2. a gap in the audio (track change, pause, seek): confirm with a short
//!    clip as soon as there is enough fresh sound;
//! 3. a periodic re-check while synced.
//!
//! With no recognizers (media-session mode) the engine is player-only: it
//! never reads audio or starts a recognition, and the OS media session alone
//! decides the song, its position, pause and play.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::sync::{mpsc, watch};

use crate::audio::{AudioClip, AudioSource};
use crate::cache::{Cached, LyricsCache};
use crate::clock::{Correction, SyncClock};
use crate::lrc::Lyrics;
use crate::provider::{LyricsChain, ProviderError, RecognizerChain};
use crate::types::{Recognition, Track, normalize};

/// Timings, in seconds. Defaults follow the plan; tests shrink them.
#[derive(Clone, Debug)]
pub struct EngineConfig {
    /// Fresh sound needed before identifying a song.
    pub first_clip: f64,
    /// Longest clip ever sent.
    pub max_clip: f64,
    /// Extra waits before the 2nd and 3rd attempt.
    pub retry_delays: Vec<f64>,
    /// After giving up, try again this long later if the music continues.
    pub not_found_cooldown: f64,
    pub recheck_every: f64,
    pub recheck_clip: f64,
    /// Clip length for a quick confirmation after a gap.
    pub quick_clip: f64,
    /// Silence this long counts as a gap worth confirming after.
    pub gap_min: f64,
    /// Minimum spacing between two checks of the same song.
    pub min_check_spacing: f64,
    /// Below this RMS counts as silence.
    pub silence_rms: f32,
    /// Silence this long pauses the clock.
    pub pause_after: f64,
    /// Microphone versions: room audio is quiet, and its quiet moments are
    /// not pauses, so the mic needs a lower threshold and a longer wait.
    pub mic_silence_rms: f32,
    pub mic_pause_after: f64,
    /// Re-check interval while the player reports a timeline for the song.
    pub player_recheck_every: f64,
    /// Paused this long drops the song and goes back to listening.
    pub forget_after: f64,
    /// Wait after a rate-limit answer.
    pub rate_limit_backoff: f64,
    pub tick: Duration,
    pub lead: f64,
    /// Capture-to-ear delay for wired/built-in outputs.
    pub output_latency: f64,
    /// Capture-to-ear delay when the source says the output is Bluetooth.
    pub bluetooth_latency: f64,
}

impl Default for EngineConfig {
    fn default() -> Self {
        EngineConfig {
            first_clip: 5.0,
            max_clip: 10.0,
            retry_delays: vec![3.0, 6.0],
            not_found_cooldown: 30.0,
            recheck_every: 10.0,
            recheck_clip: 4.0,
            quick_clip: 3.0,
            gap_min: 0.15,
            min_check_spacing: 3.0,
            silence_rms: 0.002,
            pause_after: 1.2,
            mic_silence_rms: 0.0005,
            mic_pause_after: 5.0,
            player_recheck_every: 60.0,
            forget_after: 30.0,
            rate_limit_backoff: 20.0,
            tick: Duration::from_millis(100),
            lead: 0.15,
            output_latency: 0.03,
            bluetooth_latency: 0.2,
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
    /// Output latency being compensated, in ms (Bluetooth is larger).
    pub latency_ms: i64,
    /// A problem worth telling the user about (offline, capture failed).
    pub problem: Option<String>,
    /// Bumps whenever track or lyrics change, so a UI can skip re-rendering.
    pub content_rev: u64,
    /// When `position` was computed (monotonic). Not serialised: a UI uses
    /// its own receipt time.
    #[serde(skip)]
    pub at: Option<Instant>,
}

/// What the OS says is playing (a hint, never the truth).
#[derive(Clone, Debug, PartialEq)]
pub struct MediaHint {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    /// Track length, if the player reports it.
    pub duration: Option<f64>,
    /// Playback position (s) as of `at`, if the player reports it.
    pub position: Option<f64>,
    /// `None` when the player doesn't say.
    pub playing: Option<bool>,
    pub at: Instant,
}

impl MediaHint {
    /// Just a title and artist (no timeline), e.g. for tests or plain players.
    pub fn titled(title: &str, artist: &str) -> Self {
        MediaHint {
            title: title.into(),
            artist: artist.into(),
            album: None,
            duration: None,
            position: None,
            playing: None,
            at: Instant::now(),
        }
    }

    fn position_at(&self, now: Instant) -> Option<f64> {
        let p = self.position?;
        Some(if self.playing == Some(false) {
            p
        } else {
            p + now.saturating_duration_since(self.at).as_secs_f64()
        })
    }

    fn same_item(&self, o: &MediaHint) -> bool {
        self.title == o.title && self.artist == o.artist
    }
}

pub enum Command {
    /// Forget the song and listen again now.
    Retry,
    /// Shift this song's timing by this many ms (positive = lyrics earlier).
    /// Saved with its lyrics and restored when it plays again.
    Nudge(i64),
    /// Swap the audio input (system ⇄ microphone) with its output latency
    /// and its Bluetooth latency, in seconds (both 0 for the microphone).
    SetSource(Arc<dyn AudioSource>, f64, f64),
    /// The OS now-playing item changed.
    NowPlaying(Option<MediaHint>),
    /// Swap the recognizers (the detection mode changed). An empty chain
    /// makes the engine player-only. Send it before the matching `SetSource`.
    SetRecognizers(RecognizerChain),
    Shutdown,
}

/// Media items shorter than this are sounds, not songs.
const MIN_SONG_SECS: f64 = 30.0;
const NO_RECOGNITION: &str = "Can't reach the recognition service. Check your connection.";
const RATE_LIMITED: &str = "Recognition is rate limited for now. Trying again shortly.";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Purpose {
    Initial,
    Recheck,
}

struct Outcome {
    purpose: Purpose,
    /// Which song was current when the check started (None for Initial).
    for_track: Option<String>,
    clip_end: Instant,
    result: Result<Option<Recognition>, ProviderError>,
}

struct Current {
    track: Track,
    clock: SyncClock,
    lyrics: Option<Arc<Lyrics>>,
    lyrics_loading: bool,
    /// Identity the in-flight or last lyrics fetch was for.
    lyrics_id: String,
    /// The recognizer's id for the exact recording being followed (an album
    /// cut, a single edit…), when known.
    recording: Option<String>,
    /// Song position minus the player's position, learned from audio checks.
    /// Zero for a plain track; e.g. −20 s for a music video with an intro.
    player_offset: f64,
    misses: u32,
    /// The player gave no position, and nothing else will: show lyrics untimed.
    untimed: bool,
    /// The user's timing correction for this song, in seconds.
    nudge: f64,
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
        if let Some(l) = &mut found
            && let (Some(a), Some(b)) = (track.duration_secs, l.duration_secs)
            && (a - b).abs() > 3.0
            && l.is_synced()
        {
            // Timings for a different cut of the song are worse than none.
            log::info!("lyrics timed for {b:.0}s but track is {a:.0}s; showing plain");
            l.drop_timings();
        }
        if let Some(c) = &self.cache {
            c.put(track, found.as_ref());
        }
        Ok(found)
    }
}

/// Does the OS title plausibly describe this track? Lenient on purpose:
/// players decorate titles ("Song (Official Video)", "Artist - Song").
pub fn hint_matches(hint: &MediaHint, track: &Track) -> bool {
    let h = normalize(&format!("{} {}", hint.artist, hint.title));
    let t = normalize(&track.title);
    !t.is_empty() && (h.contains(&t) || t.contains(&normalize(&hint.title)))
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
    /// Audio before this instant belongs to something else (an earlier song).
    fresh_from: Instant,
    attempts: usize,
    next_attempt: Instant,
    in_flight: bool,
    last_check: Instant,
    /// A quick confirmation is wanted as soon as there's enough fresh sound.
    confirm: bool,
    media: Option<MediaHint>,
    /// A different song one re-check reported; switch only if the next agrees.
    pending: Option<Track>,
    /// The one extra attempt spent because a result disagreed with the player's title.
    hint_retry_used: bool,
    /// A paused item from another app took over the OS session (common when
    /// the user pauses); adopt it only once it plays.
    media_deferred: bool,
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
            fresh_from: now,
            attempts: 0,
            next_attempt: now,
            in_flight: false,
            last_check: now,
            confirm: false,
            media: None,
            pending: None,
            hint_retry_used: false,
            media_deferred: false,
            problem: None,
            content_rev: 0,
            results_tx,
            results_rx,
            lyrics_tx,
            lyrics_rx,
        }
    }

    /// False in media-session mode: no recognizers, so no audio is read.
    fn listens(&self) -> bool {
        !self.recognizers.is_empty()
    }

    fn secs(&self, t: Instant) -> f64 {
        t.saturating_duration_since(self.t0).as_secs_f64()
    }

    fn latency(&self) -> f64 {
        if self.source.is_bluetooth() {
            self.cfg.bluetooth_latency
        } else {
            self.cfg.output_latency
        }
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
                snap.latency_ms,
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
        let latency = self.latency();
        Snapshot {
            phase: self.phase,
            track: c.map(|c| c.track.clone()),
            lyrics: c.and_then(|c| c.lyrics.clone()),
            lyrics_loading: c.is_some_and(|c| c.lyrics_loading),
            position: c
                .map(|c| c.clock.position(self.secs(now)) - latency + self.cfg.lead + c.nudge),
            rate: if playing {
                c.map_or(0.0, |c| c.clock.rate())
            } else {
                0.0
            },
            level: if self.listens() {
                self.source.level()
            } else {
                0.0
            },
            nudge_ms: c.map_or(0, |c| (c.nudge * 1000.0).round() as i64),
            latency_ms: (latency * 1000.0).round() as i64,
            // While the player keeps time a failed audio check changes nothing
            // the user can see, so don't alarm them with it.
            problem: self
                .problem
                .clone()
                .filter(|_| !(self.recognition_problem() && self.player_has_timeline()))
                .or_else(|| self.source.error()),
            content_rev: self.content_rev,
            at: Some(now),
        }
    }

    fn command(&mut self, c: Command, now: Instant) {
        match c {
            Command::Retry => {
                self.reidentify(now, true);
                if !self.listens() {
                    // Nothing to listen to: take the player's item afresh.
                    let h = self.media.clone();
                    self.on_media(h, now);
                }
            }
            Command::Nudge(ms) => {
                // Lyrics timing is per song (the lyrics themselves are what is
                // off), so the correction is kept with this song's lyrics.
                if let Some(c) = self.current.as_mut() {
                    let total = ((c.nudge * 1000.0).round() as i64 + ms).clamp(-5000, 5000);
                    c.nudge = total as f64 / 1000.0;
                    if let Some(cache) = &self.lyrics.cache {
                        cache.set_nudge_ms(&c.track, total);
                    }
                }
            }
            Command::SetSource(s, latency, bluetooth) => {
                self.source = s;
                self.cfg.output_latency = latency;
                self.cfg.bluetooth_latency = bluetooth;
                self.reidentify(now, true);
            }
            Command::NowPlaying(hint) => self.on_media(hint, now),
            Command::SetRecognizers(chain) => {
                self.recognizers = Arc::new(chain);
                // Sound heard so far means nothing to the new mode.
                self.sound_since = None;
                self.silent_since = Some(now);
                self.confirm = false;
            }
            Command::Shutdown => {}
        }
    }

    /// The player's session is the fastest and, for most players, the most
    /// exact source: a new item shows its lyrics at once, anchored to the
    /// player's position, and one short audio check then confirms it.
    fn on_media(&mut self, hint: Option<MediaHint>, now: Instant) {
        if self.source.is_microphone() {
            // The mic hears the room, not this computer's player.
            self.media = None;
            return;
        }
        if let Some(h) = &hint
            && h.duration.is_some_and(|d| d < MIN_SONG_SECS)
        {
            // A notification or UI sound (seen: a 5 s chime from a desktop
            // app) briefly takes the OS session. It is never the song.
            log::info!(
                "ignoring a {:.0} s media item \"{}\"",
                h.duration.unwrap_or(0.0),
                h.title
            );
            return;
        }
        let prev = std::mem::replace(&mut self.media, hint.clone());
        let Some(h) = hint else {
            if !self.listens() && self.current.is_some() {
                // The player went away, and only the player tells us what plays.
                log::info!("the media session ended; waiting for a player");
                self.reidentify(now, true);
            }
            return;
        };
        let new_item = prev.as_ref().is_none_or(|p| !p.same_item(&h))
            || std::mem::take(&mut self.media_deferred)
            // Player-only, with nothing on screen (the song ended, or Listen
            // again): the item playing now is the song, even if it's the same one.
            || (!self.listens() && self.current.is_none());
        let pos = h.position_at(now);
        let matches_current = self
            .current
            .as_ref()
            .is_some_and(|c| hint_matches(&h, &c.track));
        if new_item && !matches_current {
            if h.playing == Some(false) {
                // Pausing often hands Windows' "current session" to another
                // app's paused tab, and at launch it may name a video paused
                // long ago. Neither is a song change: keep what we have (sound,
                // or its absence, still pauses it) and switch only if that
                // item starts playing.
                log::info!(
                    "player shows paused \"{} – {}\"; keeping the song",
                    h.artist,
                    h.title
                );
                self.media_deferred = true;
                return;
            }
            match pos {
                Some(p) if !h.title.trim().is_empty() => self.adopt_from_player(&h, p, now),
                None if !self.listens() && !h.title.trim().is_empty() => {
                    // No timeline and no listening: the song is known, its
                    // position isn't. Untimed lyrics beat wrongly timed ones.
                    log::info!(
                        "player says \"{} – {}\" without a position; lyrics untimed",
                        h.artist,
                        h.title
                    );
                    self.adopt_from_player(&h, 0.0, now);
                    self.current.as_mut().unwrap().untimed = true;
                }
                _ => {
                    log::info!("player says \"{} – {}\"; identifying", h.artist, h.title);
                    // Only audio from now on belongs to the new item.
                    self.reidentify(now, true);
                }
            }
            return;
        }
        if !matches_current {
            return;
        }
        // Same song: follow the player's play state and seeks immediately.
        let t = self.secs(now);
        let c = self.current.as_mut().unwrap();
        match h.playing {
            Some(false) if self.phase == Phase::Synced => {
                c.clock.pause(t);
                self.phase = Phase::Paused;
            }
            Some(true) if self.phase == Phase::Paused => {
                c.clock.resume(t);
                self.phase = Phase::Synced;
            }
            _ => {}
        }
        // The player's timeline is the file it plays; it only lines up with
        // the lyrics' timeline when the version runs at the original speed.
        if let Some(p) = pos
            && h.playing != Some(false)
            && c.clock.base_rate() == 1.0
        {
            let song = p + c.player_offset;
            let err = song - c.clock.position(t);
            if err.abs() > 1.0 {
                log::info!("player jumped {err:+.1} s; following it");
                c.clock = SyncClock::new(song, t);
                self.confirm = true;
            }
        }
    }

    fn adopt_from_player(&mut self, h: &MediaHint, pos: f64, now: Instant) {
        let track = Track {
            title: h.title.clone(),
            artist: h.artist.clone(),
            album: h.album.clone(),
            duration_secs: h.duration,
            isrc: None,
            cover_url: None,
            provider: "player".into(),
            provider_track_id: None,
        };
        let t = self.secs(now);
        self.adopt(
            Recognition {
                track,
                offset_secs: pos,
                alternatives: vec![],
                rate: 1.0,
            },
            t,
            now,
        );
        if h.playing == Some(false) {
            self.current.as_mut().unwrap().clock.pause(t);
            self.phase = Phase::Paused;
        }
        // Confirm by ear with audio recorded after the change, as soon as there is enough.
        self.fresh_from = now;
        self.confirm = true;
        self.last_check = now - Duration::from_secs(60);
    }

    fn recognition_problem(&self) -> bool {
        self.problem
            .as_deref()
            .is_some_and(|p| p == NO_RECOGNITION || p == RATE_LIMITED)
    }

    /// True when the player reports a position for the current song, so
    /// audio checks are only needed now and then.
    fn player_has_timeline(&self) -> bool {
        match (&self.media, &self.current) {
            (Some(h), Some(c)) => {
                h.position.is_some() && hint_matches(h, &c.track) && c.clock.base_rate() == 1.0
            }
            _ => false,
        }
    }

    fn player_paused_this_song(&self) -> bool {
        match (&self.media, &self.current) {
            (Some(h), Some(c)) => h.playing == Some(false) && hint_matches(h, &c.track),
            _ => false,
        }
    }

    /// Drop the current song and identify whatever is playing, from audio
    /// after `now` when `fresh` (the old song may still be in the buffer).
    fn reidentify(&mut self, now: Instant, fresh: bool) {
        if self.current.take().is_some() {
            self.content_rev += 1;
        }
        if fresh {
            self.fresh_from = now;
        }
        self.attempts = 0;
        self.next_attempt = now;
        self.confirm = false;
        self.problem = None;
        self.pending = None;
        self.hint_retry_used = false;
        // Show "identifying" straight away if there is sound; otherwise wait for it.
        self.phase = if self.sound_since.is_some() {
            Phase::Identifying
        } else {
            Phase::Listening
        };
    }

    /// Seconds of continuous sound that is also newer than `fresh_from`.
    fn fresh_sound(&self, now: Instant) -> f64 {
        self.sound_since
            .map_or(0.0, |s| (now - s.max(self.fresh_from)).as_secs_f64())
    }

    pub fn tick(&mut self, now: Instant) {
        if !self.listens() {
            self.player_tick(now);
            return;
        }
        let mic = self.source.is_microphone();
        let (silence_rms, pause_after, gap_min) = if mic {
            // Gaps in room audio are noise, not track changes.
            (
                self.cfg.mic_silence_rms,
                self.cfg.mic_pause_after,
                f64::INFINITY,
            )
        } else {
            (self.cfg.silence_rms, self.cfg.pause_after, self.cfg.gap_min)
        };
        let silent = self.source.level() < silence_rms;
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
                if self.phase == Phase::Listening {
                    self.phase = Phase::Identifying;
                }
            }
            // A gap that just ended (a track change or a seek, typically a
            // fraction of a second): confirm the position once there's fresh
            // sound. Measured when it ends, so short gaps aren't missed
            // between ticks.
            if let Some(s) = self.silent_since
                && (now - s).as_secs_f64() >= gap_min
                && self.phase == Phase::Synced
            {
                self.confirm = true;
            }
            self.sound_since.get_or_insert(now);
            self.silent_since = None;
        }
        let fresh = self.fresh_sound(now);
        let silent_for = self.silent_since.map_or(0.0, |s| (now - s).as_secs_f64());

        match self.phase {
            Phase::Listening | Phase::NotFound | Phase::Identifying => {
                if !self.in_flight && fresh >= self.cfg.first_clip && now >= self.next_attempt {
                    self.start(Purpose::Initial, fresh.min(self.cfg.max_clip));
                    self.phase = Phase::Identifying;
                } else if !self.in_flight
                    && self.phase == Phase::Identifying
                    && silent_for > pause_after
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
                if end.is_some_and(|d| cur.clock.position(t) > d + 1.0) {
                    // The song is over; whatever plays next is a new song.
                    self.reidentify(now, true);
                } else if silent_for >= pause_after {
                    cur.clock.pause(silence_started.unwrap_or(t));
                    self.phase = Phase::Paused;
                    self.confirm = true;
                } else if silent_for >= gap_min {
                    // A short gap: often a track change. Confirm once sound is back.
                    self.confirm = true;
                } else if !self.in_flight && now >= self.next_attempt {
                    let since = (now - self.last_check).as_secs_f64();
                    let (due, len) = if self.confirm {
                        (
                            since >= self.cfg.min_check_spacing.min(self.cfg.quick_clip),
                            self.cfg.quick_clip,
                        )
                    } else {
                        // With the player's timeline as the clock, audio only
                        // needs to confirm now and then (fewer requests, less work).
                        let every = if self.player_has_timeline() {
                            self.cfg.player_recheck_every
                        } else {
                            self.cfg.recheck_every
                        };
                        (since >= every, self.cfg.recheck_clip)
                    };
                    if due && fresh >= len {
                        self.confirm = false;
                        self.start(Purpose::Recheck, len);
                    }
                }
            }
            Phase::Paused => {
                if self.player_paused_this_song() {
                    // The player says paused: other sound doesn't resume us,
                    // and a long pause doesn't forget the song.
                } else if !silent {
                    let t = self.secs(now);
                    self.current.as_mut().unwrap().clock.resume(t);
                    self.phase = Phase::Synced;
                    self.confirm = true;
                } else if silent_for >= self.cfg.forget_after {
                    self.reidentify(now, false);
                }
            }
        }
    }

    /// Player-only: the player drives pause, play and seeks through
    /// [`Command::NowPlaying`]; time only needs to notice the song ending.
    fn player_tick(&mut self, now: Instant) {
        if self.phase != Phase::Synced {
            return;
        }
        let t = self.secs(now);
        let Some(cur) = self.current.as_ref() else {
            return;
        };
        let end = cur
            .track
            .duration_secs
            .or(cur.lyrics.as_ref().and_then(|l| l.duration_secs));
        if !cur.untimed && end.is_some_and(|d| cur.clock.position(t) > d + 1.0) {
            // Over; the player's next report names what comes next.
            self.reidentify(now, true);
        }
    }

    fn start(&mut self, purpose: Purpose, secs: f64) {
        debug_assert!(self.listens(), "no recognition without recognizers");
        let Some(clip) = self.source.latest(secs).map(AudioClip::normalized) else {
            return;
        };
        self.in_flight = true;
        self.last_check = Instant::now();
        let tx = self.results_tx.clone();
        let rec = self.recognizers.clone();
        let for_track = self.current.as_ref().map(|c| c.track.identity());
        tokio::spawn(async move {
            let clip: AudioClip = clip;
            let result = rec.recognize(&clip).await;
            let _ = tx.send(Outcome {
                purpose,
                for_track,
                clip_end: clip.end,
                result,
            });
        });
    }

    fn adopt(&mut self, rec: Recognition, t: f64, now: Instant) {
        if rec.track.provider == "player" {
            log::info!(
                "player says {} – {} at {:.2}s",
                rec.track.artist,
                rec.track.title,
                rec.offset_secs
            );
        } else {
            self.log_recognised(&rec);
        }
        let id = rec.track.identity();
        let track = rec.track.clone();
        self.current = Some(Current {
            track: rec.track,
            clock: {
                let mut c = SyncClock::new(rec.offset_secs, t);
                if rec.rate != 1.0 {
                    log::info!(
                        "this version plays at {:.1}% of the original's speed; lyrics follow it",
                        rec.rate * 100.0
                    );
                    c.set_base_rate(rec.rate, t);
                }
                c
            },
            lyrics: None,
            lyrics_loading: true,
            lyrics_id: id.clone(),
            recording: rec.alternatives.first().map(|a| a.id.clone()),
            player_offset: 0.0,
            misses: 0,
            untimed: false,
            nudge: self.lyrics.cache.as_ref().map_or(0, |c| c.nudge_ms(&track)) as f64 / 1000.0,
        });
        self.content_rev += 1;
        self.phase = Phase::Synced;
        self.last_check = now;
        self.confirm = false;
        self.pending = None;
        self.hint_retry_used = false;
        let svc = self.lyrics.clone();
        let tx = self.lyrics_tx.clone();
        tokio::spawn(async move {
            let r = svc.get(&track).await;
            let _ = tx.send((id, r));
        });
    }

    fn log_recognised(&self, rec: &Recognition) {
        log::info!(
            "recognised {} – {} at {:.2}s via {}",
            rec.track.artist,
            rec.track.title,
            rec.offset_secs,
            rec.track.provider
        );
    }

    fn on_recognition(&mut self, o: Outcome, now: Instant) {
        self.in_flight = false;
        if !self.listens() {
            // Started before listening was turned off; its answer is moot.
            return;
        }
        let t = self.secs(o.clip_end);
        // Audio from before a known change is stale: ignore what it says.
        if o.clip_end <= self.fresh_from {
            return;
        }
        let current_id = self.current.as_ref().map(|c| c.track.identity());
        if o.purpose == Purpose::Recheck && o.for_track != current_id {
            return;
        }
        match o.result {
            Ok(Some(rec)) => {
                self.problem = None;
                self.attempts = 0;
                // Stay on the recording we started with: its position, not the
                // top match's, is what our lyrics and clock follow.
                let pinned = self.current.as_ref().and_then(|c| {
                    let id = c.recording.as_ref()?;
                    rec.alternatives
                        .iter()
                        .find(|a| &a.id == id)
                        .map(|a| a.offset_secs)
                });
                let same = self.current.as_ref().is_some_and(|c| {
                    pinned.is_some()
                        || c.track.same_song(&rec.track)
                        || (c.track.provider == "player"
                            && hint_matches(
                                &MediaHint::titled(&c.track.title, &c.track.artist),
                                &rec.track,
                            ))
                });
                // The player's title is the tie-breaker between recordings
                // that share audio (an album cut and a medley or compilation).
                let hint_says = |t: &Track| self.media.as_ref().map(|h| hint_matches(h, t));
                if !same
                    && o.purpose == Purpose::Initial
                    && hint_says(&rec.track) == Some(false)
                    && !self.hint_retry_used
                {
                    log::info!(
                        "recognised {} – {}, but the player says otherwise; checking once more",
                        rec.track.artist,
                        rec.track.title
                    );
                    self.hint_retry_used = true;
                    self.next_attempt = now + Duration::from_secs_f64(self.cfg.min_check_spacing);
                    return;
                }
                if !same && o.purpose == Purpose::Recheck {
                    let cur = &self.current.as_ref().unwrap().track;
                    if hint_says(cur) == Some(true) && hint_says(&rec.track) == Some(false) {
                        log::info!(
                            "re-check matched {} – {}; the player still says {}, so staying",
                            rec.track.artist,
                            rec.track.title,
                            cur.title
                        );
                        return;
                    }
                    // Without a player title, switch at once: that's the common
                    // case (mic, apps without media sessions). With a title that
                    // names neither song, wait for a second agreeing check.
                    let unsure = self.media.is_some() && hint_says(&rec.track) != Some(true);
                    if unsure
                        && !self
                            .pending
                            .as_ref()
                            .is_some_and(|p| p.same_song(&rec.track))
                    {
                        log::info!(
                            "re-check heard {} – {}; confirming before switching",
                            rec.track.artist,
                            rec.track.title
                        );
                        self.pending = Some(rec.track);
                        self.confirm = true;
                        self.next_attempt =
                            now + Duration::from_secs_f64(self.cfg.min_check_spacing);
                        return;
                    }
                }
                if same {
                    let mut pinned_offset = pinned;
                    self.pending = None;
                    let c = self.current.as_mut().unwrap();
                    c.misses = 0;
                    if c.track.provider == "player" {
                        // Confirmed by ear: take the recognizer's richer details
                        // (cover art, ISRC), keeping the player's length if it has none.
                        let mut better = rec.track.clone();
                        better.duration_secs = better.duration_secs.or(c.track.duration_secs);
                        // Of the recordings that match, the player is playing the
                        // one whose position agrees with the player's clock.
                        let here = c.clock.position(t);
                        if let Some(a) = rec.alternatives.iter().min_by(|a, b| {
                            (a.offset_secs - here)
                                .abs()
                                .total_cmp(&(b.offset_secs - here).abs())
                        }) {
                            c.recording = Some(a.id.clone());
                            pinned_offset = Some(a.offset_secs);
                        }
                        // The player's length can be a video's, which can make the
                        // right lyrics look like another version's: look again
                        // with the recognizer's details if they came back untimed.
                        let refetch =
                            !c.lyrics_loading && c.lyrics.as_ref().is_none_or(|l| !l.is_synced());
                        c.track = better.clone();
                        self.content_rev += 1;
                        log::info!("audio confirms {} – {}", better.artist, better.title);
                        if refetch {
                            c.lyrics_loading = true;
                            c.lyrics_id = better.identity();
                            let (svc, tx, id) = (
                                self.lyrics.clone(),
                                self.lyrics_tx.clone(),
                                better.identity(),
                            );
                            tokio::spawn(async move {
                                let r = svc.get(&better).await;
                                let _ = tx.send((id, r));
                            });
                        }
                    }
                    if (rec.rate - c.clock.base_rate()).abs() > 0.01 {
                        log::info!("speed now {:.1}% of the original", rec.rate * 100.0);
                        c.clock.set_base_rate(rec.rate, t);
                    }
                    let heard = pinned_offset.unwrap_or(rec.offset_secs);
                    // Learn how the player's timeline maps to the song's (a video
                    // with an intro is offset), so following the player later
                    // lands on the song's position, not the video's.
                    if let Some(h) = self.media.as_ref().filter(|h| hint_matches(h, &c.track))
                        && let Some(p) = h.position_at(o.clip_end)
                        && c.clock.base_rate() == 1.0
                    {
                        let off = heard - p;
                        if (off - c.player_offset).abs() > 0.5 {
                            log::info!("the player's timeline is {off:+.1} s from the song's");
                        }
                        c.player_offset = if off.abs() > 0.5 { off } else { 0.0 };
                    }
                    match c.clock.observe(heard, t) {
                        Correction::Fold { error } => {
                            log::debug!("recheck error {:+.0} ms", error * 1000.0)
                        }
                        Correction::Jump { error } => {
                            log::info!("clock was {:+.0} ms off; corrected", error * 1000.0)
                        }
                        Correction::Seek { error } => log::info!("seek detected ({error:+.1} s)"),
                    }
                    if self.phase != Phase::Paused {
                        self.phase = Phase::Synced;
                    }
                } else {
                    self.adopt(rec, t, now);
                }
            }
            Ok(None) | Err(_) => {
                if o.result.is_ok() && self.recognition_problem() {
                    // The service answered, so it is reachable again.
                    self.problem = None;
                }
                if let Err(e) = &o.result {
                    log::warn!("recognition failed: {e}");
                    self.problem = Some(match e {
                        ProviderError::RateLimited(_) => RATE_LIMITED.into(),
                        _ => NO_RECOGNITION.into(),
                    });
                }
                if matches!(o.result, Err(ProviderError::RateLimited(_))) {
                    // Back off without using up attempts; the free endpoint
                    // throttles bursts (seen after ~20 requests in a minute).
                    self.next_attempt = now + Duration::from_secs_f64(self.cfg.rate_limit_backoff);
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
                        let no_match = o.result.is_ok();
                        if self.player_has_timeline() {
                            // The player names the song and keeps time; a
                            // recognizer that doesn't know it changes nothing.
                            if no_match {
                                log::info!("audio check found no match; keeping the player's song");
                            }
                            return;
                        }
                        if let Some(c) = self.current.as_mut() {
                            c.misses += u32::from(no_match);
                            if c.misses >= 2 {
                                // Two misses in a row: this isn't the song we
                                // think. Identify what's playing instead.
                                log::info!("rechecks stopped matching; re-identifying");
                                self.reidentify(now, false);
                            } else if no_match {
                                self.confirm = true;
                                self.next_attempt =
                                    now + Duration::from_secs_f64(self.cfg.min_check_spacing);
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
        if c.lyrics_id != id {
            return;
        }
        c.lyrics_loading = false;
        match r {
            Ok(l) => {
                c.lyrics = l.map(|mut l| {
                    if c.untimed {
                        l.drop_timings();
                    }
                    Arc::new(l)
                })
            }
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

    /// A "player" that can go silent.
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

    /// Recognises whatever song is set, reading the true position off a clock.
    struct FakeRecognizer {
        start: Instant,
        song_start_pos: f64,
        calls: AtomicUsize,
        song: Mutex<Option<&'static str>>,
        offline: AtomicBool,
    }
    #[async_trait]
    impl Recognizer for FakeRecognizer {
        fn id(&self) -> &'static str {
            "fake"
        }
        async fn recognize(&self, clip: &AudioClip) -> Result<Option<Recognition>, ProviderError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(30)).await;
            if self.offline.load(Ordering::SeqCst) {
                return Err(ProviderError::Network("offline".into()));
            }
            let Some(title) = *self.song.lock().unwrap() else {
                return Ok(None);
            };
            Ok(Some(Recognition {
                track: track(title),
                offset_secs: self.song_start_pos + (clip.end - self.start).as_secs_f64(),
                alternatives: vec![],
                rate: 1.0,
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

    fn track(title: &str) -> Track {
        Track {
            title: title.into(),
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
            quick_clip: 0.2,
            min_check_spacing: 0.1,
            pause_after: 0.3,
            tick: Duration::from_millis(20),
            lead: 0.0,
            output_latency: 0.0,
            bluetooth_latency: 0.0,
            ..EngineConfig::default()
        }
    }

    struct Rig {
        src: Arc<FakeSource>,
        rec: Arc<FakeRecognizer>,
        cmd: mpsc::Sender<Command>,
        rx: watch::Receiver<Snapshot>,
        start: Instant,
        h: tokio::task::JoinHandle<()>,
    }

    fn rig(song: Option<&'static str>, cfg: EngineConfig) -> Rig {
        let start = Instant::now();
        let src = Arc::new(FakeSource {
            silent: AtomicBool::new(false),
        });
        let rec = Arc::new(FakeRecognizer {
            start,
            song_start_pos: 50.0,
            calls: AtomicUsize::new(0),
            song: Mutex::new(song),
            offline: AtomicBool::new(false),
        });
        let engine = Engine::new(
            cfg,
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
        let (cmd, cmd_rx) = mpsc::channel(4);
        let (tx, rx) = watch::channel(engine.snapshot(Instant::now()));
        let h = tokio::spawn(engine.run(cmd_rx, tx));
        Rig {
            src,
            rec,
            cmd,
            rx,
            start,
            h,
        }
    }

    async fn wait_until(
        rx: &mut watch::Receiver<Snapshot>,
        what: &str,
        f: impl Fn(&Snapshot) -> bool,
    ) -> Snapshot {
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if f(&rx.borrow()) {
                    return rx.borrow().clone();
                }
                rx.changed().await.unwrap();
            }
        })
        .await
        .unwrap_or_else(|_| panic!("never saw {what}; last phase {:?}", rx.borrow().phase))
    }

    async fn wait_for(rx: &mut watch::Receiver<Snapshot>, phase: Phase) -> Snapshot {
        wait_until(rx, &format!("{phase:?}"), |s| s.phase == phase).await
    }

    fn title(s: &Snapshot) -> Option<String> {
        s.track.as_ref().map(|t| t.title.clone())
    }

    #[tokio::test]
    async fn listens_syncs_pauses_and_resumes() {
        let mut r = rig(Some("T"), cfg());
        let s = wait_for(&mut r.rx, Phase::Synced).await;
        assert_eq!(title(&s).unwrap(), "T");
        tokio::time::sleep(Duration::from_millis(100)).await;
        let s = r.rx.borrow().clone();
        assert!(s.lyrics.is_some());
        let truth = 50.0 + (s.at.unwrap() - r.start).as_secs_f64();
        assert!(
            (s.position.unwrap() - truth).abs() < 0.01,
            "position {:?} vs {truth}",
            s.position
        );

        r.src.silent.store(true, Ordering::SeqCst);
        let paused = wait_for(&mut r.rx, Phase::Paused).await;
        assert_eq!(paused.rate, 0.0);

        r.src.silent.store(false, Ordering::SeqCst);
        wait_for(&mut r.rx, Phase::Synced).await;

        r.cmd.send(Command::Nudge(-200)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(r.rx.borrow().nudge_ms, -200);

        r.cmd.send(Command::Shutdown).await.unwrap();
        r.h.await.unwrap();
    }

    #[tokio::test]
    async fn gives_up_after_retries_without_hammering() {
        let mut r = rig(None, cfg());
        wait_for(&mut r.rx, Phase::NotFound).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(
            r.rec.calls.load(Ordering::SeqCst),
            2,
            "one try plus one retry, then cooldown"
        );
        r.cmd.send(Command::Shutdown).await.unwrap();
        r.h.await.unwrap();
    }

    #[tokio::test]
    async fn player_title_change_switches_song_without_going_idle() {
        let mut r = rig(Some("First"), cfg());
        wait_until(&mut r.rx, "First", |s| title(s).as_deref() == Some("First")).await;
        r.cmd
            .send(Command::NowPlaying(Some(MediaHint::titled("First", "A"))))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(
            title(&r.rx.borrow()).as_deref(),
            Some("First"),
            "a matching title changes nothing"
        );

        *r.rec.song.lock().unwrap() = Some("Second");
        r.cmd
            .send(Command::NowPlaying(Some(MediaHint::titled(
                "Second (Official Video)",
                "A",
            ))))
            .await
            .unwrap();
        // Old lyrics go at once, and the engine goes straight to identifying.
        let s = wait_until(&mut r.rx, "old song dropped", |s| s.track.is_none()).await;
        assert_eq!(s.phase, Phase::Identifying);
        wait_until(&mut r.rx, "Second", |s| {
            title(s).as_deref() == Some("Second")
        })
        .await;
        r.cmd.send(Command::Shutdown).await.unwrap();
        r.h.await.unwrap();
    }

    #[tokio::test]
    async fn a_gap_triggers_a_quick_check_that_catches_the_new_song() {
        let mut c = cfg();
        c.gap_min = 0.05;
        let mut r = rig(Some("First"), c);
        wait_until(&mut r.rx, "First", |s| title(s).as_deref() == Some("First")).await;
        // A short gap, like a track change, too short to count as a pause.
        *r.rec.song.lock().unwrap() = Some("Second");
        r.src.silent.store(true, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(120)).await;
        r.src.silent.store(false, Ordering::SeqCst);
        let s = wait_until(&mut r.rx, "Second", |s| {
            title(s).as_deref() == Some("Second")
        })
        .await;
        assert_eq!(s.phase, Phase::Synced);
        r.cmd.send(Command::Shutdown).await.unwrap();
        r.h.await.unwrap();
    }

    #[tokio::test]
    async fn rechecks_that_stop_matching_lead_to_reidentifying() {
        let mut c = cfg();
        c.recheck_every = 0.2;
        let mut r = rig(Some("First"), c);
        wait_until(&mut r.rx, "First", |s| title(s).as_deref() == Some("First")).await;
        *r.rec.song.lock().unwrap() = None;
        let s = wait_until(&mut r.rx, "song dropped", |s| s.track.is_none()).await;
        assert_ne!(
            s.phase,
            Phase::Listening,
            "sound is playing, so it must not show the idle screen"
        );
        r.cmd.send(Command::Shutdown).await.unwrap();
        r.h.await.unwrap();
    }

    #[test]
    fn hints_match_decorated_titles() {
        let t = track("Hote Tak");
        assert!(hint_matches(
            &MediaHint::titled("Hote Tak (From \"Metro... In Dino\")", "Pritam"),
            &t
        ));
        assert!(hint_matches(
            &MediaHint::titled("Papon - Hote Tak | Official Video", "T-Series"),
            &t
        ));
        assert!(!hint_matches(
            &MediaHint::titled("Khat", "Navjot Ahuja"),
            &t
        ));
        let hint = MediaHint::titled("I’m Done. (I-Popstar: Vol. 1)", "Maan Panu");
        assert!(hint_matches(&hint, &track("I'M Done")));
        assert!(!hint_matches(
            &hint,
            &track("I-Popstar - Season Hits Medley (I-Popstar: Vol. 1)")
        ));
    }

    #[tokio::test]
    async fn a_medley_with_the_same_audio_does_not_steal_the_song() {
        let mut c = cfg();
        c.recheck_every = 0.15;
        let mut r = rig(Some("I'M Done"), c);
        r.cmd
            .send(Command::NowPlaying(Some(MediaHint::titled(
                "I’m Done. (I-Popstar: Vol. 1)",
                "Maan Panu",
            ))))
            .await
            .unwrap();
        wait_until(&mut r.rx, "I'M Done", |s| {
            title(s).as_deref() == Some("I'M Done")
        })
        .await;
        *r.rec.song.lock().unwrap() = Some("I-Popstar - Season Hits Medley");
        tokio::time::sleep(Duration::from_millis(800)).await;
        assert!(
            r.rec.calls.load(Ordering::SeqCst) >= 4,
            "re-checks kept running"
        );
        assert_eq!(title(&r.rx.borrow()).as_deref(), Some("I'M Done"));
        r.cmd.send(Command::Shutdown).await.unwrap();
        r.h.await.unwrap();
    }

    #[tokio::test]
    async fn without_a_player_title_one_check_switches_songs() {
        let mut c = cfg();
        c.recheck_every = 0.15;
        let mut r = rig(Some("First"), c);
        wait_until(&mut r.rx, "First", |s| title(s).as_deref() == Some("First")).await;
        let before = r.rec.calls.load(Ordering::SeqCst);
        *r.rec.song.lock().unwrap() = Some("Second");
        wait_until(&mut r.rx, "Second", |s| {
            title(s).as_deref() == Some("Second")
        })
        .await;
        assert_eq!(r.rec.calls.load(Ordering::SeqCst) - before, 1);
        r.cmd.send(Command::Shutdown).await.unwrap();
        r.h.await.unwrap();
    }

    #[tokio::test]
    async fn listen_again_drops_the_song_and_identifies_from_fresh_audio() {
        let mut r = rig(Some("First"), cfg());
        wait_until(&mut r.rx, "First", |s| title(s).as_deref() == Some("First")).await;
        // The recheck is a minute away; "listen again" must not wait for it.
        *r.rec.song.lock().unwrap() = Some("Second");
        let asked = Instant::now();
        r.cmd.send(Command::Retry).await.unwrap();
        wait_until(&mut r.rx, "the song dropped", |s| s.track.is_none()).await;
        let s = wait_until(&mut r.rx, "Second", |s| {
            title(s).as_deref() == Some("Second") && s.phase == Phase::Synced
        })
        .await;
        assert!(asked.elapsed() < Duration::from_secs(2));
        let truth = 50.0 + (s.at.unwrap() - r.start).as_secs_f64();
        assert!((s.position.unwrap() - truth).abs() < 0.01);
        r.cmd.send(Command::Shutdown).await.unwrap();
        r.h.await.unwrap();
    }

    #[tokio::test]
    async fn a_player_title_naming_neither_song_needs_two_agreeing_checks() {
        let mut c = cfg();
        c.recheck_every = 0.15;
        let mut r = rig(Some("First"), c);
        wait_until(&mut r.rx, "First", |s| title(s).as_deref() == Some("First")).await;
        r.cmd
            .send(Command::NowPlaying(Some(MediaHint::titled(
                "A Podcast Episode",
                "Someone",
            ))))
            .await
            .unwrap();
        wait_until(&mut r.rx, "First again", |s| {
            title(s).as_deref() == Some("First")
        })
        .await;
        let before = r.rec.calls.load(Ordering::SeqCst);
        *r.rec.song.lock().unwrap() = Some("Second");
        wait_until(&mut r.rx, "Second", |s| {
            title(s).as_deref() == Some("Second")
        })
        .await;
        assert!(
            r.rec.calls.load(Ordering::SeqCst) - before >= 2,
            "switched on a single check"
        );
        r.cmd.send(Command::Shutdown).await.unwrap();
        r.h.await.unwrap();
    }

    fn timed_hint(title: &str, pos: f64, playing: bool) -> MediaHint {
        MediaHint {
            position: Some(pos),
            duration: Some(200.0),
            playing: Some(playing),
            at: Instant::now(),
            ..MediaHint::titled(title, "A")
        }
    }

    #[tokio::test]
    async fn the_player_timeline_shows_lyrics_at_once_then_audio_confirms() {
        let mut c = cfg();
        c.first_clip = 5.0; // audio alone would take far longer than the asserts allow
        c.quick_clip = 0.3;
        let mut r = rig(Some("Song"), c);
        r.cmd
            .send(Command::NowPlaying(Some(timed_hint(
                "Song (Official Video)",
                30.0,
                true,
            ))))
            .await
            .unwrap();
        let s = wait_until(&mut r.rx, "player song", |s| s.track.is_some()).await;
        assert_eq!(s.phase, Phase::Synced);
        assert_eq!(s.track.as_ref().unwrap().provider, "player");
        assert!(
            (s.position.unwrap() - 30.0).abs() < 0.2,
            "anchored to the player: {:?}",
            s.position
        );
        // One short audio check confirms it and brings the recognizer's details.
        let s = wait_until(&mut r.rx, "confirmed", |s| {
            s.track.as_ref().is_some_and(|t| t.provider == "fake")
        })
        .await;
        assert!(s.lyrics.is_some() || s.lyrics_loading);
        assert_eq!(r.rec.calls.load(Ordering::SeqCst), 1);
        r.cmd.send(Command::Shutdown).await.unwrap();
        r.h.await.unwrap();
    }

    #[tokio::test]
    async fn player_pause_and_seek_are_followed_immediately() {
        let mut r = rig(Some("Song"), cfg());
        r.cmd
            .send(Command::NowPlaying(Some(timed_hint("Song", 30.0, true))))
            .await
            .unwrap();
        wait_for(&mut r.rx, Phase::Synced).await;
        r.cmd
            .send(Command::NowPlaying(Some(timed_hint("Song", 31.0, false))))
            .await
            .unwrap();
        wait_for(&mut r.rx, Phase::Paused).await;
        // Other sound keeps playing, but the player says paused: stay paused.
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(r.rx.borrow().phase, Phase::Paused);
        r.cmd
            .send(Command::NowPlaying(Some(timed_hint("Song", 120.0, true))))
            .await
            .unwrap();
        let s = wait_until(&mut r.rx, "jumped to 2:00", |s| {
            s.phase == Phase::Synced && s.position.is_some_and(|p| (p - 120.0).abs() < 0.3)
        })
        .await;
        assert!(s.track.unwrap().title.contains("Song"));
        r.cmd.send(Command::Shutdown).await.unwrap();
        r.h.await.unwrap();
    }

    #[tokio::test]
    async fn pausing_into_another_apps_paused_tab_keeps_the_song() {
        let mut r = rig(Some("Song"), cfg());
        r.cmd
            .send(Command::NowPlaying(Some(timed_hint("Song", 30.0, true))))
            .await
            .unwrap();
        // Lyrics, and the audio check that swaps in the recognizer's details:
        // both bump content_rev, which is checked below. On a busy machine
        // they can land well after Synced.
        wait_until(&mut r.rx, "lyrics and the audio check", |s| {
            s.lyrics.is_some() && s.track.as_ref().is_some_and(|t| t.provider != "player")
        })
        .await;
        // The user pauses; Windows hands the session to a paused Chrome tab.
        r.cmd
            .send(Command::NowPlaying(Some(timed_hint(
                "Some Video",
                5.0,
                false,
            ))))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(250)).await;
        assert_eq!(title(&r.rx.borrow()).as_deref(), Some("Song"));
        // Resuming hands it back: same song, no reload.
        let rev = r.rx.borrow().content_rev;
        r.cmd
            .send(Command::NowPlaying(Some(timed_hint("Song", 31.0, true))))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(150)).await;
        let s = r.rx.borrow().clone();
        assert_eq!(title(&s).as_deref(), Some("Song"));
        assert_eq!(s.phase, Phase::Synced);
        assert_eq!(s.content_rev, rev);
        r.cmd.send(Command::Shutdown).await.unwrap();
        r.h.await.unwrap();
    }

    #[tokio::test]
    async fn a_paused_item_that_starts_playing_becomes_the_song() {
        let mut r = rig(Some("Song"), cfg());
        r.cmd
            .send(Command::NowPlaying(Some(timed_hint("Song", 30.0, true))))
            .await
            .unwrap();
        wait_for(&mut r.rx, Phase::Synced).await;
        *r.rec.song.lock().unwrap() = Some("Other");
        r.cmd
            .send(Command::NowPlaying(Some(timed_hint("Other", 5.0, false))))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        r.cmd
            .send(Command::NowPlaying(Some(timed_hint("Other", 5.0, true))))
            .await
            .unwrap();
        wait_until(&mut r.rx, "Other", |s| title(s).as_deref() == Some("Other")).await;
        r.cmd.send(Command::Shutdown).await.unwrap();
        r.h.await.unwrap();
    }

    #[tokio::test]
    async fn a_short_notification_sound_never_replaces_the_song() {
        let mut r = rig(Some("Song"), cfg());
        r.cmd
            .send(Command::NowPlaying(Some(timed_hint("Song", 30.0, true))))
            .await
            .unwrap();
        wait_for(&mut r.rx, Phase::Synced).await;
        let chime = MediaHint {
            duration: Some(5.3),
            ..timed_hint("Some App - Notification", 0.8, true)
        };
        r.cmd.send(Command::NowPlaying(Some(chime))).await.unwrap();
        tokio::time::sleep(Duration::from_millis(250)).await;
        let s = r.rx.borrow().clone();
        assert_eq!(title(&s).as_deref(), Some("Song"));
        assert_eq!(s.phase, Phase::Synced);
        r.cmd.send(Command::Shutdown).await.unwrap();
        r.h.await.unwrap();
    }

    #[tokio::test]
    async fn a_video_paused_at_launch_is_not_shown_as_the_song() {
        let r = rig(None, cfg());
        r.cmd
            .send(Command::NowPlaying(Some(timed_hint(
                "Old Video",
                6.6,
                false,
            ))))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(250)).await;
        assert_eq!(r.rx.borrow().track, None);
        r.cmd.send(Command::Shutdown).await.unwrap();
        r.h.await.unwrap();
    }

    #[tokio::test]
    async fn a_failed_check_is_quiet_while_the_player_keeps_time() {
        let mut r = rig(Some("Song"), cfg());
        r.rec.offline.store(true, Ordering::SeqCst);
        r.cmd
            .send(Command::NowPlaying(Some(timed_hint("Song", 30.0, true))))
            .await
            .unwrap();
        wait_for(&mut r.rx, Phase::Synced).await;
        // The confirming audio check fails, but the player keeps time.
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert!(r.rec.calls.load(Ordering::SeqCst) >= 1);
        let s = r.rx.borrow().clone();
        assert_eq!(s.problem, None);
        assert_eq!(s.phase, Phase::Synced);
        r.cmd.send(Command::Shutdown).await.unwrap();
        r.h.await.unwrap();
    }

    #[tokio::test]
    async fn the_offline_banner_clears_once_the_service_answers() {
        let mut r = rig(None, cfg());
        r.rec.offline.store(true, Ordering::SeqCst);
        wait_until(&mut r.rx, "the banner", |s| s.problem.is_some()).await;
        // Back online; the song isn't known, but the service answered.
        r.rec.offline.store(false, Ordering::SeqCst);
        wait_until(&mut r.rx, "no banner", |s| s.problem.is_none()).await;
        r.cmd.send(Command::Shutdown).await.unwrap();
        r.h.await.unwrap();
    }

    #[tokio::test]
    async fn a_song_the_recognizer_doesnt_know_stays_when_the_player_names_it() {
        let mut c = cfg();
        c.recheck_every = 0.1;
        let mut r = rig(None, c);
        r.cmd
            .send(Command::NowPlaying(Some(timed_hint("Stay", 56.0, true))))
            .await
            .unwrap();
        wait_until(&mut r.rx, "player song", |s| s.track.is_some()).await;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let s = r.rx.borrow().clone();
        assert_eq!(s.phase, Phase::Synced);
        assert_eq!(title(&s).as_deref(), Some("Stay"));
        r.cmd.send(Command::Shutdown).await.unwrap();
        r.h.await.unwrap();
    }

    #[tokio::test]
    async fn a_video_timeline_is_mapped_to_the_song_after_one_audio_check() {
        // The recognizer says the song is at 50 s + elapsed; the player (a video
        // with a 20 s intro) says 70 s + elapsed.
        let mut c = cfg();
        c.quick_clip = 0.2;
        let mut r = rig(Some("Song"), c);
        let at = (Instant::now() - r.start).as_secs_f64();
        r.cmd
            .send(Command::NowPlaying(Some(timed_hint(
                "Song",
                70.0 + at,
                true,
            ))))
            .await
            .unwrap();
        wait_until(&mut r.rx, "confirmed", |s| {
            s.track.as_ref().is_some_and(|t| t.provider == "fake")
        })
        .await;
        // The user seeks the video to 120 s, i.e. 100 s into the song. (The
        // fake recognizer can't follow seeks, so silence it.)
        *r.rec.song.lock().unwrap() = None;
        let at = (Instant::now() - r.start).as_secs_f64();
        r.cmd
            .send(Command::NowPlaying(Some(timed_hint("Song", 120.0, true))))
            .await
            .unwrap();
        let s = wait_until(&mut r.rx, "followed the seek", |s| {
            s.position.is_some_and(|p| p > 90.0)
        })
        .await;
        let expected = 100.0 + (s.at.unwrap() - r.start).as_secs_f64() - at;
        assert!(
            (s.position.unwrap() - expected).abs() < 0.3,
            "{:?} vs {expected}",
            s.position
        );
        r.cmd.send(Command::Shutdown).await.unwrap();
        r.h.await.unwrap();
    }

    /// Counts every read, so a test can prove nothing touched the audio.
    struct WatchedSource {
        reads: AtomicUsize,
    }
    impl AudioSource for WatchedSource {
        fn latest(&self, secs: f64) -> Option<AudioClip> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            Some(AudioClip {
                samples: vec![0.1; (secs * 16_000.0) as usize],
                end: Instant::now(),
            })
        }
    }

    /// Media-session mode: an empty recognizer chain. Returns the source so
    /// the test can check it was never read.
    type PlayerRig = (
        Arc<WatchedSource>,
        mpsc::Sender<Command>,
        watch::Receiver<Snapshot>,
        tokio::task::JoinHandle<()>,
    );

    fn player_only_rig() -> PlayerRig {
        player_only_rig_with(None)
    }

    fn player_only_rig_with(cache: Option<LyricsCache>) -> PlayerRig {
        let src = Arc::new(WatchedSource {
            reads: AtomicUsize::new(0),
        });
        let engine = Engine::new(
            cfg(),
            src.clone(),
            RecognizerChain {
                recognizers: vec![],
                fallback_on_no_match: false,
            },
            LyricsService {
                chain: LyricsChain {
                    providers: vec![Arc::new(FakeLyrics)],
                },
                cache,
            },
        );
        let (cmd, cmd_rx) = mpsc::channel(4);
        let (tx, rx) = watch::channel(engine.snapshot(Instant::now()));
        let h = tokio::spawn(engine.run(cmd_rx, tx));
        (src, cmd, rx, h)
    }

    #[tokio::test]
    async fn a_timing_fix_is_per_song_and_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let (_src, cmd, mut rx, h) = player_only_rig_with(Some(LyricsCache::new(dir.path())));
        let play = |t: &'static str| {
            let cmd = cmd.clone();
            async move {
                cmd.send(Command::NowPlaying(Some(timed_hint(t, 30.0, true))))
                    .await
                    .unwrap()
            }
        };
        play("Song").await;
        wait_until(&mut rx, "Song's lyrics", |s| {
            s.lyrics.is_some() && title(s).as_deref() == Some("Song")
        })
        .await;
        cmd.send(Command::Nudge(250)).await.unwrap();
        wait_until(&mut rx, "nudged", |s| s.nudge_ms == 250).await;
        // Another song starts in time.
        play("Other").await;
        let s = wait_until(&mut rx, "Other's lyrics", |s| {
            s.lyrics.is_some() && title(s).as_deref() == Some("Other")
        })
        .await;
        assert_eq!(s.nudge_ms, 0);
        // Back to the first song: its fix comes back.
        play("Song").await;
        let s = wait_until(&mut rx, "Song again", |s| {
            title(s).as_deref() == Some("Song")
        })
        .await;
        assert_eq!(s.nudge_ms, 250);
        cmd.send(Command::Shutdown).await.unwrap();
        h.await.unwrap();
    }

    #[tokio::test]
    async fn media_session_mode_follows_the_player_and_never_reads_audio() {
        let (src, cmd, mut rx, h) = player_only_rig();
        // Audio is "playing" (the source would return sound) but nobody asks.
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(rx.borrow().phase, Phase::Listening);
        cmd.send(Command::NowPlaying(Some(timed_hint("Song", 30.0, true))))
            .await
            .unwrap();
        let s = wait_until(&mut rx, "lyrics from the player", |s| s.lyrics.is_some()).await;
        assert_eq!(s.phase, Phase::Synced);
        assert!(s.lyrics.unwrap().is_synced());
        // Long past the audio pause and recheck times, still synced.
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(rx.borrow().phase, Phase::Synced);
        // Pause, seek and play come from the player alone.
        cmd.send(Command::NowPlaying(Some(timed_hint("Song", 31.0, false))))
            .await
            .unwrap();
        wait_for(&mut rx, Phase::Paused).await;
        cmd.send(Command::NowPlaying(Some(timed_hint("Song", 120.0, true))))
            .await
            .unwrap();
        wait_until(&mut rx, "jumped to 2:00", |s| {
            s.phase == Phase::Synced && s.position.is_some_and(|p| (p - 120.0).abs() < 0.3)
        })
        .await;
        // Listen again re-reads the player instead of listening.
        cmd.send(Command::Retry).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(title(&rx.borrow()).as_deref(), Some("Song"));
        // The session going away clears the song.
        cmd.send(Command::NowPlaying(None)).await.unwrap();
        wait_for(&mut rx, Phase::Listening).await;
        assert_eq!(src.reads.load(Ordering::SeqCst), 0, "audio was read");
        cmd.send(Command::Shutdown).await.unwrap();
        h.await.unwrap();
    }

    #[tokio::test]
    async fn media_session_mode_without_a_timeline_shows_lyrics_untimed() {
        let (src, cmd, mut rx, h) = player_only_rig();
        cmd.send(Command::NowPlaying(Some(MediaHint {
            playing: Some(true),
            ..MediaHint::titled("Song", "A")
        })))
        .await
        .unwrap();
        let s = wait_until(&mut rx, "lyrics", |s| s.lyrics.is_some()).await;
        let l = s.lyrics.unwrap();
        assert!(!l.is_synced());
        assert_eq!(l.plain.as_deref(), Some("a\nb"));
        assert_eq!(src.reads.load(Ordering::SeqCst), 0);
        cmd.send(Command::Shutdown).await.unwrap();
        h.await.unwrap();
    }

    #[tokio::test]
    async fn turning_listening_off_stops_recognition() {
        let mut r = rig(Some("T"), cfg());
        wait_for(&mut r.rx, Phase::Synced).await;
        r.cmd
            .send(Command::SetRecognizers(RecognizerChain {
                recognizers: vec![],
                fallback_on_no_match: false,
            }))
            .await
            .unwrap();
        r.cmd
            .send(Command::SetSource(
                Arc::new(crate::audio::NoAudio),
                0.0,
                0.0,
            ))
            .await
            .unwrap();
        wait_for(&mut r.rx, Phase::Listening).await;
        let calls = r.rec.calls.load(Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(r.rec.calls.load(Ordering::SeqCst), calls);
        assert_eq!(r.rx.borrow().phase, Phase::Listening);
        r.cmd.send(Command::Shutdown).await.unwrap();
        r.h.await.unwrap();
    }
}
