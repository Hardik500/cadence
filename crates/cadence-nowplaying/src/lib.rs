//! What the OS media session says is playing.
//!
//! * Windows: the media-controls session (what the volume flyout shows):
//!   Spotify, browsers with media sessions (YouTube, YouTube Music…), Apple
//!   Music, most players. Title, artist, album, length, position, play state.
//! * Linux: MPRIS over D-Bus, which nearly every player and browser exposes.
//! * macOS: Apple closed the private "Now Playing" API to third-party apps in
//!   macOS 15.4, so Cadence listens to audio only there.
//!
//! Positions are only as good as the player's reports, so Cadence treats this
//! as a fast first answer and confirms timing with one short audio check.

use std::sync::mpsc;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub struct NowPlaying {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    /// The app that owns the session, e.g. "Spotify.exe".
    pub app: String,
    /// Track length, when the player reports one.
    pub duration: Option<f64>,
    /// Playback position in seconds as of `at`, when the player reports one.
    pub position: Option<f64>,
    /// `None` when the player doesn't say.
    pub playing: Option<bool>,
    pub at: Instant,
}

impl NowPlaying {
    /// Same item, ignoring position and time.
    pub fn same_item(&self, o: &NowPlaying) -> bool {
        self.title == o.title && self.artist == o.artist && self.app == o.app
    }

    /// Position extrapolated to `now` (it only advances while playing).
    pub fn position_at(&self, now: Instant) -> Option<f64> {
        let p = self.position?;
        Some(if self.playing == Some(false) {
            p
        } else {
            p + now.saturating_duration_since(self.at).as_secs_f64()
        })
    }
}

/// Poll the OS once a second. `on_update` gets every reading whose item, play
/// state or position (beyond normal progress) changed, plus `None` when the
/// session goes away. Runs until the returned sender is dropped.
pub fn watch(on_update: impl Fn(Option<NowPlaying>) + Send + 'static) -> mpsc::Sender<()> {
    let (stop, rx) = mpsc::channel::<()>();
    let _ = std::thread::Builder::new()
        .name("cadence-nowplaying".into())
        .spawn(move || {
            let mut reader = Reader::new();
            let mut last: Option<Option<NowPlaying>> = None;
            loop {
                let now = reader.read();
                let changed = match (&last, &now) {
                    (None, _) => true,
                    (Some(None), None) => false,
                    (Some(Some(a)), Some(b)) => {
                        !a.same_item(b)
                        || a.playing != b.playing
                        || a.duration != b.duration
                        // A jump beyond normal progress: a seek, or the player
                        // starting to report a position.
                        || match (a.position_at(b.at), b.position) {
                            (Some(x), Some(y)) => (x - y).abs() > 1.5,
                            (x, y) => x.is_some() != y.is_some(),
                        }
                    }
                    _ => true,
                };
                if changed {
                    log::info!("now playing: {now:?}");
                    on_update(now.clone());
                    last = Some(now);
                }
                match rx.recv_timeout(Duration::from_secs(1)) {
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    _ => return,
                }
            }
        });
    stop
}

/// Read the current item once.
pub fn current() -> Option<NowPlaying> {
    Reader::new().read()
}

#[cfg(windows)]
struct Reader;

#[cfg(windows)]
impl Reader {
    fn new() -> Self {
        Reader
    }

    fn read(&mut self) -> Option<NowPlaying> {
        use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager as Manager;
        use windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status;
        let read = || -> windows::core::Result<NowPlaying> {
            let at = Instant::now();
            let mgr = Manager::RequestAsync()?.join()?;
            let s = mgr.GetCurrentSession()?;
            let props = s.TryGetMediaPropertiesAsync()?.join()?;
            let status = s.GetPlaybackInfo()?.PlaybackStatus()?;
            let playing = match status {
                Status::Playing => Some(true),
                Status::Paused | Status::Stopped => Some(false),
                _ => None,
            };
            let tl = s.GetTimelineProperties()?;
            let ticks = |t: i64| t as f64 / 10_000_000.0;
            let end = ticks(tl.EndTime()?.Duration) - ticks(tl.StartTime()?.Duration);
            let updated = tl.LastUpdatedTime()?.UniversalTime;
            // Apps that don't publish a timeline report zeros.
            let (duration, position) = if end > 1.0 && updated > 0 {
                let mut pos = ticks(tl.Position()?.Duration);
                if playing == Some(true) {
                    // Position is as of LastUpdatedTime; bring it to now.
                    pos += (windows_now() - updated).max(0) as f64 / 10_000_000.0;
                }
                (Some(end), Some(pos.clamp(0.0, end)))
            } else {
                (None, None)
            };
            let album = props.AlbumTitle()?.to_string();
            Ok(NowPlaying {
                title: props.Title()?.to_string(),
                artist: props.Artist()?.to_string(),
                album: (!album.trim().is_empty()).then_some(album),
                app: s.SourceAppUserModelId()?.to_string(),
                duration,
                position,
                playing,
                at,
            })
        };
        read().ok().filter(|n| !n.title.trim().is_empty())
    }
}

