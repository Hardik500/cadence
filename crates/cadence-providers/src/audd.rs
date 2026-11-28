//! AudD (https://audd.io): paid recognition API, wired as an optional backup.
//!
//! `endpoint` can point at a relay that speaks AudD's protocol and adds the
//! key server-side, so a public build never ships a key.

use async_trait::async_trait;
use cadence_core::{AudioClip, ProviderError, Recognition, Recognizer, Track};
use serde_json::Value;

const ID: &str = "audd";

pub struct Audd {
    http: reqwest::Client,
    endpoint: String,
    token: String,
}

impl Audd {
    pub fn new(endpoint: &str, token: &str) -> Self {
        Audd {
            http: crate::http(),
            endpoint: endpoint.to_string(),
            token: token.trim().to_string(),
        }
    }
}

#[async_trait]
impl Recognizer for Audd {
    fn id(&self) -> &'static str {
        ID
    }

    async fn recognize(&self, clip: &AudioClip) -> Result<Option<Recognition>, ProviderError> {
        let part = reqwest::multipart::Part::bytes(clip.to_wav())
            .file_name("clip.wav")
            .mime_str("audio/wav")
            .map_err(|e| ProviderError::Network(e.to_string()))?;
        let form = reqwest::multipart::Form::new()
            .text("api_token", self.token.clone())
            .text("return", "apple_music,spotify")
            .part("file", part);
        let resp = self
            .http
            .post(&self.endpoint)
            .multipart(form)
            .send()
            .await
            .map_err(|e| ProviderError::Network(e.to_string()))?;
        if resp.status().as_u16() == 429 {
            return Err(ProviderError::RateLimited(ID.into()));
        }
        let v: Value = resp
            .json()
            .await
            .map_err(|e| ProviderError::BadResponse(ID.into(), e.to_string()))?;
        parse_response(&v, clip.duration_secs())
    }
}

/// AudD's `timecode` ("mm:ss") is where the clip starts in the song; Cadence
/// normalises to the clip's end. AudD only gives whole seconds, so expect up
/// to ±0.5 s until the first re-check folds in.
pub fn parse_response(v: &Value, clip_secs: f64) -> Result<Option<Recognition>, ProviderError> {
    match v.get("status").and_then(Value::as_str) {
        Some("success") => {}
        _ => {
            let e = v.get("error");
            let code = e
                .and_then(|e| e.get("error_code"))
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let msg = e
                .and_then(|e| e.get("error_message"))
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            return Err(match code {
                900..=902 => ProviderError::NotConfigured(ID.into(), msg.into()),
                _ => ProviderError::BadResponse(ID.into(), format!("{code}: {msg}")),
            });
        }
    }
    let Some(r) = v.get("result").filter(|r| !r.is_null()) else {
        return Ok(None);
    };
    let s = |k: &str| r.get(k).and_then(Value::as_str).map(str::to_string);
    let tc = s("timecode")
        .and_then(|t| parse_timecode(&t))
        .unwrap_or(0.0);
    let spotify = r.get("spotify");
    let apple = r.get("apple_music");
    let duration = spotify
        .and_then(|x| x.get("duration_ms"))
        .and_then(Value::as_f64)
        .map(|ms| ms / 1000.0)
        .or_else(|| {
            apple
                .and_then(|a| a.get("durationInMillis"))
                .and_then(Value::as_f64)
                .map(|ms| ms / 1000.0)
        });
    let isrc = spotify
        .and_then(|x| x.pointer("/external_ids/isrc"))
        .or_else(|| apple.and_then(|a| a.get("isrc")))
        .and_then(Value::as_str)
        .map(str::to_string);
    let cover = apple
        .and_then(|a| a.pointer("/artwork/url"))
        .and_then(Value::as_str)
        .map(|u| u.replace("{w}", "600").replace("{h}", "600"));
    Ok(Some(Recognition {
        track: Track {
            title: s("title").unwrap_or_default(),
            artist: s("artist").unwrap_or_default(),
            album: s("album"),
            duration_secs: duration,
            isrc,
            cover_url: cover,
            provider: ID.into(),
            provider_track_id: s("song_link"),
        },
        offset_secs: tc + clip_secs,
        alternatives: vec![],
        rate: 1.0,
    }))
}

fn parse_timecode(t: &str) -> Option<f64> {
    let mut total = 0.0;
    for p in t.split(':') {
        total = total * 60.0 + p.trim().parse::<f64>().ok()?;
    }
    Some(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_success_with_spotify_metadata() {
        let v = json!({"status":"success","result":{
            "artist":"A","title":"T","album":"L","timecode":"01:02","song_link":"https://lis.tn/x",
            "spotify":{"duration_ms":214000,"external_ids":{"isrc":"GB1"}}}});
        let r = parse_response(&v, 8.0).unwrap().unwrap();
        assert_eq!(r.track.duration_secs, Some(214.0));
        assert_eq!(r.track.isrc.as_deref(), Some("GB1"));
        assert!((r.offset_secs - 70.0).abs() < 1e-9);
    }

    #[test]
    fn null_result_is_no_match_and_errors_are_errors() {
        assert!(
            parse_response(&json!({"status":"success","result":null}), 8.0)
                .unwrap()
                .is_none()
        );
        let e = parse_response(
            &json!({"status":"error","error":{"error_code":901,"error_message":"no token"}}),
            8.0,
        );
        assert!(matches!(e, Err(ProviderError::NotConfigured(..))));
    }
}
