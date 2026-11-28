//! Shazam recognizer for Cadence.
//!
//! The fingerprint generator and signature format are adapted from SongRec
//! (GPL-3.0-or-later). The HTTP call targets Shazam's unofficial endpoint, the
//! same one SongRec uses: free and keyless, but it can change or be blocked
//! without notice, which is why Cadence keeps AudD wired as a backup and keeps
//! this crate optional (a non-GPL or licensed public build can drop it).

mod algorithm;
mod hanning;
mod signature_format;
mod user_agent;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use cadence_core::types::Alternative;
use cadence_core::{AudioClip, ProviderError, Recognition, Recognizer, SAMPLE_RATE, Track};
use serde_json::{Value, json};

pub use algorithm::SignatureGenerator;
pub use signature_format::DecodedSignature;

const ID: &str = "shazam";

pub struct Shazam {
    http: reqwest::Client,
    endpoint: String,
    /// Apple Music track id → duration, so re-checks don't look it up again.
    durations: std::sync::Mutex<std::collections::HashMap<String, Option<f64>>>,
}

impl Default for Shazam {
    fn default() -> Self {
        Self::new()
    }
}

impl Shazam {
    pub fn new() -> Self {
        Shazam {
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(15))
                .http1_only()
                .build()
                .expect("http client"),
            endpoint: "https://amp.shazam.com/discovery/v5/en/US/android/-/tag".into(),
            durations: Default::default(),
        }
    }

    /// Raw Shazam JSON for a clip. Exposed for the spike tools.
    pub async fn query(&self, clip: &AudioClip) -> Result<Value, ProviderError> {
        // Shazam signatures cover at most ~12 s; send the newest part.
        let max = 12 * SAMPLE_RATE as usize;
        let samples = &clip.samples[clip.samples.len().saturating_sub(max)..];
        let sig = SignatureGenerator::make_signature_from_buffer(samples);
        let uri = sig
            .encode_to_uri()
            .map_err(|e| ProviderError::BadResponse(ID.into(), e.to_string()))?;
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let body = json!({
            "geolocation": { "altitude": 300, "latitude": 45, "longitude": 2 },
            "signature": {
                "samplems": (samples.len() as u64 * 1000) / SAMPLE_RATE as u64,
                "timestamp": ts,
                "uri": uri,
            },
            "timestamp": ts,
            "timezone": "Europe/Paris",
        });
        let u1 = uuid::Uuid::new_v4();
        let u2 = uuid::Uuid::new_v4();
        let url = format!(
            "{}/{}/{}?sync=true&webv3=true&sampling=true&connected=&shazamapiversion=v3&sharehub=true&video=v3",
            self.endpoint,
            u1.hyphenated().to_string().to_uppercase(),
            u2.hyphenated()
        );
        let ua = user_agent::USER_AGENTS[u1.as_bytes()[0] as usize % user_agent::USER_AGENTS.len()];
        let resp = self
            .http
            .post(url)
            .header("User-Agent", ua)
            .header("Content-Language", "en_US")
            .json(&body)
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
        resp.json::<Value>()
            .await
            .map_err(|e| ProviderError::BadResponse(ID.into(), e.to_string()))
    }
}

#[async_trait]
impl Recognizer for Shazam {
    fn id(&self) -> &'static str {
        ID
    }

    async fn recognize(&self, clip: &AudioClip) -> Result<Option<Recognition>, ProviderError> {
        let max = 12.0;
        let sent = clip.duration_secs().min(max);
        let v = self.query(clip).await?;
        let mut rec = parse_response(&v, sent);
        // Shazam doesn't return the length; Apple's public lookup does, and
        // the length is what picks the right lyrics upload.
        if let Some(r) = rec.as_mut()
            && let Some(id) = apple_track_id(&v)
        {
            r.track.duration_secs = self.duration(&id).await;
        }
        Ok(rec)
    }
}

impl Shazam {
    async fn duration(&self, apple_id: &str) -> Option<f64> {
        if let Some(d) = self.durations.lock().unwrap().get(apple_id) {
            return *d;
        }
        let d = async {
            let v: Value = self
                .http
                .get("https://itunes.apple.com/lookup")
                .query(&[("id", apple_id)])
                .timeout(Duration::from_secs(4))
                .send()
                .await
                .ok()?
                .json()
                .await
                .ok()?;
            v.pointer("/results/0/trackTimeMillis")?
                .as_f64()
                .map(|ms| ms / 1000.0)
        }
        .await;
        self.durations
            .lock()
            .unwrap()
            .insert(apple_id.to_string(), d);
        d
    }
}

/// The Apple Music track id Shazam links to, if any.
pub fn apple_track_id(v: &Value) -> Option<String> {
    v.pointer("/track/hub/actions")?
        .as_array()?
        .iter()
        .find(|a| a.get("type").and_then(Value::as_str) == Some("applemusicplay"))?
        .get("id")?
        .as_str()
        .map(str::to_string)
}

