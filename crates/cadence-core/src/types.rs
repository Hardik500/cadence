use serde::{Deserialize, Serialize};

/// A recording as identified by a recognizer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration_secs: Option<f64>,
    pub isrc: Option<String>,
    pub cover_url: Option<String>,
    /// Which recognizer produced this, e.g. "shazam" or "audd".
    pub provider: String,
    /// The provider's own id for the track, when it has one.
    pub provider_track_id: Option<String>,
}

impl Track {
    /// A key that is stable across providers, used to tell whether two
    /// recognitions are the same song.
    pub fn identity(&self) -> String {
        format!("{}\n{}", normalize(&self.artist), normalize(&self.title))
    }

    pub fn same_song(&self, other: &Track) -> bool {
        if let (Some(a), Some(b)) = (&self.isrc, &other.isrc)
            && a.eq_ignore_ascii_case(b)
        {
            return true;
        }
        self.identity() == other.identity()
    }
}

/// Lowercase, drop bracketed qualifiers like "(Remastered 2011)" and
/// punctuation, collapse whitespace.
pub fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = 0i32;
    for c in s.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth - 1).max(0),
            _ if depth > 0 => {}
            c if c.is_alphanumeric() => out.extend(c.to_lowercase()),
            _ => out.push(' '),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Alternative {
    pub id: String,
    /// Position in that recording at the end of the clip.
    pub offset_secs: f64,
}

/// One successful recognition.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Recognition {
    pub track: Track,
    /// Position in the song, in seconds, at the moment the last sample of the
    /// submitted clip was captured. Every recognizer normalises to this.
    pub offset_secs: f64,
    /// Every recording the recognizer matched, with the position in *that*
    /// recording. The same audio often exists as an album cut, a single edit
    /// and a medley, each with its own timeline (an edit can be 65 s shorter);
    /// the engine stays on the recording it started with.
    #[serde(default)]
    pub alternatives: Vec<Alternative>,
    /// How fast the heard audio runs relative to the catalogue recording
    /// (1.0 = same speed; 0.96 = a 4% slowed version). Lyrics follow it.
    #[serde(default = "one")]
    pub rate: f64,
}

fn one() -> f64 {
    1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_drops_qualifiers_and_punctuation() {
        assert_eq!(normalize("Heat Waves (Remastered 2021)"), "heat waves");
        assert_eq!(normalize("  Don't  Stop—Me Now "), "don t stop me now");
    }
}
