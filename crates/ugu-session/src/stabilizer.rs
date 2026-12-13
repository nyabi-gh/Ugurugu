// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Two cascaded low-pass stages. A time-based response keeps the same
//! strength across input devices, independently of stroke speed by default.

const DEFAULT_INTERVAL: f64 = 1.0 / 120.0;
const MIN_INTERVAL: f64 = 1.0 / 1000.0;
const MAX_INTERVAL: f64 = 0.1;
const MAX_STAGE_SECONDS: f64 = 0.030;
const SPEED_SECONDS: f64 = 0.050;
const SPEED_SCALE: f64 = 600.0;

#[derive(Clone, Debug)]
pub struct Stabilizer {
    stage_seconds: f64,
    adjust_by_speed: bool,
    lead: [f64; 2],
    raw: [f64; 2],
    filtered: [f64; 2],
    velocity: [f64; 2],
    /// Milliseconds.
    time: f64,
}

impl Stabilizer {
    /// Starts a stroke at `position`.
    pub fn new(strength: f32, position: [f64; 2], time: f64) -> Self {
        let strength = if strength.is_finite() {
            f64::from(strength).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let position = if position.iter().all(|v| v.is_finite()) {
            position
        } else {
            [0.0; 2]
        };
        Self {
            stage_seconds: MAX_STAGE_SECONDS * strength,
            adjust_by_speed: false,
            lead: position,
            raw: position,
            filtered: position,
            velocity: [0.0; 2],
            time: if time.is_finite() { time } else { 0.0 },
        }
    }

    pub fn adjust_by_speed(mut self, enabled: bool) -> Self {
        self.adjust_by_speed = enabled;
        self
    }

    /// The first stage lies on the incoming tangent of the second stage.
    pub(crate) fn lift_control(&self) -> Option<[f64; 2]> {
        (self.stage_seconds > 0.).then_some(self.lead)
    }

    /// The smoothed position for the next raw one, at `time` milliseconds.
    pub fn update(&mut self, position: [f64; 2], time: f64) -> [f64; 2] {
        if !position.iter().all(|v| v.is_finite()) {
            return self.filtered;
        }
        if self.stage_seconds == 0. {
            self.filtered = position;
            self.lead = position;
            self.raw = position;
            return position;
        }
        let interval = if time.is_finite() && time > self.time {
            ((time - self.time) / 1000.0).clamp(MIN_INTERVAL, MAX_INTERVAL)
        } else {
            DEFAULT_INTERVAL
        };
        if time.is_finite() {
            self.time = time;
        }
        let mut tau = self.stage_seconds;
        if self.adjust_by_speed {
            let weight = interval / (SPEED_SECONDS + interval);
            for (axis, value) in self.velocity.iter_mut().enumerate() {
                let velocity = (position[axis] - self.raw[axis]) / interval;
                if velocity.is_finite() {
                    *value += weight * (velocity - *value);
                }
            }
            self.raw = position;
            let speed = self.velocity[0].hypot(self.velocity[1]);
            if speed.is_finite() {
                tau *= 0.5 + 0.5 * SPEED_SCALE / (SPEED_SCALE + speed);
            }
        }
        // Match the variance of each continuous stage: (1-alpha)/alpha² = (tau/dt)².
        let ratio = tau / interval;
        let alpha = 2. / (1. + (1. + 4. * ratio * ratio).sqrt());
        for (axis, input) in position.into_iter().enumerate() {
            self.lead[axis] += alpha * (input - self.lead[axis]);
            self.filtered[axis] += alpha * (self.lead[axis] - self.filtered[axis]);
        }
        self.filtered
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strength_zero_passes_input_through() {
        let mut stabilizer = Stabilizer::new(0.0, [0.0, 0.0], 0.0);
        for step in 1..20 {
            let position = [f64::from(step) * 3.0, (f64::from(step) * 0.7).sin() * 10.0];
            assert_eq!(stabilizer.update(position, f64::from(step) * 8.0), position);
        }
    }

    #[test]
    fn stronger_smoothing_removes_more_jitter() {
        let jitter = |strength: f32| {
            let mut stabilizer = Stabilizer::new(strength, [0.0, 0.0], 0.0);
            let mut total = 0.0;
            for step in 1..200 {
                let wobble = if step % 2 == 0 { 2.0 } else { -2.0 };
                let out = stabilizer.update([f64::from(step), wobble], f64::from(step) * 8.0);
                total += out[1].abs();
            }
            total
        };
        assert!(jitter(1.0) < jitter(0.5));
        assert!(jitter(0.5) < jitter(0.0));
    }

    #[test]
    fn stabilization_reduces_tremor_across_speeds_and_sample_rates() {
        for hz in [60., 120., 240.] {
            for speed in [100., 500., 1500.] {
                let jitter = |strength| {
                    let mut filter = Stabilizer::new(strength, [0., 0.], 0.);
                    let mut energy = 0.;
                    for i in 1..=hz as usize * 2 {
                        let t = i as f64 / hz;
                        let y = 6. * (std::f64::consts::TAU * 10. * t).sin();
                        let out = filter.update([speed * t, y], t * 1000.);
                        if t > 1. {
                            energy += out[1] * out[1];
                        }
                    }
                    (energy / hz).sqrt()
                };
                let raw = jitter(0.);
                assert!(jitter(0.5) < raw * 0.65, "{hz} Hz, {speed} px/s");
                assert!(jitter(1.) < raw * 0.30, "{hz} Hz, {speed} px/s");
            }
        }
    }

    #[test]
    fn speed_adjustment_reduces_lag_more_on_fast_strokes() {
        let lag = |speed, enabled| {
            let mut filter = Stabilizer::new(1., [0., 0.], 0.).adjust_by_speed(enabled);
            let mut out = [0.; 2];
            for step in 1..=100 {
                let t = f64::from(step) / 100.;
                out = filter.update([speed * t, 0.], t * 1000.);
            }
            (speed - out[0]) / speed
        };
        assert!(lag(1500., true) < lag(100., true));
        assert!(lag(100., true) < lag(100., false));
        assert!((lag(100., false) - lag(1500., false)).abs() < 1e-9);
    }

    #[test]
    fn a_stalled_clock_uses_the_default_interval() {
        let mut stabilizer = Stabilizer::new(0.5, [0.0, 0.0], 100.0);
        let out = stabilizer.update([10.0, 0.0], 100.0);
        assert!(out[0] > 0.0 && out[0] < 10.0);
    }
}
