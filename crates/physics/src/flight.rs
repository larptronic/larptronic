//! Drone test flight (§6.5): the bench's rotors push, and a built-in reference pilot flies the
//! drone through [`Drone::flight`], timing how it answers each step.
//!
//! The pilot is a cascade: position error → speed → acceleration, which with the weight gives
//! the lean and the total thrust; lean error → angular acceleration (PD); then each rotor's
//! share, speed and duty. It knows the drone's mass and the battery's voltage and reads the true
//! position and attitude, so it needs no integral term.
//! shortcut: fixed gains for motors that answer in tens of ms; scale them with the rotors' lag
//! when a large, slow drone wobbles.

use crate::drone::{Rotor, airframe, spread, yaw};
use crate::{DT, Mech, Vector, inertia_about, rotation, v};
use rapier3d::math::Rotation;
use rapier3d::prelude::{PhysicsWorld, RigidBodyHandle};
use serde::{Deserialize, Serialize};

/// From `at_s` on, hold the point `to` (m, from the start position).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub at_s: f64,
    pub to: [f32; 3],
}

/// Position error to speed (1/s) and the highest speed asked for (m/s).
const KP: f32 = 2.0;
const V_MAX: f32 = 2.0;
/// Speed error to acceleration (1/s).
const KV: f32 = 5.0;
/// Highest sideways and upward acceleration asked for (m/s²): a lean of 27°.
const A_MAX: f32 = 5.0;
/// Lean error and turning speed to angular acceleration (1/s², 1/s).
const KA: f32 = 150.0;
const KW: f32 = 20.0;
/// Time constant (s) the reported current, throttle and voltage are smoothed with.
const SMOOTH: f64 = 0.2;

/// Where the flight is, and how it answered so far.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Report {
    /// Centre of mass from its start position (m).
    pub offset: [f32; 3],
    /// Of the hardest working rotor (0–1); with the current and voltage, over the last 0.2 s.
    pub throttle: f64,
    pub current_a: f64,
    pub battery_v: f64,
    pub used_mah: f64,
    pub steps: Vec<Answer>,
}

/// How the drone answered a step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub to: [f32; 3],
    /// Time to 90% of the way.
    pub rise_s: Option<f64>,
    /// Furthest past the point, as % of the way.
    pub overshoot_pct: f32,
    /// Time until it stayed within 5% of the way (at least 1 cm); absent while it has not.
    pub settled_s: Option<f64>,
    /// Distance to the point when last flown.
    pub error_m: f32,
}

#[derive(Clone)]
struct Motor {
    def: Rotor,
    body: usize,
    /// Propeller centre and thrust direction in the body's axes.
    at: Vector,
    up: Vector,
    /// Thrust per unit of total thrust and of torque about z, −x and y.
    mix: [f64; 4],
    /// rad/s.
    speed: f64,
}

#[derive(Clone)]
pub(crate) struct Flight {
    route: Vec<Step>,
    motors: Vec<Motor>,
    /// The drone's bodies with their masses; the heaviest one carries the attitude sensor.
    own: Vec<(usize, f32)>,
    mass: f32,
    hub: usize,
    level: Rotation,
    /// About the centre of mass, along the start axes.
    inertia: Vector,
    gravity: f32,
    load_w: f64,
    start: Vector,
    steps: u64,
    /// Battery: open-circuit volts and internal resistance, and its volts after the last step.
    supply: (f64, f64),
    volts: f64,
    report: Report,
}

