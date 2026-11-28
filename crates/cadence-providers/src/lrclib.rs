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

    /// Every record LRCLIB has for this title (by `track_name`, then by a
    /// free-text query with the artist if that finds nothing).
    pub async fn search(&self, track: &Track) -> Result<Vec<Record>, ProviderError> {
        let title = clean_title(&track.title);
        // Title only first: uploads credit artists inconsistently ("Pritam" vs
        // "Pritam, Papon, …") and a narrow query can return only the outliers.
        let mut found = self.query(&[("track_name", title.as_str())]).await?;
        if best(track, &found).is_none() {
            let artist = track
                .artist
                .split([',', '&', '/', ';'])
                .next()
                .unwrap_or("")
                .trim();
            found.extend(
                self.query(&[("q", format!("{title} {artist}").as_str())])
                    .await?,
            );
        }
        Ok(found)
    }

    async fn query(&self, params: &[(&str, &str)]) -> Result<Vec<Record>, ProviderError> {
        let resp = self
            .http
            .get(format!("{}/api/search", self.base))
            .query(params)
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

/// Pick the best record. LRCLIB often holds several uploads of one song with
/// different timings (and sometimes a wrong duration), so:
/// 1. keep records for the same title and artist, synced ones if any exist;
/// 2. keep those within 3 s of the track's duration, or, when the recognizer
///    gave none, of the median duration across uploads (drops odd cuts);
/// 3. among several, take the one whose line timings agree most with the
///    others (the medoid), so one badly timed upload can't win.
pub fn best(track: &Track, records: &[Record]) -> Option<Record> {
    let title = normalize(&track.title);
    let cands: Vec<&Record> = records
        .iter()
        .filter(|r| {
            let rt = normalize(&r.track_name);
            let title_ok = rt == title || rt.starts_with(&title) || title.starts_with(&rt);
            // Same length as the recognised recording is strong evidence on
            // its own: uploads credit artists very differently.
            let same_cut = matches!((track.duration_secs, r.duration), (Some(a), Some(b)) if (a - b).abs() <= 2.0);
            title_ok && (artists_overlap(&track.artist, &r.artist_name) || same_cut)
        })
        .collect();
    let synced: Vec<&Record> = cands.iter().copied().filter(|r| is_synced(r)).collect();
    let mut pool = if synced.is_empty() { cands } else { synced };
    if pool.is_empty() {
        return None;
    }
    let reference = track
        .duration_secs
        .or_else(|| median(pool.iter().filter_map(|r| r.duration).collect()));
    if let Some(d) = reference {
        let near: Vec<&Record> = pool
            .iter()
            .copied()
            .filter(|r| r.duration.is_some_and(|x| (x - d).abs() <= 3.0))
            .collect();
        if !near.is_empty() {
            pool = near;
        }
    }
    let album_bonus = |r: &Record| match (&track.album, &r.album_name) {
        (Some(a), Some(b)) if normalize(a) == normalize(b) => 1.0,
        _ => 0.0,
    };
    let dur_err = |r: &Record| match (reference, r.duration) {
        (Some(a), Some(b)) => (a - b).abs(),
        _ => 0.0,
    };
    if pool.len() >= 3 && is_synced(pool[0]) {
        let times: Vec<Vec<f64>> = pool.iter().map(|r| first_times(r)).collect();
        let score = |i: usize| -> f64 {
            (0..pool.len())
                .filter(|&j| j != i)
                .map(|j| timing_distance(&times[i], &times[j]))
                .sum::<f64>()
                + dur_err(pool[i]) * 0.1
                - album_bonus(pool[i]) * 0.05
        };
        let i = (0..pool.len()).min_by(|&a, &b| score(a).total_cmp(&score(b)))?;
        return Some(pool[i].clone());
    }
    pool.into_iter()
        .min_by(|a, b| (dur_err(a) - album_bonus(a)).total_cmp(&(dur_err(b) - album_bonus(b))))
        .cloned()
}

/// "Hote Tak (From \"Metro... In Dino\")" → "Hote Tak": players and
/// recognizers decorate titles in ways uploads don't.
pub fn clean_title(t: &str) -> String {
    let mut out = String::new();
    let mut depth = 0i32;
    for c in t.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth - 1).max(0),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    let out = out.split(" - ").next().unwrap_or(&out).trim().to_string();
    if out.is_empty() {
        t.trim().to_string()
    } else {
        out
    }
}

const VERSION_WORDS: &[&str] = &[
    "unplugged",
    "acoustic",
    "live",
    "remix",
    "lofi",
    "lo fi",
    "slowed",
    "reverb",
    "sped up",
    "speed up",
    "reprise",
    "flip",
    "mashup",
    "cover",
    "instrumental",
    "version",
    "edit",
    "mix",
    "remaster",
];

/// Version words in a title ("Dooron Dooron - Unplugged" → {"unplugged"}).
fn version_tags(title: &str) -> Vec<&'static str> {
    // Not `normalize`: that drops bracketed text, where versions usually are.
    let words: String = title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect();
    let t = format!(
        " {} ",
        words.split_whitespace().collect::<Vec<_>>().join(" ")
    );
    VERSION_WORDS
        .iter()
        .copied()
        .filter(|w| t.contains(&format!(" {w} ")))
        .filter(|w| *w != "remaster")
        .collect()
}

/// Timings only carry over when the upload is for the same version: an
/// "Unplugged" or "Lofi Flip" plays differently from the album cut, even
/// though LRCLIB searches find the album cut's lyrics. Matching lengths are
/// proof enough on their own.
fn timed_for_this_version(track: &Track, r: &Record) -> bool {
    if let (Some(a), Some(b)) = (track.duration_secs, r.duration) {
        return (a - b).abs() <= 3.0;
    }
    let ours = version_tags(&track.title);
    let theirs = version_tags(&r.track_name);
    ours.iter().all(|w| theirs.contains(w))
}

