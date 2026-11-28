//! Concrete providers and the registry that turns [`Settings`] into chains.
//!
//! Adding a provider (a licensed recognizer, a licensed lyrics API, a relay
//! that holds keys server-side) means implementing the trait in its own
//! module and adding one arm to [`recognizers`] or [`lyrics`].

pub mod audd;
pub mod lrclib;

use std::sync::Arc;
use std::time::Duration;

use cadence_core::config::Settings;
use cadence_core::provider::{LyricsChain, LyricsProvider, Recognizer, RecognizerChain};

pub const USER_AGENT: &str = concat!(
    "Cadence/",
    env!("CARGO_PKG_VERSION"),
    " (desktop synced-lyrics app)"
);

pub(crate) fn http() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(15))
        .build()
        .expect("http client")
}

/// The recognizers enabled in settings, in the configured order.
pub fn recognizers(s: &Settings) -> RecognizerChain {
    let r = &s.recognition;
    let mut out: Vec<Arc<dyn Recognizer>> = Vec::new();
    for id in &r.order {
        match id.as_str() {
            #[cfg(feature = "shazam")]
            "shazam" if r.shazam.enabled => out.push(Arc::new(cadence_shazam::Shazam::new())),
            "audd" if r.audd.enabled => {
                if r.audd.api_token.trim().is_empty() {
                    log::warn!("AudD is enabled but has no API token; skipping it");
                } else {
                    out.push(Arc::new(audd::Audd::new(
                        &r.audd.endpoint,
                        &r.audd.api_token,
                    )));
                }
            }
            _ => {}
        }
    }
    RecognizerChain {
        recognizers: out,
        fallback_on_no_match: r.fallback_on_no_match,
    }
}

pub fn lyrics(s: &Settings) -> LyricsChain {
    let mut out: Vec<Arc<dyn LyricsProvider>> = Vec::new();
    for id in &s.lyrics.order {
        if id == "lrclib" {
            out.push(Arc::new(lrclib::Lrclib::new(&s.lyrics.lrclib_endpoint)));
        }
    }
    LyricsChain { providers: out }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_settings_give_shazam_only() {
        let c = recognizers(&Settings::default());
        let ids: Vec<_> = c.recognizers.iter().map(|r| r.id()).collect();
        assert_eq!(
            ids,
            if cfg!(feature = "shazam") {
                vec!["shazam"]
            } else {
                vec![]
            }
        );
    }

    #[test]
    fn audd_needs_enabling_and_a_token() {
        let mut s = Settings::default();
        s.recognition.audd.enabled = true;
        assert!(!recognizers(&s).recognizers.iter().any(|r| r.id() == "audd"));
        s.recognition.audd.api_token = "k".into();
        assert!(recognizers(&s).recognizers.iter().any(|r| r.id() == "audd"));
    }
}