impl Flight {
    pub(crate) fn new(m: &Mech) -> Result<Option<Self>, String> {
        let Some(d) = m.drone.as_ref().filter(|d| !d.flight.is_empty()) else {
            return Ok(None);
        };
        let rising = d.flight.windows(2).all(|w| w[0].at_s < w[1].at_s);
        let sound = |s: &Step| s.at_s >= 0.0 && s.at_s.is_finite() && v(s.to).is_finite();
        if !rising || !d.flight.iter().all(sound) {
            return Err("drone: flight steps need finite points at rising times from 0 s".into());
        }
        let frame = airframe(m, d)?;
        let about = |axis| {
            (frame.own.iter())
                .map(|&b| inertia_about(&m.bodies[b], frame.com, axis))
                .sum::<f32>()
        };
        let arms: Vec<Vector> = d.rotors.iter().map(|r| v(r.pos) - frame.com).collect();
        // Rows scaled to be alike in size, as the solver wants; the shares are scaled back.
        let most =
            |f: &dyn Fn(usize) -> f64| (0..arms.len()).map(|i| f(i).abs()).fold(1e-6, f64::max);
        let row = |f: &dyn Fn(usize) -> f64| -> (Vec<f64>, f64) {
            let size = most(f);
            ((0..arms.len()).map(|i| f(i) / size).collect(), size)
        };
        let (rows, sizes): (Vec<Vec<f64>>, Vec<f64>) = [
            row(&|_| 1.0),
            row(&|i| f64::from(arms[i].x)),
            row(&|i| f64::from(arms[i].z)),
            row(&|i| yaw(&d.rotors[i])),
        ]
        .into_iter()
        .unzip();
        let columns = (0..rows.len())
            .map(|k| {
                let mut unit = vec![0.0; rows.len()];
                unit[k] = 1.0;
                spread(&rows, &unit)
            })
            .collect::<Option<Vec<_>>>()
            .ok_or("drone: its rotors cannot hold it level and on its heading")?;
        let motors = (d.rotors.iter().enumerate())
            .map(|(i, r)| {
                let body = m
                    .bodies
                    .iter()
                    .position(|b| b.id == r.body)
                    .expect("checked");
                let back = rotation(&m.bodies[body]).inverse();
                let mut mix = [0.0; 4];
                for (k, c) in columns.iter().enumerate() {
                    mix[k] = c[i] / sizes[k];
                }
                Motor {
                    def: r.clone(),
                    body,
                    at: back * (v(r.pos) - v(m.bodies[body].pos)),
                    up: back * Vector::Y,
                    mix,
                    speed: 0.0,
                }
            })
            .collect();
        let mass_of = |b: usize| m.bodies[b].mass_kg;
        let hub = (frame.own.iter().copied())
            .max_by(|&a, &b| mass_of(a).total_cmp(&mass_of(b)))
            .expect("a body");
        Ok(Some(Self {
            route: d.flight.clone(),
            motors,
            own: frame.own.iter().map(|&b| (b, mass_of(b))).collect(),
            mass: frame.mass as f32,
            hub,
            level: rotation(&m.bodies[hub]).inverse(),
            inertia: Vector::new(about(Vector::X), about(Vector::Y), about(Vector::Z)),
            gravity: v(m.gravity).length(),
            load_w: d.load_w,
            start: frame.com,
            steps: 0,
            supply: (0.0, 0.0),
            volts: 0.0,
            report: Report::default(),
        }))
    }

    pub(crate) fn supply(&mut self, ocv: f64, r_ohm: f64) {
        if self.steps == 0 {
            self.volts = ocv;
        }
        self.supply = (ocv, r_ohm);
    }

    pub(crate) fn report(&self) -> Report {
        self.report.clone()
    }

    /// The pilot's thrust per rotor (N), and the current step's times and error for the report.
    fn pilot(&mut self, w: &PhysicsWorld, bodies: &[RigidBodyHandle], t: f64) -> Vec<f64> {
        let (mut com, mut vel) = (Vector::ZERO, Vector::ZERO);
        for &(b, mass) in &self.own {
            let rb = &w.bodies[bodies[b]];
            com += rb.center_of_mass() * (mass / self.mass);
            vel += rb.linvel() * (mass / self.mass);
        }
        let offset = com - self.start;
        self.report.offset = [offset.x, offset.y, offset.z];
        let n = self.route.iter().filter(|s| s.at_s <= t).count();
        if n == 0 {
            return vec![0.0; self.motors.len()];
        }
        let step = &self.route[n - 1];
        let error = v(step.to) - offset;
        let from = if n > 1 {
            v(self.route[n - 2].to)
        } else {
            Vector::ZERO
        };
        self.time(t - step.at_s, from, v(step.to), offset, n);

        let ask = (error * KP).clamp_length_max(V_MAX) - vel;
        let a = ask * KV;
        let side = Vector::new(a.x, 0.0, a.z).clamp_length_max(A_MAX);
        // Never asking for a fall keeps the thrust pointing up.
        let push = side + Vector::Y * (self.gravity + a.y.clamp(-self.gravity / 2.0, A_MAX));
        let hub = &w.bodies[bodies[self.hub]];
        let lean = *hub.rotation() * self.level;
        let thrust = self.mass * push.dot(lean * Vector::Y).max(0.0);
        let to = lean.inverse() * Rotation::from_rotation_arc(Vector::Y, push.normalize());
        let turn = Vector::new(to.x, to.y, to.z) * (2.0 * to.w.signum());
        let torque = (turn * KA - lean.inverse() * hub.angvel() * KW) * self.inertia;
        let wish = [thrust, torque.z, -torque.x, torque.y].map(f64::from);
        (self.motors.iter())
            .map(|m| (m.mix.iter().zip(&wish).map(|(x, w)| x * w).sum::<f64>()).max(0.0))
            .collect()
    }

