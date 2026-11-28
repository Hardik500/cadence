//! The song-position clock. Pure arithmetic over a monotonic time in seconds,
//! so every rule is testable with simulated timelines.
//!
//! position(t) = anchor_pos + rate * (t - anchor_t), frozen while paused.

/// What `observe` did with a new measurement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Correction {
    /// Small error, folded into the fit. `error` = measured − predicted (s).
    Fold { error: f64 },
    /// Off by more than `jump_threshold`: moved straight to the measurement.
    Jump { error: f64 },
    /// Error beyond the seek threshold: the clock jumped.
    Seek { error: f64 },
}

#[derive(Debug, Clone)]
pub struct SyncClock {
    anchor_pos: f64,
    anchor_t: f64,
    rate: f64,
    paused_at: Option<f64>,
    /// (t, pos) measurements since the last anchor/seek, wall time with pauses removed.
    obs: Vec<(f64, f64)>,
    pub seek_threshold: f64,
    /// Errors above this are corrected in one step rather than smoothed;
    /// recognizer offsets are accurate to a few ms, so a big error means the
    /// clock is wrong, not the measurement.
    pub jump_threshold: f64,
    pub max_rate_error: f64,
    /// Expected speed relative to the catalogue recording: 1.0 normally,
    /// e.g. 0.95 for a slowed remix the recognizer still matched.
    base_rate: f64,
}

impl SyncClock {
    pub fn new(pos: f64, t: f64) -> Self {
        SyncClock {
            anchor_pos: pos,
            anchor_t: t,
            rate: 1.0,
            paused_at: None,
            obs: vec![(t, pos)],
            seek_threshold: 2.0,
            jump_threshold: 0.25,
            max_rate_error: 0.02,
            base_rate: 1.0,
        }
    }

    /// Set the playback speed relative to the recording the lyrics were timed
    /// against, re-anchoring so the position doesn't jump.
    pub fn set_base_rate(&mut self, rate: f64, t: f64) {
        let rate = rate.clamp(0.75, 1.25);
        self.anchor_pos = self.position(t);
        self.anchor_t = t;
        self.base_rate = rate;
        self.rate = rate;
        self.obs = vec![(t, self.anchor_pos)];
    }

    pub fn base_rate(&self) -> f64 {
        self.base_rate
    }

    pub fn position(&self, t: f64) -> f64 {
        let t = self.paused_at.map_or(t, |p| p.min(t));
        self.anchor_pos + self.rate * (t - self.anchor_t)
    }

    pub fn rate(&self) -> f64 {
        self.rate
    }

    pub fn is_paused(&self) -> bool {
        self.paused_at.is_some()
    }

    pub fn pause(&mut self, t: f64) {
        if self.paused_at.is_none() {
            self.paused_at = Some(t);
        }
    }

    pub fn resume(&mut self, t: f64) {
        if let Some(p) = self.paused_at.take() {
            // Re-anchor at the frozen position so time spent paused doesn't count.
            let frozen = self.anchor_pos + self.rate * (p - self.anchor_t);
            self.anchor_pos = frozen;
            self.anchor_t = t;
            // Shift earlier observations so the fit stays continuous.
            for o in &mut self.obs {
                o.0 += t - p;
            }
        }
    }

