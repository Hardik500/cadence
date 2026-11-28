//! LRCLIB (https://lrclib.net): free, open, keyless synced lyrics.

use async_trait::async_trait;
use cadence_core::lrc::{Lyrics, parse_lrc};
use cadence_core::types::normalize;
use cadence_core::{LyricsProvider, ProviderError, Track};
use serde::Deserialize;

const ID: &str = "lrclib";

pub struct Lrclib {
    http: reqwest::Client,
    base: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub track_name: String,
    pub artist_name: String,
    pub album_name: Option<String>,
    pub duration: Option<f64>,
    #[serde(default)]
    pub instrumental: bool,
    pub plain_lyrics: Option<String>,
    pub synced_lyrics: Option<String>,
}

impl Lrclib {
    pub fn new(base: &str) -> Self {
        Lrclib {
            http: crate::http(),
            base: base.trim_end_matches('/').to_string(),
        }
    }

    pub async fn search(&self, track: &Track) -> Result<Vec<Record>, ProviderError> {
        let resp = self
            .http
            .get(format!("{}/api/search", self.base))
            .query(&[
                ("track_name", track.title.as_str()),
                ("artist_name", track.artist.as_str()),
            ])
            .send()
            .await
            .map_err(|e| ProviderError::Network(e.to_string()))?;
        if resp.status().as_u16() == 429 {
            return Err(ProviderError::RateLimited(ID.into()));
        }
        if !resp.status().is_success() {
            return Err(ProviderError::BadResponse(
                ID.into(),
                format!("HTTP {}", resp.status()),
            ));
        }
        resp.json()
            .await
            .map_err(|e| ProviderError::BadResponse(ID.into(), e.to_string()))
    }
}

/// Pick the best record: right song, synced if possible, closest duration.
pub fn best(track: &Track, records: &[Record]) -> Option<Record> {
    let title = normalize(&track.title);
    let artist = normalize(&track.artist);
    let primary = |a: &str| {
        a.split([',', '&'])
            .next()
            .map(normalize)
            .unwrap_or_default()
    };
    records
        .iter()
        .filter(|r| {
            let rt = normalize(&r.track_name);
            let ra = normalize(&r.artist_name);
            (rt == title || rt.starts_with(&title) || title.starts_with(&rt))
                && (ra == artist
                    || ra.contains(&primary(&track.artist))
                    || artist.contains(&primary(&r.artist_name)))
        })
        .min_by(|a, b| score(track, a).total_cmp(&score(track, b)))
        .cloned()
}

fn score(track: &Track, r: &Record) -> f64 {
    let synced = r
        .synced_lyrics
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let mut s = if synced { 0.0 } else { 1000.0 };
    if let (Some(a), Some(b)) = (track.duration_secs, r.duration) {
        s += (a - b).abs();
    }
    if let (Some(a), Some(b)) = (&track.album, &r.album_name)
        && normalize(a) == normalize(b)
    {
        s -= 1.0;
    }
    s
}

#[async_trait]
impl LyricsProvider for Lrclib {
    fn id(&self) -> &'static str {
        ID
    }

    async fn lyrics(&self, track: &Track) -> Result<Option<Lyrics>, ProviderError> {
        let records = self.search(track).await?;
        Ok(best(track, &records).map(|r| Lyrics {
            synced: r
                .synced_lyrics
                .as_deref()
                .map(parse_lrc)
                .unwrap_or_default(),
            plain: r.plain_lyrics.filter(|p| !p.trim().is_empty()),
            instrumental: r.instrumental,
            duration_secs: r.duration,
            source: ID.into(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(name: &str, artist: &str, dur: f64, synced: bool) -> Record {
        Record {
            track_name: name.into(),
            artist_name: artist.into(),
            album_name: None,
            duration: Some(dur),
            instrumental: false,
            plain_lyrics: Some("x".into()),
            synced_lyrics: synced.then(|| "[00:01.00]x".into()),
        }
    }

    #[test]
    fn prefers_synced_then_closest_duration() {
        let t = Track {
            title: "Heat Waves".into(),
            artist: "Glass Animals".into(),
            album: None,
            duration_secs: Some(238.0),
            isrc: None,
            cover_url: None,
            provider: "t".into(),
            provider_track_id: None,
        };
        let rs = vec![
            rec("Heat Waves", "Glass Animals", 238.0, false),
            rec("Heat Waves", "Glass Animals", 190.0, true),
            rec("Heat Waves", "Glass Animals", 239.0, true),
            rec("Other Song", "Glass Animals", 238.0, true),
        ];
        assert_eq!(best(&t, &rs).unwrap().duration, Some(239.0));
    }
}
