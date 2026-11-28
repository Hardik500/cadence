//! The OS "now playing" feed, used only as a hint that the song changed.
//!
//! On Windows this is the media-controls session (what the volume flyout
//! shows): Spotify, browsers, Apple Music, most players. Cadence still
//! recognises by audio; a title change just makes it re-check immediately
//! instead of waiting for the next periodic check. Elsewhere `watch` reports
//! nothing and Cadence relies on audio alone.

use std::sync::mpsc;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NowPlaying {
    pub title: String,
    pub artist: String,
    /// The app that owns the session, e.g. "Spotify.exe".
    pub app: String,
}

/// Poll the OS feed once a second and call `on_change` whenever the current
/// item changes (including to `None`). Runs until `stop` is dropped.
pub fn watch(on_change: impl Fn(Option<NowPlaying>) + Send + 'static) -> mpsc::Sender<()> {
    let (stop, rx) = mpsc::channel::<()>();
    let _ = std::thread::Builder::new()
        .name("cadence-nowplaying".into())
        .spawn(move || {
            let mut last: Option<Option<NowPlaying>> = None;
            loop {
                let now = current();
                if last.as_ref() != Some(&now) {
                    log::info!("now playing: {now:?}");
                    on_change(now.clone());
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

#[cfg(windows)]
pub fn current() -> Option<NowPlaying> {
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager as Manager;
    let read = || -> windows::core::Result<NowPlaying> {
        let mgr = Manager::RequestAsync()?.join()?;
        let s = mgr.GetCurrentSession()?;
        let props = s.TryGetMediaPropertiesAsync()?.join()?;
        Ok(NowPlaying {
            title: props.Title()?.to_string(),
            artist: props.Artist()?.to_string(),
            app: s.SourceAppUserModelId()?.to_string(),
        })
    };
    read().ok().filter(|n| !n.title.trim().is_empty())
}

#[cfg(not(windows))]
pub fn current() -> Option<NowPlaying> {
    None
}
