//! Audio as the engine sees it: 16 kHz mono f32, timestamped.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Every clip handed to a recognizer is 16 kHz mono f32 in [-1, 1].
pub const SAMPLE_RATE: u32 = 16_000;

#[derive(Clone, Debug)]
pub struct AudioClip {
    pub samples: Vec<f32>,
    /// When the last sample was captured (monotonic clock).
    pub end: Instant,
}

impl AudioClip {
    pub fn duration_secs(&self) -> f64 {
        self.samples.len() as f64 / SAMPLE_RATE as f64
    }

    pub fn rms(&self) -> f32 {
        rms(&self.samples)
    }

    /// Scale quiet audio (a microphone across the room) up so its peak sits
    /// near 0.8. Fingerprints are built from 16-bit samples, and very quiet
    /// input loses most of its detail in that conversion.
    pub fn normalized(mut self) -> Self {
        let peak = self.samples.iter().fold(0f32, |m, s| m.max(s.abs()));
        if peak > 1e-4 && peak < 0.5 {
            let g = (0.8 / peak).min(64.0);
            self.samples.iter_mut().for_each(|s| *s *= g);
        }
        self
    }

    /// 16-bit PCM WAV, for HTTP recognizers that want a file.
    pub fn to_wav(&self) -> Vec<u8> {
        encode_wav(&self.samples, SAMPLE_RATE)
    }
}

pub fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
}

pub fn encode_wav(samples: &[f32], rate: u32) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&1u16.to_le_bytes()); // mono
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&((s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16).to_le_bytes());
    }
    b
}

/// Something that keeps the last few seconds of audio.
pub trait AudioSource: Send + Sync {
    /// The most recent `secs` seconds (or less, if not captured yet).
    fn latest(&self, secs: f64) -> Option<AudioClip>;
    /// Loudness of the last ~250 ms, used for silence and pause detection.
    fn level(&self) -> f32 {
        self.latest(0.25).map(|c| c.rms()).unwrap_or(0.0)
    }
    /// A capture error, if the stream died (device unplugged, permission revoked).
    fn error(&self) -> Option<String> {
        None
    }
    /// True when the captured output goes to Bluetooth, which adds ~200 ms
    /// between what loopback hears and what you hear.
    fn is_bluetooth(&self) -> bool {
        false
    }
    /// True for a microphone: room audio is quieter and noisier than
    /// loopback, so silence and gaps are judged differently.
    fn is_microphone(&self) -> bool {
        false
    }
}

/// The source used when Cadence doesn't listen (media-session mode): nothing
/// is captured, so there is never audio to hand to a recognizer.
pub struct NoAudio;

impl AudioSource for NoAudio {
    fn latest(&self, _secs: f64) -> Option<AudioClip> {
        None
    }
}

/// A thread-safe ring buffer of 16 kHz samples. Capture backends push into it
/// from their audio callback; the engine reads from it.
pub struct Ring {
    inner: Mutex<RingInner>,
    capacity: usize,
    bluetooth: std::sync::atomic::AtomicBool,
    microphone: std::sync::atomic::AtomicBool,
}

struct RingInner {
    samples: VecDeque<f32>,
    last_push: Option<Instant>,
    error: Option<String>,
}

impl Ring {
    pub fn new(seconds: f64) -> Self {
        let capacity = (seconds * SAMPLE_RATE as f64) as usize;
        Ring {
            inner: Mutex::new(RingInner {
                samples: VecDeque::with_capacity(capacity),
                last_push: None,
                error: None,
            }),
            capacity,
            bluetooth: std::sync::atomic::AtomicBool::new(false),
            microphone: std::sync::atomic::AtomicBool::new(false),
        }
    }

    pub fn set_microphone(&self, b: bool) {
        self.microphone
            .store(b, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn set_bluetooth(&self, b: bool) {
        self.bluetooth
            .store(b, std::sync::atomic::Ordering::Relaxed);
    }

    /// Append samples whose last one was captured at `at`.
    pub fn push(&self, samples: &[f32], at: Instant) {
        let mut g = self.inner.lock().unwrap();
        for &s in samples {
            if g.samples.len() == self.capacity {
                g.samples.pop_front();
            }
            g.samples.push_back(s);
        }
        g.last_push = Some(at);
        // Audio is flowing again, so any earlier capture problem is over.
        g.error = None;
    }

    pub fn set_error(&self, e: impl Into<String>) {
        self.inner.lock().unwrap().error = Some(e.into());
    }

    /// The capture recovered (a new stream is open), even if nothing plays yet.
    pub fn clear_error(&self) {
        self.inner.lock().unwrap().error = None;
    }

    pub fn clear(&self) {
        let mut g = self.inner.lock().unwrap();
        g.samples.clear();
        g.last_push = None;
    }
}

impl AudioSource for Ring {
    fn latest(&self, secs: f64) -> Option<AudioClip> {
        let g = self.inner.lock().unwrap();
        let end = g.last_push?;
        // A stream that stopped delivering is not "the last few seconds".
        if end.elapsed() > Duration::from_millis(750) {
            return None;
        }
        let n = ((secs * SAMPLE_RATE as f64) as usize).min(g.samples.len());
        let start = g.samples.len() - n;
        Some(AudioClip {
            samples: g.samples.range(start..).copied().collect(),
            end,
        })
    }

    fn error(&self) -> Option<String> {
        self.inner.lock().unwrap().error.clone()
    }

    fn is_bluetooth(&self) -> bool {
        self.bluetooth.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn is_microphone(&self) -> bool {
        self.microphone.load(std::sync::atomic::Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_keeps_only_the_newest_samples() {
        let r = Ring::new(1.0);
        let a = vec![0.1f32; 12_000];
        let b = vec![0.5f32; 8_000];
        r.push(&a, Instant::now());
        r.push(&b, Instant::now());
        let c = r.latest(10.0).unwrap();
        assert_eq!(c.samples.len(), 16_000);
        assert_eq!(c.samples[0], 0.1);
        assert_eq!(*c.samples.last().unwrap(), 0.5);
        assert_eq!(r.latest(0.5).unwrap().samples.len(), 8_000);
    }

    #[test]
    fn wav_header_is_well_formed() {
        let w = encode_wav(&[0.0, 1.0, -1.0], 16_000);
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(w.len(), 44 + 6);
        assert_eq!(i16::from_le_bytes([w[46], w[47]]), i16::MAX);
    }
}