    /// Times the answer to step `n` (from 1), `t` into it.
    fn time(&mut self, t: f64, from: Vector, to: Vector, at: Vector, n: usize) {
        if self.report.steps.len() < n {
            self.report.steps.push(Answer {
                to: [to.x, to.y, to.z],
                rise_s: None,
                overshoot_pct: 0.0,
                settled_s: None,
                error_m: 0.0,
            });
        }
        let a = &mut self.report.steps[n - 1];
        let way = (to - from).length();
        a.error_m = (to - at).length();
        if way > 1e-3 {
            let done = (at - from).dot(to - from) / (way * way);
            if done >= 0.9 && a.rise_s.is_none() {
                a.rise_s = Some(t);
            }
            a.overshoot_pct = a.overshoot_pct.max((done - 1.0) * 100.0);
        }
        a.settled_s = (a.error_m <= (0.05 * way).max(0.01)).then(|| a.settled_s.unwrap_or(t));
    }

    /// One bench step: pilot, motors on the sagging battery, then thrust and torque on the
    /// bodies. The forces last until the caller resets them.
    pub(crate) fn step(&mut self, w: &mut PhysicsWorld, bodies: &[RigidBodyHandle]) {
        let dt = f64::from(DT);
        let wish = self.pilot(w, bodies, self.steps as f64 * dt);
        self.steps += 1;
        let (ocv, r_batt) = self.supply;
        if ocv <= 0.0 {
            return;
        }
        // Duties from the last step's voltage; an ESC holds its motor within its current limit.
        let duty: Vec<f64> = (self.motors.iter().zip(&wish))
            .map(|(m, &t)| {
                if t <= 0.0 {
                    return 0.0;
                }
                let r = &m.def;
                let (back, room) = (r.ke() * m.speed, r.i_max_a.map_or(1e9, |i| i * r.r_ohm));
                let volts = r.volts((t / r.kt()).sqrt());
                (volts.min(back + room) / self.volts.max(0.1)).clamp(0.0, 1.0)
            })
            .collect();
        // Each motor draws (d·V − ke·ω)/R and its ESC takes d times that from the battery, whose
        // V falls with the sum: linear in V, so solved exactly.
        let (mut slope, mut back) = (0.0, 0.0);
        for (m, d) in self.motors.iter().zip(&duty) {
            slope += d * d / m.def.r_ohm;
            back += d * m.def.ke() * m.speed / m.def.r_ohm;
        }
        let load = self.load_w / ocv;
        self.volts = ((ocv + r_batt * (back - load)) / (1.0 + r_batt * slope)).max(0.0);
        let current = slope * self.volts - back + load;
        for (m, d) in self.motors.iter_mut().zip(&duty) {
            let r = &m.def;
            let (ke, kq, j, was) = (r.ke(), r.kq(), r.inertia(), m.speed);
            // Implicit in the speed, so stable for however light a rotor. A stopped ESC lets the
            // motor coast.
            let (drive, brake) = if *d > 0.0 {
                (ke * (d * self.volts / r.r_ohm - r.i0_a), ke * ke / r.r_ohm)
            } else {
                (-ke * r.i0_a, 0.0)
            };
            m.speed = ((j * was + dt * drive) / (j + dt * (brake + kq * was))).max(0.0);
            let torque = j * (m.speed - was) / dt + kq * m.speed * m.speed;
            let rb = &mut w.bodies[bodies[m.body]];
            let up = *rb.rotation() * m.up;
            let at = *rb.position() * m.at;
            rb.add_force_at_point(up * (r.kt() * m.speed * m.speed) as f32, at, true);
            let sign = if r.cw { 1.0 } else { -1.0 };
            rb.add_torque(up * (sign * torque) as f32, true);
        }
        let k = dt / SMOOTH;
        let r = &mut self.report;
        for (shown, now) in [
            (&mut r.throttle, duty.iter().copied().fold(0.0, f64::max)),
            (&mut r.current_a, current),
            (&mut r.battery_v, self.volts),
        ] {
            *shown += if self.steps == 1 {
                now
            } else {
                k * (now - *shown)
            };
        }
        r.used_mah += current * dt / 3.6;
    }
}