/// Now as a Windows FILETIME (100 ns ticks since 1601-01-01 UTC).
#[cfg(windows)]
fn windows_now() -> i64 {
    let unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    (unix.as_nanos() / 100) as i64 + 116_444_736_000_000_000
}

#[cfg(target_os = "linux")]
struct Reader {
    conn: Option<zbus::blocking::Connection>,
}

#[cfg(target_os = "linux")]
impl Reader {
    fn new() -> Self {
        Reader {
            conn: zbus::blocking::Connection::session().ok(),
        }
    }

    fn read(&mut self) -> Option<NowPlaying> {
        let conn = self.conn.as_ref()?;
        let dbus = zbus::blocking::fdo::DBusProxy::new(conn).ok()?;
        let mut best: Option<NowPlaying> = None;
        for name in dbus.list_names().ok()? {
            let name = name.to_string();
            if !name.starts_with("org.mpris.MediaPlayer2.") {
                continue;
            }
            if let Some(np) = mpris_player(conn, &name) {
                // Prefer a player that is actually playing.
                let better = best
                    .as_ref()
                    .is_none_or(|b| b.playing != Some(true) && np.playing == Some(true));
                if better {
                    best = Some(np);
                }
            }
        }
        best
    }
}

#[cfg(target_os = "linux")]
fn mpris_player(conn: &zbus::blocking::Connection, name: &str) -> Option<NowPlaying> {
    use std::collections::HashMap;
    use zbus::zvariant::OwnedValue;
    let at = Instant::now();
    let p = zbus::blocking::Proxy::new(
        conn,
        name,
        "/org/mpris/MediaPlayer2",
        "org.mpris.MediaPlayer2.Player",
    )
    .ok()?;
    let status: String = p.get_property("PlaybackStatus").ok()?;
    let meta: HashMap<String, OwnedValue> = p.get_property("Metadata").ok()?;
    let text = |k: &str| {
        meta.get(k)
            .and_then(|v| String::try_from(v.try_clone().ok()?).ok())
    };
    let list = |k: &str| {
        meta.get(k)
            .and_then(|v| Vec::<String>::try_from(v.try_clone().ok()?).ok())
            .map(|v| v.join(", "))
    };
    let micros = |v: &OwnedValue| -> Option<f64> {
        let v = v.try_clone().ok()?;
        i64::try_from(v.try_clone().ok()?)
            .ok()
            .map(|x| x as f64)
            .or_else(|| u64::try_from(v).ok().map(|x| x as f64))
    };
    let title = text("xesam:title")?;
    let duration = meta
        .get("mpris:length")
        .and_then(micros)
        .map(|us| us / 1e6)
        .filter(|d| *d > 1.0);
    let position = duration
        .and_then(|_| p.get_property::<i64>("Position").ok())
        .map(|us| us as f64 / 1e6);
    Some(NowPlaying {
        title,
        artist: list("xesam:artist").unwrap_or_default(),
        album: text("xesam:album").filter(|a| !a.trim().is_empty()),
        app: name
            .trim_start_matches("org.mpris.MediaPlayer2.")
            .to_string(),
        duration,
        position,
        playing: match status.as_str() {
            "Playing" => Some(true),
            "Paused" | "Stopped" => Some(false),
            _ => None,
        },
        at,
    })
}

#[cfg(not(any(windows, target_os = "linux")))]
struct Reader;

#[cfg(not(any(windows, target_os = "linux")))]
impl Reader {
    fn new() -> Self {
        Reader
    }
    fn read(&mut self) -> Option<NowPlaying> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn position_advances_only_while_playing() {
        let at = Instant::now();
        let mut n = NowPlaying {
            title: "t".into(),
            artist: "a".into(),
            album: None,
            app: "x".into(),
            duration: Some(200.0),
            position: Some(10.0),
            playing: Some(true),
            at,
        };
        assert!((n.position_at(at + Duration::from_secs(5)).unwrap() - 15.0).abs() < 1e-9);
        n.playing = Some(false);
        assert_eq!(n.position_at(at + Duration::from_secs(5)), Some(10.0));
    }
}
