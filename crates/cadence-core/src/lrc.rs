//! Lyrics and the LRC format.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LyricLine {
    /// Seconds from the start of the song.
    pub time: f64,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Lyrics {
    /// Time-stamped lines, sorted. Empty when only plain lyrics exist.
    pub synced: Vec<LyricLine>,
    pub plain: Option<String>,
    pub instrumental: bool,
    /// Duration of the recording these lyrics were timed against.
    pub duration_secs: Option<f64>,
    /// Which provider supplied them, e.g. "lrclib".
    pub source: String,
}

impl Lyrics {
    pub fn is_synced(&self) -> bool {
        !self.synced.is_empty()
    }

    /// Show these lyrics untimed: keep (or build) the plain text, drop the timings.
    pub fn drop_timings(&mut self) {
        if self.plain.is_none() && self.is_synced() {
            self.plain = Some(
                self.synced
                    .iter()
                    .map(|x| x.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
        }
        self.synced.clear();
    }

    /// Index of the line being sung at `pos` seconds, if any has started.
    pub fn line_at(&self, pos: f64) -> Option<usize> {
        line_at(&self.synced, pos)
    }
}

pub fn line_at(lines: &[LyricLine], pos: f64) -> Option<usize> {
    let n = lines.partition_point(|l| l.time <= pos);
    n.checked_sub(1)
}

/// Parse LRC text. Handles `[mm:ss]`, `[mm:ss.xx]`, `[mm:ss.xxx]`,
/// `[mm:ss:xx]`, several timestamps on one line, `[offset:±ms]`, and ignores
/// ID tags like `[ar:...]`. Enhanced word timings (`<mm:ss.xx>`) are stripped.
pub fn parse_lrc(src: &str) -> Vec<LyricLine> {
    let mut offset = 0.0f64;
    let mut out = Vec::new();
    for raw in src.lines() {
        let mut rest = raw.trim_start_matches('\u{feff}').trim();
        let mut times = Vec::new();
        while let Some(stripped) = rest.strip_prefix('[') {
            let Some(end) = stripped.find(']') else { break };
            let tag = &stripped[..end];
            if let Some(t) = parse_timestamp(tag) {
                times.push(t);
            } else if let Some(v) = tag.strip_prefix("offset:") {
                // Positive offset shifts lyrics earlier (LRC convention).
                if let Ok(ms) = v.trim().parse::<f64>() {
                    offset = ms / 1000.0;
                }
            }
            rest = stripped[end + 1..].trim_start();
        }
        if times.is_empty() {
            continue;
        }
        let text = strip_word_tags(rest).trim().to_string();
        for t in times {
            out.push(LyricLine {
                time: t,
                text: text.clone(),
            });
        }
    }
    for l in &mut out {
        l.time = (l.time - offset).max(0.0);
    }
    out.sort_by(|a, b| a.time.total_cmp(&b.time));
    out
}

fn parse_timestamp(tag: &str) -> Option<f64> {
    let (m, rest) = tag.split_once(':')?;
    let minutes: u32 = m.trim().parse().ok()?;
    let (s, frac) = match rest.find(['.', ':']) {
        Some(i) => (&rest[..i], Some(&rest[i + 1..])),
        None => (rest, None),
    };
    if s.is_empty() || !s.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let secs: u32 = s.parse().ok()?;
    let frac = match frac {
        Some(f) if !f.is_empty() && f.chars().all(|c| c.is_ascii_digit()) => {
            f.parse::<f64>().ok()? / 10f64.powi(f.len() as i32)
        }
        Some(_) => return None,
        None => 0.0,
    };
    Some(minutes as f64 * 60.0 + secs as f64 + frac)
}

fn strip_word_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c == '<'
            && let Some(j) = s[i..].find('>')
            && parse_timestamp(&s[i + 1..i + j]).is_some()
        {
            while let Some((k, _)) = chars.peek() {
                if *k > i + j {
                    break;
                }
                chars.next();
            }
            continue;
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_forms() {
        let l = parse_lrc(
            "[ar:Someone]\n[ti:Song]\n[00:12.40] first line\n[00:16.05]second\n[01:02.123]third\n[1:05]fourth\n[00:20:50] colon frac",
        );
        let t: Vec<f64> = l
            .iter()
            .map(|x| (x.time * 1000.0).round() / 1000.0)
            .collect();
        assert_eq!(t, vec![12.4, 16.05, 20.5, 62.123, 65.0]);
        assert_eq!(l[0].text, "first line");
        assert_eq!(l[1].text, "second");
    }

    #[test]
    fn repeated_timestamps_expand_and_sort() {
        let l = parse_lrc("[00:30.00][00:10.00]chorus\n[00:20.00]verse");
        assert_eq!(
            l.iter().map(|x| x.text.as_str()).collect::<Vec<_>>(),
            ["chorus", "verse", "chorus"]
        );
    }

    #[test]
    fn offset_tag_shifts_earlier() {
        let l = parse_lrc("[offset:+500]\n[00:10.00]x");
        assert!((l[0].time - 9.5).abs() < 1e-9);
    }

    #[test]
    fn empty_lines_are_kept_as_gaps_and_word_tags_stripped() {
        let l = parse_lrc("[00:01.00]<00:01.00>hel<00:01.50>lo\n[00:05.00]");
        assert_eq!(l[0].text, "hello");
        assert_eq!(l[1].text, "");
    }

    #[test]
    fn line_lookup() {
        let l = parse_lrc("[00:10.00]a\n[00:20.00]b\n[00:30.00]c");
        assert_eq!(line_at(&l, 5.0), None);
        assert_eq!(line_at(&l, 10.0), Some(0));
        assert_eq!(line_at(&l, 25.0), Some(1));
        assert_eq!(line_at(&l, 99.0), Some(2));
    }
}
