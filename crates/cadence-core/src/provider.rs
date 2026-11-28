//! The seams that make Cadence provider-neutral.
//!
//! A personal build wires Shazam + LRCLIB. A public build can register a
//! licensed recognizer (ACRCloud, AudD via a key-holding relay) and a licensed
//! lyrics catalogue without touching the engine.

use std::sync::Arc;

use async_trait::async_trait;

use crate::audio::AudioClip;
use crate::lrc::Lyrics;
use crate::types::{Recognition, Track};

#[derive(Debug, Clone, thiserror::Error)]
pub enum ProviderError {
    #[error("network error: {0}")]
    Network(String),
    #[error("rate limited by {0}")]
    RateLimited(String),
    #[error("{0} is not configured: {1}")]
    NotConfigured(String, String),
    #[error("unexpected response from {0}: {1}")]
    BadResponse(String, String),
}

#[async_trait]
pub trait Recognizer: Send + Sync {
    /// Short stable id used in settings, e.g. "shazam".
    fn id(&self) -> &'static str;
    /// `Ok(None)` means the service answered but found no match.
    async fn recognize(&self, clip: &AudioClip) -> Result<Option<Recognition>, ProviderError>;
}

#[async_trait]
pub trait LyricsProvider: Send + Sync {
    fn id(&self) -> &'static str;
    async fn lyrics(&self, track: &Track) -> Result<Option<Lyrics>, ProviderError>;
}

/// Recognizers tried in order. A provider error (down, blocked, rate limited)
/// always falls through to the next one; "no match" only does when
/// `fallback_on_no_match` is set, so a paid backup isn't charged for silence
/// or songs nobody knows.
pub struct RecognizerChain {
    pub recognizers: Vec<Arc<dyn Recognizer>>,
    pub fallback_on_no_match: bool,
}

impl RecognizerChain {
    pub fn is_empty(&self) -> bool {
        self.recognizers.is_empty()
    }

    pub async fn recognize(&self, clip: &AudioClip) -> Result<Option<Recognition>, ProviderError> {
        let mut last_err = None;
        for r in &self.recognizers {
            match r.recognize(clip).await {
                Ok(Some(rec)) => return Ok(Some(rec)),
                Ok(None) if !self.fallback_on_no_match => return Ok(None),
                Ok(None) => last_err = None,
                Err(e) => {
                    log::warn!("recognizer {} failed: {e}", r.id());
                    last_err = Some(e);
                }
            }
        }
        match last_err {
            Some(e) => Err(e),
            None => Ok(None),
        }
    }
}

/// Lyrics providers tried in order until one has synced lyrics; the first
/// plain-only answer is kept as a fallback.
pub struct LyricsChain {
    pub providers: Vec<Arc<dyn LyricsProvider>>,
}

impl LyricsChain {
    pub async fn lyrics(&self, track: &Track) -> Result<Option<Lyrics>, ProviderError> {
        let mut plain: Option<Lyrics> = None;
        let mut last_err = None;
        for p in &self.providers {
            match p.lyrics(track).await {
                Ok(Some(l)) if l.is_synced() => return Ok(Some(l)),
                Ok(Some(l)) => {
                    plain.get_or_insert(l);
                }
                Ok(None) => {}
                Err(e) => last_err = Some(e),
            }
        }
        match (plain, last_err) {
            (Some(l), _) => Ok(Some(l)),
            (None, Some(e)) => Err(e),
            (None, None) => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;

    struct Fixed(
        &'static str,
        Result<Option<Recognition>, ProviderError>,
        AtomicUsize,
    );
    #[async_trait]
    impl Recognizer for Fixed {
        fn id(&self) -> &'static str {
            self.0
        }
        async fn recognize(&self, _: &AudioClip) -> Result<Option<Recognition>, ProviderError> {
            self.2.fetch_add(1, Ordering::SeqCst);
            self.1.clone()
        }
    }

    fn rec(title: &str) -> Recognition {
        Recognition {
            track: Track {
                title: title.into(),
                artist: "A".into(),
                album: None,
                duration_secs: None,
                isrc: None,
                cover_url: None,
                provider: "t".into(),
                provider_track_id: None,
            },
            offset_secs: 1.0,
            alternatives: vec![],
            rate: 1.0,
        }
    }

    fn clip() -> AudioClip {
        AudioClip {
            samples: vec![],
            end: Instant::now(),
        }
    }

    #[tokio::test]
    async fn errors_fall_through_but_no_match_does_not() {
        let down = Arc::new(Fixed(
            "a",
            Err(ProviderError::Network("x".into())),
            AtomicUsize::new(0),
        ));
        let backup = Arc::new(Fixed("b", Ok(Some(rec("S"))), AtomicUsize::new(0)));
        let chain = RecognizerChain {
            recognizers: vec![down.clone(), backup.clone()],
            fallback_on_no_match: false,
        };
        assert_eq!(
            chain.recognize(&clip()).await.unwrap().unwrap().track.title,
            "S"
        );

        let none = Arc::new(Fixed("a", Ok(None), AtomicUsize::new(0)));
        let backup2 = Arc::new(Fixed("b", Ok(Some(rec("S"))), AtomicUsize::new(0)));
        let chain = RecognizerChain {
            recognizers: vec![none, backup2.clone()],
            fallback_on_no_match: false,
        };
        assert!(chain.recognize(&clip()).await.unwrap().is_none());
        assert_eq!(
            backup2.2.load(Ordering::SeqCst),
            0,
            "paid backup must not be called on no-match"
        );
    }
}
