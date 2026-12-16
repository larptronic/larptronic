//! Actuators driven by pulse trains: hobby servo (pulse width → angle), passive buzzer
//! (period → pitch), and the L298N dual H-bridge logic. DC motors are a solver element
//! (`circuit_solver::Element::Motor`).

use serde::{Deserialize, Serialize};
use sim_core::{PS_PER_S, SimTime};

/// What an actuator is doing at the end of the run, for the canvas.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Actuator {
    Servo {
        angle_deg: f64,
    },
    Motor {
        rpm: f64,
    },
    Tone {
        hz: f64,
    },
    /// Output shaft angle and half-steps taken since start (signed).
    Stepper {
        angle_deg: f64,
        steps: i64,
    },
}

/// Pulses seen on a firmware pin, from a PWM drive or measured between edges (picoseconds).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Edges {
    /// Last rising edge.
    pub rise: Option<SimTime>,
    /// Last complete high time.
    pub high: SimTime,
    /// Last rising-to-rising interval (0 until two rises).
    pub period: SimTime,
}

impl Edges {
    pub fn record(&mut self, now: SimTime, high: bool) {
        match (high, self.rise) {
            (true, Some(r)) => (self.period, self.rise) = (now - r, Some(now)),
            (true, None) => self.rise = Some(now),
            (false, Some(r)) => self.high = now - r,
            (false, None) => {}
        }
    }

    /// High time and period of a pulse train still running at `now`: the last rise is at most
    /// two periods old (or 50 ms while only one period is unknown).
    pub fn signal(&self, now: SimTime) -> Option<(SimTime, Option<SimTime>)> {
        let rise = self.rise?;
        let stale = if self.period > 0 {
            2 * self.period
        } else {
            PS_PER_S / 20
        };
        (self.high > 0 && now - rise <= stale)
            .then_some((self.high, (self.period > 0).then_some(self.period)))
    }
}

/// Servo parameters, from the part's model params.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ServoSpec {
    pub us_min: f64,
    pub us_max: f64,
    pub range_deg: f64,
    pub deg_per_s: f64,
}

impl ServoSpec {
    /// Commanded angle for a pulse of `high_us` repeating every `period_us`; `None` for a
    /// signal a servo ignores (pulses outside 0.3–3 ms, or repeating faster than every 3 ms).
    pub fn target(&self, high_us: f64, period_us: Option<f64>) -> Option<f64> {
        let ok = (300.0..=3000.0).contains(&high_us) && period_us.is_none_or(|p| p >= 3000.0);
        ok.then(|| {
            ((high_us - self.us_min) / (self.us_max - self.us_min) * self.range_deg)
                .clamp(0.0, self.range_deg)
        })
    }
}

/// A servo's motion: from `from` at time `t0` toward `target` at the spec's speed.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ServoMotion {
    pub from: f64,
    pub t0: SimTime,
    pub target: f64,
}

impl ServoMotion {
    pub fn angle(&self, now: SimTime, deg_per_s: f64) -> f64 {
        let max = (now.saturating_sub(self.t0)) as f64 / PS_PER_S as f64 * deg_per_s;
        self.from + (self.target - self.from).clamp(-max, max)
    }
}

/// L298N outputs for one channel from its logic inputs: `None` = output off (enable low).
/// IN1 high / IN2 low drives OUT1 to VS and OUT2 to GND; equal inputs brake.
pub(crate) fn l298n_channel(en: bool, in_a: bool, in_b: bool) -> [Option<bool>; 2] {
    if en {
        [Some(in_a), Some(in_b)]
    } else {
        [None, None]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim_core::PS_PER_MS;

    #[test]
    fn edges_measure_pulses_and_go_stale() {
        let mut e = Edges::default();
        let us = PS_PER_MS / 1000;
        e.record(0, true);
        e.record(1500 * us, false);
        assert_eq!(e.signal(1500 * us), Some((1500 * us, None)));
        e.record(20_000 * us, true);
        e.record(21_000 * us, false);
        assert_eq!(e.signal(21_000 * us), Some((1000 * us, Some(20_000 * us))));
        assert_eq!(e.signal(61_000 * us), None, "no rise for over two periods");
    }

    #[test]
    fn servo_maps_pulses_and_moves_at_its_speed() {
        let spec = ServoSpec {
            us_min: 544.0,
            us_max: 2400.0,
            range_deg: 180.0,
            deg_per_s: 600.0,
        };
        assert_eq!(spec.target(544.0, Some(20_000.0)), Some(0.0));
        assert!((spec.target(1472.0, Some(20_000.0)).unwrap() - 90.0).abs() < 1e-9);
        assert_eq!(spec.target(2600.0, None), Some(180.0), "clamped");
        assert_eq!(
            spec.target(1000.0, Some(2041.0)),
            None,
            "490 Hz PWM is not a servo signal"
        );
        let m = ServoMotion {
            from: 0.0,
            t0: 0,
            target: 90.0,
        };
        assert!((m.angle(PS_PER_MS * 100, 600.0) - 60.0).abs() < 1e-9);
        assert_eq!(m.angle(PS_PER_MS * 200, 600.0), 90.0);
    }
}