#[cfg(test)]
mod tests {
    use crate::World;
    use crate::drone::tests::quad;
    use serde_json::{Value, json};

    fn fly(edit: &dyn Fn(&mut Value), seconds: f64) -> Result<super::Report, String> {
        let mut m = quad();
        m["drone"]["flight"] =
            json!([{"at_s": 0, "to": [0, 1, 0]}, {"at_s": 4, "to": [0.5, 1, 0]}]);
        m["bodies"].as_array_mut().unwrap().push(
            json!({"id": "floor", "shape": {"box": [4, 0.02, 4]}, "pos": [0, -0.02, 0], "fixed": true}),
        );
        edit(&mut m);
        let mut w = World::new(&serde_json::from_value(m).unwrap())?;
        w.supply(12.0, 0.02);
        for _ in 0..(seconds * 1000.0) as usize {
            w.step();
        }
        Ok(w.flight().unwrap())
    }

    #[test]
    fn the_quad_hovers_as_the_check_says_and_answers_a_step() {
        let r = fly(&|_| {}, 4.0).unwrap();
        // The check's hover: 45.45% throttle and 7.96 A at 11.84 V.
        let near = |got: f64, want: f64| assert!((got / want - 1.0).abs() < 0.03, "{r:?}");
        near(r.throttle, 0.4545);
        near(r.current_a, 7.96);
        near(r.battery_v, 11.84);
        let r = fly(&|_| {}, 8.0).unwrap();
        for s in &r.steps {
            assert!(
                s.rise_s.unwrap() < 1.2 && s.settled_s.unwrap() < 1.5,
                "{r:?}"
            );
            assert!(s.overshoot_pct < 5.0 && s.error_m < 0.002, "{r:?}");
        }
        assert_eq!(r.steps.len(), 2);
    }

    #[test]
    fn an_uneven_drone_flies_and_a_weak_one_stays_down() {
        // A load 20 mm off centre: it still gets there.
        let r = fly(&|m| m["bodies"][0]["pos"] = json!([0.02, 0, 0]), 8.0).unwrap();
        assert!(r.steps[1].settled_s.is_some(), "{r:?}");
        let r = fly(&|m| m["bodies"][0]["mass_kg"] = json!(5), 4.0).unwrap();
        assert!(r.steps[0].rise_s.is_none() && r.offset[1] < 0.05, "{r:?}");
    }

    #[test]
    fn a_flight_that_cannot_be_flown_is_refused() {
        let refused = |edit: &dyn Fn(&mut Value), want: &str| {
            let e = fly(edit, 0.0).unwrap_err();
            assert!(e.contains(want), "{e}");
        };
        refused(
            &|m| m["drone"]["flight"][1]["at_s"] = json!(0),
            "rising times",
        );
        refused(&|m| m["bodies"][0]["fixed"] = json!(true), "cannot fly");
        let pair = |m: &mut Value| {
            m["drone"]["rotors"].as_array_mut().unwrap().truncate(2);
        };
        refused(&pair, "cannot hold it level");
        let spin = |m: &mut Value| {
            for k in 0..4 {
                m["drone"]["rotors"][k]["cw"] = json!(true);
            }
        };
        refused(&spin, "on its heading");
    }
}
