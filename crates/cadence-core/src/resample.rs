//! Streaming conversion of any input rate and channel count to 16 kHz mono.
//!
//! Windowed-sinc low-pass (cut at 7 kHz, under the 8 kHz Nyquist of the
//! output) followed by linear interpolation. Shazam only looks at 250 Hz to
//! 5.5 kHz, so this is plenty, and it needs no dependencies.

use crate::audio::SAMPLE_RATE;

pub struct Resampler {
    channels: usize,
    taps: Vec<f32>,
    /// Last `taps.len() - 1` mono input samples.
    raw: Vec<f32>,
    /// Filtered samples not yet fully consumed.
    filtered: Vec<f32>,
    /// Next output position, as an index into `filtered`.
    pos: f64,
    step: f64,
}

impl Resampler {
    pub fn new(in_rate: u32, channels: u16) -> Self {
        let r = in_rate as f64;
        let taps: Vec<f32> = if in_rate <= SAMPLE_RATE {
            vec![1.0]
        } else {
            let n = 63usize;
            let fc = 7000.0 / r;
            let mid = (n - 1) as f64 / 2.0;
            let pi = std::f64::consts::PI;
            let raw: Vec<f64> = (0..n)
                .map(|i| {
                    let x = i as f64 - mid;
                    let sinc = if x == 0.0 {
                        2.0 * fc
                    } else {
                        (2.0 * pi * fc * x).sin() / (pi * x)
                    };
                    sinc * (0.54 - 0.46 * (2.0 * pi * i as f64 / (n - 1) as f64).cos())
                })
                .collect();
            let sum: f64 = raw.iter().sum();
            raw.iter().map(|t| (t / sum) as f32).collect()
        };
        Resampler {
            channels: channels.max(1) as usize,
            raw: vec![0.0; taps.len() - 1],
            taps,
            filtered: Vec::new(),
            pos: 0.0,
            step: r / SAMPLE_RATE as f64,
        }
    }

    /// Feed interleaved frames; appends 16 kHz mono samples to `out`.
    pub fn process(&mut self, interleaved: &[f32], out: &mut Vec<f32>) {
        let ch = self.channels;
        let nt = self.taps.len();
        for frame in interleaved.chunks_exact(ch) {
            self.raw.push(frame.iter().sum::<f32>() / ch as f32);
            let w = &self.raw[self.raw.len() - nt..];
            self.filtered
                .push(w.iter().zip(&self.taps).map(|(a, b)| a * b).sum());
            if self.raw.len() > 4 * nt + 1024 {
                let drop = self.raw.len() - (nt - 1);
                self.raw.drain(..drop);
            }
        }
        while self.pos + 1.0 < self.filtered.len() as f64 {
            let i = self.pos as usize;
            let f = (self.pos - i as f64) as f32;
            out.push(self.filtered[i] * (1.0 - f) + self.filtered[i + 1] * f);
            self.pos += self.step;
        }
        let d = (self.pos as usize).min(self.filtered.len());
        self.filtered.drain(..d);
        self.pos -= d as f64;
    }
}

/// One-shot conversion of a whole buffer.
pub fn to_16k_mono(interleaved: &[f32], rate: u32, channels: u16) -> Vec<f32> {
    let mut r = Resampler::new(rate, channels);
    let mut out = Vec::with_capacity(
        interleaved.len() * 16 / (rate as usize / 1000).max(1) / channels.max(1) as usize + 16,
    );
    r.process(interleaved, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(freq: f64, rate: u32, secs: f64, ch: u16) -> Vec<f32> {
        let n = (rate as f64 * secs) as usize;
        (0..n)
            .flat_map(|i| {
                let s =
                    (2.0 * std::f64::consts::PI * freq * i as f64 / rate as f64).sin() as f32 * 0.5;
                std::iter::repeat_n(s, ch as usize)
            })
            .collect()
    }

    #[test]
    fn length_and_passband_are_right_streamed_or_not() {
        let input = tone(1000.0, 48_000, 2.0, 2);
        let whole = to_16k_mono(&input, 48_000, 2);
        assert!((whole.len() as i64 - 32_000).abs() <= 2, "{}", whole.len());
        let mut r = Resampler::new(48_000, 2);
        let mut streamed = Vec::new();
        for chunk in input.chunks(2 * 441) {
            r.process(chunk, &mut streamed);
        }
        assert_eq!(streamed.len(), whole.len());
        assert!(
            streamed
                .iter()
                .zip(&whole)
                .all(|(a, b)| (a - b).abs() < 1e-5)
        );
        let rms = crate::audio::rms(&whole[1000..]);
        assert!(
            (rms - 0.5 / 2f32.sqrt()).abs() < 0.02,
            "1 kHz passes: rms {rms}"
        );
    }

    #[test]
    fn aliasing_tone_is_suppressed() {
        // 12 kHz would alias to 4 kHz, right in Shazam's band.
        let out = to_16k_mono(&tone(12_000.0, 44_100, 1.0, 1), 44_100, 1);
        let rms = crate::audio::rms(&out[1000..]);
        assert!(rms < 0.02, "12 kHz leaks through: rms {rms}");
    }
}
