//! Three colours from the cover art, for the window's background glow.

use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct Palette {
    pub colors: Vec<String>,
    /// True when the art is light enough that dark text would read better.
    /// The UI still uses light text over a darkened glow; kept for tuning.
    pub light: bool,
}

pub async fn from_url(http: &reqwest::Client, url: &str) -> Option<Palette> {
    let bytes = http.get(url).send().await.ok()?.bytes().await.ok()?;
    tokio::task::spawn_blocking(move || from_bytes(&bytes))
        .await
        .ok()?
}

pub fn from_bytes(bytes: &[u8]) -> Option<Palette> {
    let img = image::load_from_memory(bytes)
        .ok()?
        .thumbnail(32, 32)
        .to_rgb8();
    let px: Vec<[f32; 3]> = img
        .pixels()
        .map(|p| [p[0] as f32, p[1] as f32, p[2] as f32])
        .collect();
    if px.is_empty() {
        return None;
    }
    // k-means, k = 3, seeded from spread-out pixels.
    let mut c: Vec<[f32; 3]> = (0..3).map(|i| px[i * px.len() / 3]).collect();
    let mut assign = vec![0usize; px.len()];
    for _ in 0..10 {
        for (i, p) in px.iter().enumerate() {
            assign[i] = (0..3)
                .min_by(|&a, &b| dist(p, &c[a]).total_cmp(&dist(p, &c[b])))
                .unwrap();
        }
        for (k, ck) in c.iter_mut().enumerate() {
            let members: Vec<&[f32; 3]> = px
                .iter()
                .zip(&assign)
                .filter(|(_, a)| **a == k)
                .map(|(p, _)| p)
                .collect();
            if !members.is_empty() {
                for ch in 0..3 {
                    ck[ch] = members.iter().map(|m| m[ch]).sum::<f32>() / members.len() as f32;
                }
            }
        }
    }
    // Most colourful first, so the glow isn't dominated by a grey background.
    c.sort_by(|a, b| chroma(b).total_cmp(&chroma(a)));
    let lum = px
        .iter()
        .map(|p| 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2])
        .sum::<f32>()
        / px.len() as f32;
    Some(Palette {
        colors: c
            .iter()
            .map(|x| format!("#{:02x}{:02x}{:02x}", x[0] as u8, x[1] as u8, x[2] as u8))
            .collect(),
        light: lum > 170.0,
    })
}

fn dist(a: &[f32; 3], b: &[f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum()
}

fn chroma(c: &[f32; 3]) -> f32 {
    c.iter().cloned().fold(f32::MIN, f32::max) - c.iter().cloned().fold(f32::MAX, f32::min)
}