/// Turn Shazam's JSON into a [`Recognition`]. `sent_secs` is the length of the
/// clip that was fingerprinted: Shazam's `offset` is the song position at the
/// *start* of the sample, and Cadence normalises to the end.
pub fn parse_response(v: &Value, sent_secs: f64) -> Option<Recognition> {
    let m = v.get("matches")?.as_array()?.first()?;
    let offset = m.get("offset")?.as_f64()?;
    let t = v.get("track")?;
    let title = t.get("title")?.as_str()?.to_string();
    let artist = t
        .get("subtitle")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let meta = |name: &str| -> Option<String> {
        t.get("sections")?.as_array()?.iter().find_map(|s| {
            s.get("metadata")?.as_array()?.iter().find_map(|m| {
                (m.get("title")?.as_str()? == name)
                    .then(|| m.get("text")?.as_str().map(str::to_string))?
            })
        })
    };
    let skew = m.get("timeskew").and_then(Value::as_f64).unwrap_or(0.0);
    // Ignore measurement noise around normal speed.
    let rate = if skew.abs() > 0.008 { 1.0 + skew } else { 1.0 };
    Some(Recognition {
        track: Track {
            title,
            artist,
            album: meta("Album"),
            duration_secs: None,
            isrc: t.get("isrc").and_then(Value::as_str).map(str::to_string),
            cover_url: t
                .get("images")
                .and_then(|i| i.get("coverarthq").or_else(|| i.get("coverart")))
                .and_then(Value::as_str)
                .map(str::to_string),
            provider: ID.into(),
            provider_track_id: t.get("key").and_then(Value::as_str).map(str::to_string),
        },
        // `timeskew` is the heard audio's speed relative to the catalogue
        // recording, minus one (measured: a clip played at 0.96× gives
        // −0.039). The clip covers `sent_secs × rate` of the recording.
        offset_secs: offset + sent_secs * rate,
        rate,
        alternatives: v
            .get("matches")
            .and_then(Value::as_array)
            .map(|ms| {
                ms.iter()
                    .filter_map(|m| {
                        let skew = m.get("timeskew").and_then(Value::as_f64).unwrap_or(0.0);
                        let r = if skew.abs() > 0.008 { 1.0 + skew } else { 1.0 };
                        Some(Alternative {
                            id: m.get("id")?.as_str()?.to_string(),
                            offset_secs: m.get("offset")?.as_f64()? + sent_secs * r,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_match() {
        let v = json!({
            "matches": [{"id": "1", "offset": 61.25, "timeskew": 0.0001}],
            "track": {
                "key": "123", "title": "Song", "subtitle": "Artist", "isrc": "USX",
                "images": {"coverart": "https://x/a.jpg"},
                "sections": [{"type": "SONG", "metadata": [{"title": "Album", "text": "LP"}]}]
            }
        });
        let r = parse_response(&v, 8.0).unwrap();
        assert_eq!(r.track.title, "Song");
        assert_eq!(r.rate, 1.0, "tiny skews are noise");
        assert_eq!(r.track.album.as_deref(), Some("LP"));
        assert!((r.offset_secs - 69.25).abs() < 1e-9);
    }

    #[test]
    fn a_slowed_version_reports_its_speed() {
        let v = json!({
            "matches": [{"id": "1", "offset": 60.0, "timeskew": -0.04}],
            "track": {"key": "1", "title": "Song", "subtitle": "Artist"}
        });
        let r = parse_response(&v, 6.0).unwrap();
        assert!((r.rate - 0.96).abs() < 1e-9);
        assert!((r.offset_secs - (60.0 + 6.0 * 0.96)).abs() < 1e-9);
    }

    #[test]
    fn every_matched_recording_keeps_its_own_position() {
        // A clip 122 s into an album cut also matches a single edit at 56.9 s.
        let v = json!({
            "matches": [{"id": "edit", "offset": 56.89}, {"id": "album", "offset": 122.0}],
            "track": {"key": "edit", "title": "Song", "subtitle": "Artist"}
        });
        let r = parse_response(&v, 5.0).unwrap();
        let album = r.alternatives.iter().find(|a| a.id == "album").unwrap();
        assert!((album.offset_secs - 127.0).abs() < 1e-9);
        assert!((r.offset_secs - 61.89).abs() < 1e-9);
    }

    #[test]
    fn no_match_is_none() {
        assert!(parse_response(&json!({"matches": [], "retryms": 6000}), 8.0).is_none());
    }

    #[test]
    fn signature_round_trips() {
        // A 10 s chirp gives a non-trivial signature that decodes back.
        let samples: Vec<f32> = (0..160_000)
            .map(|i| (i as f32 * (0.02 + i as f32 * 1e-7)).sin() * 0.5)
            .collect();
        let sig = SignatureGenerator::make_signature_from_buffer(&samples);
        let uri = sig.encode_to_uri().unwrap();
        let back = DecodedSignature::decode_from_uri(&uri).unwrap();
        assert_eq!(back.number_samples, 160_000);
        assert!(
            sig.frequency_band_to_sound_peaks
                .iter()
                .map(Vec::len)
                .sum::<usize>()
                > 0
        );
    }
}