/// Do two artist credits share a name? "Shafqat Amanat Ali & Clinton Cerejo"
/// and "Shafqat Amanat Ali Khan; Clinton Cerejo" do; "Papon" and "Pritam,
/// Papon, Ghalib" do.
fn artists_overlap(a: &str, b: &str) -> bool {
    let names = |s: &str| -> Vec<String> {
        s.split([',', '&', '/', ';', '+'])
            .flat_map(|p| {
                p.split(" feat. ")
                    .flat_map(|q| q.split(" ft. "))
                    .flat_map(|q| q.split(" x "))
            })
            .map(normalize)
            .filter(|n| !n.is_empty())
            .collect()
    };
    let (na, nb) = (names(a), names(b));
    na.iter().any(|x| {
        nb.iter()
            .any(|y| x == y || x.starts_with(&format!("{y} ")) || y.starts_with(&format!("{x} ")))
    })
}

fn is_synced(r: &Record) -> bool {
    r.synced_lyrics
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
}

/// Times of the first few sung (non-empty) lines.
fn first_times(r: &Record) -> Vec<f64> {
    r.synced_lyrics
        .as_deref()
        .map(parse_lrc)
        .unwrap_or_default()
        .into_iter()
        .filter(|l| {
            !l.text.trim().is_empty() && !(l.text.starts_with('(') && l.text.ends_with(')'))
        })
        .take(8)
        .map(|l| l.time)
        .collect()
}

/// Median gap between matching lines; large when the uploads disagree.
fn timing_distance(a: &[f64], b: &[f64]) -> f64 {
    let d: Vec<f64> = a.iter().zip(b).map(|(x, y)| (x - y).abs()).collect();
    median(d).unwrap_or(10.0)
}

fn median(mut v: Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    Some(v[v.len() / 2])
}

#[async_trait]
impl LyricsProvider for Lrclib {
    fn id(&self) -> &'static str {
        ID
    }

    async fn lyrics(&self, track: &Track) -> Result<Option<Lyrics>, ProviderError> {
        let records = self.search(track).await?;
        Ok(best(track, &records).map(|r| Lyrics {
            synced: if timed_for_this_version(track, &r) {
                r.synced_lyrics
                    .as_deref()
                    .map(parse_lrc)
                    .unwrap_or_default()
            } else {
                log::info!(
                    "lyrics found are timed for another version of {}; showing them untimed",
                    track.title
                );
                vec![]
            },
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
    fn titles_lose_decorations() {
        assert_eq!(
            clean_title("Hote Tak (From \"Metro... In Dino\")"),
            "Hote Tak"
        );
        assert_eq!(clean_title("Song - Remastered 2011"), "Song");
        assert_eq!(clean_title("(Intro)"), "(Intro)");
    }

    #[test]
    fn another_versions_timings_are_not_used() {
        let mut t = Track {
            title: "Dooron Dooron - Unplugged".into(),
            artist: "Paresh Pahuja".into(),
            album: None,
            duration_secs: None,
            isrc: None,
            cover_url: None,
            provider: "t".into(),
            provider_track_id: None,
        };
        let album_cut = rec("Dooron Dooron", "Paresh Pahuja", 216.0, true);
        assert!(!timed_for_this_version(&t, &album_cut));
        assert!(timed_for_this_version(
            &t,
            &rec("Dooron Dooron (Unplugged)", "Paresh Pahuja", 190.0, true)
        ));
        t.duration_secs = Some(216.5);
        assert!(
            timed_for_this_version(&t, &album_cut),
            "same length is the same recording"
        );
        t.title = "Hote Tak".into();
        t.duration_secs = None;
        assert!(timed_for_this_version(&t, &album_cut));
    }

    #[test]
    fn artist_credits_overlap() {
        assert!(artists_overlap(
            "Shafqat Amanat Ali & Clinton Cerejo",
            "Shafqat Amanat Ali Khan; Clinton Cerejo"
        ));
        assert!(artists_overlap("Papon", "Pritam, Papon, Ghalib"));
        assert!(!artists_overlap("Shreya Ghoshal", "Rekha Bhardwaj"));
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

    fn timed(dur: f64, first: f64) -> Record {
        let lrc = (0..6)
            .map(|i| format!("[00:{:05.2}]line {i}", first + i as f64 * 5.0))
            .collect::<Vec<_>>()
            .join("\n");
        Record {
            synced_lyrics: Some(lrc),
            ..rec("Hote Tak", "Papon", dur, true)
        }
    }

    #[test]
    fn odd_duration_and_outlier_timing_lose_without_a_track_duration() {
        // Mirrors LRCLIB's "Hote Tak": most uploads 233 s starting at 17.29,
        // one 1064 s upload and one 233 s upload starting ~1.2 s early.
        let t = Track {
            title: "Hote Tak".into(),
            artist: "Papon".into(),
            album: None,
            duration_secs: None,
            isrc: None,
            cover_url: None,
            provider: "t".into(),
            provider_track_id: None,
        };
        let rs = vec![
            timed(1064.0, 16.12),
            timed(233.0, 16.12),
            timed(233.0, 17.29),
            timed(232.0, 17.29),
            timed(233.0, 17.29),
        ];
        let b = best(&t, &rs).unwrap();
        assert!(b.duration.unwrap() < 240.0);
        assert!(b.synced_lyrics.unwrap().starts_with("[00:17.29]"));
    }
}
