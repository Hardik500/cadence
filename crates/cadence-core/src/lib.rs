//! Provider-neutral core of Cadence.
//!
//! Nothing in this crate knows about Shazam, AudD, LRCLIB or any OS audio API.
//! Those live behind the [`provider::Recognizer`], [`provider::LyricsProvider`]
//! and [`audio::AudioSource`] traits so they can be swapped (for example for a
//! licensed recognizer and lyrics catalogue in a public release).

pub mod audio;
pub mod cache;
pub mod clock;
pub mod config;
pub mod engine;
pub mod lrc;
pub mod provider;
pub mod resample;
pub mod types;

pub use audio::{AudioClip, AudioSource, NoAudio, Ring, SAMPLE_RATE};
pub use lrc::{LyricLine, Lyrics};
pub use provider::{LyricsProvider, ProviderError, Recognizer};
pub use types::{Recognition, Track};