    /// Fold in a fresh measurement that the song was at `pos` at time `t`.
    pub fn observe(&mut self, pos: f64, t: f64) -> Correction {
        if self.paused_at.is_some() {
            self.resume(t);
        }
        let error = pos - self.position(t);
        if error.abs() > self.seek_threshold {
            *self = SyncClock {
                seek_threshold: self.seek_threshold,
                jump_threshold: self.jump_threshold,
                max_rate_error: self.max_rate_error,
                base_rate: self.base_rate,
                rate: self.base_rate,
                ..SyncClock::new(pos, t)
            };
            return Correction::Seek { error };
        }
        if error.abs() > self.jump_threshold {
            self.anchor_pos = pos;
            self.anchor_t = t;
            self.obs = vec![(t, pos)];
            return Correction::Jump { error };
        }
        self.obs.push((t, pos));
        if self.obs.len() > 8 {
            self.obs.remove(0);
        }
        let span = self.obs.last().unwrap().0 - self.obs[0].0;
        if self.obs.len() >= 3 && span >= 20.0 {
            let (a, b) = fit(&self.obs);
            self.rate = b.clamp(
                self.base_rate * (1.0 - self.max_rate_error),
                self.base_rate * (1.0 + self.max_rate_error),
            );
            // Re-anchor on the fitted line at the newest point.
            self.anchor_pos = a + b * t;
            self.anchor_t = t;
        } else {
            // Too little history to estimate rate: trust the measurement.
            self.anchor_pos = pos;
            self.anchor_t = t;
        }
        Correction::Fold { error }
    }
}

/// Least-squares line pos = a + b t.
fn fit(obs: &[(f64, f64)]) -> (f64, f64) {
    let n = obs.len() as f64;
    let mt = obs.iter().map(|o| o.0).sum::<f64>() / n;
    let mp = obs.iter().map(|o| o.1).sum::<f64>() / n;
    let mut num = 0.0;
    let mut den = 0.0;
    for (t, p) in obs {
        num += (t - mt) * (p - mp);
        den += (t - mt) * (t - mt);
    }
    let b = if den > 0.0 { num / den } else { 1.0 };
    (mp - b * mt, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_from_anchor() {
        let c = SyncClock::new(62.0, 100.0);
        assert!((c.position(105.5) - 67.5).abs() < 1e-9);
    }

    #[test]
    fn pause_freezes_and_resume_continues() {
        let mut c = SyncClock::new(10.0, 0.0);
        c.pause(5.0);
        assert!((c.position(50.0) - 15.0).abs() < 1e-9);
        c.resume(50.0);
        assert!((c.position(52.0) - 17.0).abs() < 1e-9);
    }

    #[test]
    fn big_error_is_a_seek() {
        let mut c = SyncClock::new(10.0, 0.0);
        assert!(matches!(c.observe(120.0, 10.0), Correction::Seek { .. }));
        assert!((c.position(11.0) - 121.0).abs() < 1e-9);
    }

    #[test]
    fn a_slowed_version_runs_at_its_own_speed_through_seeks() {
        let mut c = SyncClock::new(60.0, 0.0);
        c.set_base_rate(0.96, 0.0);
        assert!((c.position(10.0) - 69.6).abs() < 1e-9);
        c.observe(150.0, 20.0);
        assert!(
            (c.position(30.0) - 159.6).abs() < 1e-9,
            "seek keeps the speed"
        );
    }

    #[test]
    fn a_clearly_wrong_clock_is_fixed_in_one_step() {
        let mut c = SyncClock::new(10.0, 0.0);
        assert!(matches!(c.observe(30.8, 20.0), Correction::Jump { .. }));
        assert!((c.position(21.0) - 31.8).abs() < 1e-9);
    }

    #[test]
    fn noisy_rechecks_converge_on_true_drift() {
        // The player runs 0.2% fast (far beyond real clock drift) and each
        // measurement has up to ±100 ms of noise (recognizers measured ±10 ms).
        let truth = |t: f64| 30.0 + 1.002 * t;
        let noise = [
            0.08, -0.1, 0.05, -0.07, 0.09, -0.03, 0.02, -0.08, 0.06, -0.01,
        ];
        let mut c = SyncClock::new(truth(0.0) + 0.1, 0.0);
        for (i, n) in noise.iter().enumerate() {
            let t = 45.0 * (i + 1) as f64;
            c.observe(truth(t) + n, t);
        }
        let t = 470.0;
        let err = (c.position(t) - truth(t)).abs();
        assert!(err < 0.15, "error after convergence {err}");
        assert!((c.rate() - 1.002).abs() < 0.001, "rate {}", c.rate());
    }
}
