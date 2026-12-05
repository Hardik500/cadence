//! On-disk lyrics cache, so a song you've heard before costs no requests.
//! One JSON file per song; misses are cached too, for a few days. The file
//! also keeps the user's timing correction for those lyrics, so it comes
//! back when the song plays again.

use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::lrc::Lyrics;
use crate::types::Track;

const MISS_TTL: Duration = Duration::from_secs(3 * 24 * 3600);

#[derive(Serialize, Deserialize)]
struct Entry {
    saved_at: u64,
    lyrics: Option<Lyrics>,
    /// Timing correction for these lyrics, in ms (positive = earlier).
    #[serde(default, skip_serializing_if = "is_zero")]
    nudge_ms: i64,
}

fn is_zero(v: &i64) -> bool {
    *v == 0
}

pub struct LyricsCache {
    dir: PathBuf,
}

pub enum Cached {
    Hit(Lyrics),
    KnownMiss,
    Unknown,
}

impl LyricsCache {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        LyricsCache { dir: dir.into() }
    }

    fn path(&self, track: &Track) -> PathBuf {
        let mut h = Sha256::new();
        // v2: lyrics are now chosen by consensus timing; don't reuse 0.1.0 picks.
        h.update(b"v2|");
        h.update(track.identity().as_bytes());
        // Different cuts of a song have different timings.
        if let Some(d) = track.duration_secs {
            h.update(format!("|{}", (d / 5.0).round() as i64).as_bytes());
        }
        let hex: String = h
            .finalize()
            .iter()
            .take(16)
            .map(|b| format!("{b:02x}"))
            .collect();
        self.dir.join(format!("{hex}.json"))
    }

    fn read(&self, track: &Track) -> Option<Entry> {
        let bytes = std::fs::read(self.path(track)).ok()?;
        serde_json::from_slice::<Entry>(&bytes).ok()
    }

    fn write(&self, track: &Track, e: &Entry) {
        if std::fs::create_dir_all(&self.dir).is_ok() {
            let path = self.path(track);
            let tmp = path.with_extension("tmp");
            if std::fs::write(&tmp, serde_json::to_vec(e).unwrap_or_default()).is_ok() {
                let _ = std::fs::rename(tmp, path);
            }
        }
    }

    pub fn get(&self, track: &Track) -> Cached {
        let Some(e) = self.read(track) else {
            return Cached::Unknown;
        };
        match e.lyrics {
            Some(l) => Cached::Hit(l),
            None if now().saturating_sub(e.saved_at) < MISS_TTL.as_secs() => Cached::KnownMiss,
            None => Cached::Unknown,
        }
    }

    pub fn put(&self, track: &Track, lyrics: Option<&Lyrics>) {
        let e = Entry {
            saved_at: now(),
            lyrics: lyrics.cloned(),
            // A refetch keeps the user's correction.
            nudge_ms: self.nudge_ms(track),
        };
        self.write(track, &e);
    }

    /// The saved timing correction for this song's lyrics, or 0.
    pub fn nudge_ms(&self, track: &Track) -> i64 {
        self.read(track).map_or(0, |e| e.nudge_ms)
    }

    /// Save a timing correction. Only songs with cached lyrics keep one
    /// (there is nothing to correct otherwise).
    pub fn set_nudge_ms(&self, track: &Track, ms: i64) {
        if let Some(mut e) = self.read(track)
            && e.lyrics.is_some()
        {
            e.nudge_ms = ms;
            self.write(track, &e);
        }
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(d: f64) -> Track {
        Track {
            title: "Song (Remastered)".into(),
            artist: "Artist".into(),
            album: None,
            duration_secs: Some(d),
            isrc: None,
            cover_url: None,
            provider: "x".into(),
            provider_track_id: None,
        }
    }

    #[test]
    fn round_trips_hits_and_misses() {
        let dir = tempfile::tempdir().unwrap();
        let c = LyricsCache::new(dir.path());
        assert!(matches!(c.get(&track(200.0)), Cached::Unknown));
        let l = Lyrics {
            plain: Some("x".into()),
            source: "t".into(),
            ..Default::default()
        };
        c.put(&track(200.0), Some(&l));
        assert!(matches!(c.get(&track(201.0)), Cached::Hit(ref h) if h == &l));
        c.put(&track(300.0), None);
        assert!(matches!(c.get(&track(300.0)), Cached::KnownMiss));
    }

    #[test]
    fn keeps_a_timing_correction_per_song() {
        let dir = tempfile::tempdir().unwrap();
        let c = LyricsCache::new(dir.path());
        let l = Lyrics {
            plain: Some("x".into()),
            source: "t".into(),
            ..Default::default()
        };
        c.set_nudge_ms(&track(200.0), 300);
        assert_eq!(c.nudge_ms(&track(200.0)), 0, "no lyrics, nothing to keep");
        c.put(&track(200.0), Some(&l));
        c.set_nudge_ms(&track(200.0), 300);
        assert_eq!(c.nudge_ms(&track(200.0)), 300);
        assert_eq!(c.nudge_ms(&track(300.0)), 0, "other songs untouched");
        c.put(&track(200.0), Some(&l));
        assert_eq!(c.nudge_ms(&track(200.0)), 300, "a refetch keeps it");
        assert!(matches!(c.get(&track(200.0)), Cached::Hit(_)));
        // Files from before 0.2.0 have no nudge_ms.
        let p = c.path(&track(200.0));
        std::fs::write(&p, r#"{"saved_at":1,"lyrics":null}"#).unwrap();
        assert_eq!(c.nudge_ms(&track(200.0)), 0);
    }
}
