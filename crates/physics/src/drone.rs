//! Drone check (§6.5): what a multicopter's motors, propellers and battery can do with its
//! weight, worked out without flying it.
//!
//! A propeller of diameter D at n rev/s in still air of density ρ gives a thrust `ct·ρ·n²·D⁴`
//! and needs a torque `cp·ρ·n²·D⁵/2π`. A motor of constant `kv` turns that torque into a
//! current `Q·kv + i0` and needs `I·r + n/kv` volts, which its ESC chops from the battery's
//! (sagging) voltage: the throttle is the ratio of the two.
//! shortcut: static thrust at sea level, ideal ESCs; add their losses and air speed when a
//! build's measured current is well above the report's.

use crate::collide::gap;
use crate::{Mech, Vector, World, rotation, v};
use core::f64::consts::{PI, TAU};
use rapier3d::math::{Pose as Frame, Rotation};
use rapier3d::prelude::SharedShape;
use serde::{Deserialize, Serialize};

/// Air at sea level, 15 °C (kg/m³).
const RHO: f64 = 1.225;
/// Room (m) a propeller needs around it: blades flex and frames twist.
const ROOM: f32 = 0.005;
/// Thickness (m) of the disc a propeller sweeps.
const DISC: f32 = 0.002;

/// The bench's multicopter: its rotors and what feeds them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Drone {
    /// Battery part (circuit id).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery: Option<String>,
    /// What the electronics besides the motors draw (W).
    #[serde(default)]
    pub load_w: f64,
    pub rotors: Vec<Rotor>,
    /// Points the reference pilot flies to when the bench runs; none: it stays put.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flight: Vec<crate::flight::Step>,
}

/// A motor with its propeller, pushing up.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rotor {
    pub id: String,
    /// The body it is mounted on.
    pub body: String,
    /// Centre of the propeller in the world, in the start pose.
    pub pos: [f32; 3],
    /// Turns clockwise seen from above.
    #[serde(default)]
    pub cw: bool,
    /// Propeller diameter (m).
    pub prop_m: f64,
    /// Static thrust and power coefficients of the propeller.
    pub ct: f64,
    pub cp: f64,
    /// Motor constant (rpm/V), winding resistance and no-load current.
    pub kv: f64,
    pub r_ohm: f64,
    #[serde(default)]
    pub i0_a: f64,
    /// Highest current the motor (or its ESC) stands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub i_max_a: Option<f64>,
    /// Inertia of propeller and motor bell about the shaft (kg·m²).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub j_kg_m2: Option<f64>,
}

/// Torque about the vertical per thrust, counter-clockwise positive: the frame turns against
/// its propeller.
pub(crate) fn yaw(r: &Rotor) -> f64 {
    r.kq() / r.kt() * if r.cw { 1.0 } else { -1.0 }
}

impl Rotor {
    /// Given, or that of a usual build: a 5-inch propeller and its bell have 1e-5 kg·m².
    pub(crate) fn inertia(&self) -> f64 {
        (self.j_kg_m2).unwrap_or_else(|| 0.3 * libm::pow(self.prop_m, 5.0))
    }

    /// Thrust per (rad/s)², N.
    pub(crate) fn kt(&self) -> f64 {
        self.ct * RHO * libm::pow(self.prop_m, 4.0) / (TAU * TAU)
    }

    /// Torque per (rad/s)², N·m.
    pub(crate) fn kq(&self) -> f64 {
        self.cp * RHO * libm::pow(self.prop_m, 5.0) / (TAU * TAU * TAU)
    }

    /// The motor's volts per rad/s, which is also its N·m per A.
    pub(crate) fn ke(&self) -> f64 {
        60.0 / (TAU * self.kv)
    }

    fn current(&self, w: f64) -> f64 {
        self.kq() * w * w / self.ke() + self.i0_a
    }

    pub(crate) fn volts(&self, w: f64) -> f64 {
        self.current(w) * self.r_ohm + self.ke() * w
    }

    /// Speed (rad/s) at `volts` across the motor.
    fn speed(&self, volts: f64) -> f64 {
        let (a, b) = (self.r_ohm * self.kq() / self.ke(), self.ke());
        let c = (volts - self.i0_a * self.r_ohm).max(0.0);
        // The positive root of a·w² + b·w = c, in the form that also holds at a = 0.
        2.0 * c / (b + (b * b + 4.0 * a * c).sqrt())
    }
}

/// The battery as the check sees it.
pub struct Battery<'a> {
    /// Open-circuit volts at a state of charge (0–1).
    pub ocv: &'a dyn Fn(f64) -> f64,
    pub r_ohm: f64,
    pub soc: f64,
    /// Hours a full charge lasts at a current (A).
    pub life_h: &'a dyn Fn(f64) -> f64,
    pub i_max_a: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Report {
    pub mass_kg: f64,
    /// All rotors at full throttle, on the battery as charged now.
    pub thrust_n: f64,
    pub full_a: f64,
    /// Thrust over weight.
    pub tw: f64,
    /// Absent when it cannot hover.
    pub hover: Option<Hover>,
    /// Centre of mass off the rotors' centre, level.
    pub cg_offset_mm: f64,
    /// Least room between a propeller and another or a body of the drone; negative inside it.
    pub clearance_mm: Option<f64>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Hover {
    /// Of the hardest working rotor (0–1).
    pub throttle: f64,
    pub rpm: f64,
    /// Out of the battery.
    pub current_a: f64,
    pub power_w: f64,
    pub battery_v: f64,
    /// Until the battery is at its cutoff or too weak to hover.
    pub flight_min: f64,
}

/// Checks the numbers and names; the battery is the project's to check.
pub(crate) fn validate(m: &Mech, d: &Drone) -> Result<(), String> {
    if d.rotors.is_empty() || !(d.load_w >= 0.0 && d.load_w.is_finite()) {
        return Err("drone: needs rotors, and a load of 0 W or more".into());
    }
    for r in &d.rotors {
        let on = |e: &str| Err(format!("rotor `{}`: {e}", r.id));
        if !m.bodies.iter().any(|b| b.id == r.body) {
            return on(&format!("unknown body `{}`", r.body));
        }
        let positive = [
            r.prop_m,
            r.ct,
            r.cp,
            r.kv,
            r.r_ohm,
            r.i_max_a.unwrap_or(1.0),
            r.inertia(),
        ];
        if !positive.iter().all(|x| x.is_finite() && *x > 0.0)
            || !(r.i0_a.is_finite() && r.i0_a >= 0.0)
            || !r.pos.iter().all(|x| x.is_finite())
        {
            return on("prop_m, ct, cp, kv, r_ohm, i_max_a and j_kg_m2 must be > 0, i0_a ≥ 0");
        }
    }
    Ok(())
}

/// Least-squares-smallest thrusts that satisfy `rows · t = b`; `None` if none do.
pub(crate) fn spread(rows: &[Vec<f64>], b: &[f64]) -> Option<Vec<f64>> {
    let n = rows.len();
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
    // t = Aᵀ·λ with (A·Aᵀ)·λ = b, by elimination; a dependent row gets λ = 0.
    let mut m: Vec<Vec<f64>> = (0..n)
        .map(|i| {
            let mut r: Vec<f64> = rows.iter().map(|o| dot(&rows[i], o)).collect();
            r.push(b[i]);
            r
        })
        .collect();
    let mut dead = vec![false; n];
    for k in 0..n {
        dead[k] = m[k][k] < 1e-9;
        if dead[k] {
            continue;
        }
        let pivot = m[k].clone();
        for (i, row) in m.iter_mut().enumerate() {
            if i == k {
                continue;
            }
            let f = row[k] / pivot[k];
            row.iter_mut().zip(&pivot).for_each(|(x, p)| *x -= f * p);
        }
    }
    let l: Vec<f64> = (0..n)
        .map(|k| if dead[k] { 0.0 } else { m[k][n] / m[k][k] })
        .collect();
    let t: Vec<f64> = (0..rows[0].len())
        .map(|j| (0..n).map(|i| rows[i][j] * l[i]).sum())
        .collect();
    let scale = b.iter().fold(0.0, |s: f64, x| s.max(x.abs()));
    (rows.iter().zip(b))
        .all(|(r, b)| (dot(r, &t) - b).abs() < 1e-6 * scale)
        .then_some(t)
}

/// The drone among the bench's bodies: whatever is joined to its rotors.
pub(crate) struct Airframe {
    pub own: Vec<usize>,
    pub mass: f64,
    pub com: Vector,
}

pub(crate) fn airframe(m: &Mech, d: &Drone) -> Result<Airframe, String> {
    let index = |id: &str| m.bodies.iter().position(|b| b.id == id).expect("checked");
    let mut own = vec![index(&d.rotors[0].body)];
    let mut k = 0;
    while k < own.len() {
        for j in &m.joints {
            let (a, b) = (index(&j.a), index(&j.b));
            for (x, y) in [(a, b), (b, a)] {
                if x == own[k] && !own.contains(&y) {
                    own.push(y);
                }
            }
        }
        k += 1;
    }
    if let Some(r) = d.rotors.iter().find(|r| !own.contains(&index(&r.body))) {
        return Err(format!(
            "rotor `{}`: `{}` is not joined to the rest of the drone",
            r.id, r.body
        ));
    }
    if let Some(&b) = own.iter().find(|&&b| m.bodies[b].fixed) {
        return Err(format!(
            "`{}` is fixed: the drone cannot fly",
            m.bodies[b].id
        ));
    }

    let mass: f64 = own.iter().map(|&b| f64::from(m.bodies[b].mass_kg)).sum();
    let mut com = Vector::ZERO;
    for &b in &own {
        let b = &m.bodies[b];
        let off = b.inertia.map_or(Vector::ZERO, |i| v(i.com));
        com += (v(b.pos) + rotation(b) * off) * (b.mass_kg / mass as f32);
    }
    if v(m.gravity).length() <= 0.0 {
        return Err("without gravity there is nothing to hover against".into());
    }
    Ok(Airframe { own, mass, com })
}

/// Checks the bench's drone on `battery`.
pub fn check(m: &Mech, battery: &Battery) -> Result<Report, String> {
    let d = m.drone.as_ref().ok_or("the bench has no drone")?;
    let world = World::new(m)?;
    let Airframe { own, mass, com } = airframe(m, d)?;
    let weight = mass * f64::from(v(m.gravity).length());

    // Full throttle: the voltage where the battery's sag matches the motors' draw.
    let ocv = (battery.ocv)(battery.soc);
    let drawn = |volts: f64| -> f64 {
        let motors: f64 = (d.rotors.iter()).map(|r| r.current(r.speed(volts))).sum();
        motors + d.load_w / ocv
    };
    let (mut lo, mut hi) = (0.0, ocv);
    for _ in 0..60 {
        let mid = (lo + hi) / 2.0;
        if mid < ocv - battery.r_ohm * drawn(mid) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let full: Vec<f64> = d.rotors.iter().map(|r| r.speed(lo)).collect();
    let thrust: Vec<f64> = (d.rotors.iter().zip(&full))
        .map(|(r, w)| r.kt() * w * w)
        .collect();
    let thrust_n: f64 = thrust.iter().sum();
    let full_a = drawn(lo);
    let tw = thrust_n / weight;

    let mut warnings = vec![];
    if tw < 2.0 {
        warnings.push(format!(
            "thrust is {tw:.1} times the weight: below 2 it climbs and corrects poorly"
        ));
    }
    if let Some(max) = battery.i_max_a.filter(|&x| full_a > x) {
        warnings.push(format!(
            "full throttle draws {full_a:.0} A, the battery is rated {max:.0} A"
        ));
    }
    for (r, w) in d.rotors.iter().zip(&full) {
        if let Some(max) = r.i_max_a.filter(|&x| r.current(*w) > x) {
            warnings.push(format!(
                "rotor {} draws {:.0} A at full throttle, its limit is {max:.0} A",
                r.id,
                r.current(*w)
            ));
        }
    }

    // Balance, level: the thrusts carry the weight, with no moment about the centre of mass.
    let level = |p: Vector| [f64::from(p.x), f64::from(p.z)];
    let arms: Vec<[f64; 2]> = (d.rotors.iter()).map(|r| level(v(r.pos) - com)).collect();
    let n = arms.len() as f64;
    let mid = [0, 1].map(|k| arms.iter().map(|a| a[k]).sum::<f64>() / n);
    let cg = mid[0].hypot(mid[1]);
    let arm = (arms.iter())
        .map(|a| (a[0] - mid[0]).hypot(a[1] - mid[1]))
        .sum::<f64>()
        / n;
    if cg > 0.1 * arm && cg > 1e-3 {
        warnings.push(format!(
            "the centre of mass is {:.0} mm off the rotors' centre",
            cg * 1e3
        ));
    }
    // Moments per arm length and torques per propeller torque keep the rows alike in size.
    let size = arm.max(1e-3);
    let most = d.rotors.iter().map(|r| yaw(r).abs()).fold(0.0, f64::max);
    let mut rows = vec![
        vec![1.0; arms.len()],
        arms.iter().map(|a| a[0] / size).collect(),
        arms.iter().map(|a| a[1] / size).collect(),
        d.rotors.iter().map(|r| yaw(r) / most).collect(),
    ];
    let b = [weight, 0.0, 0.0, 0.0];
    let able = |t: &Vec<f64>| {
        t.iter()
            .zip(&thrust)
            .all(|(t, max)| (0.0..=*max).contains(t))
    };
    let mut share = spread(&rows, &b).filter(able);
    if share.is_none() {
        rows.pop();
        share = spread(&rows, &b[..3]).filter(able);
        if share.is_some() {
            warnings.push("the rotors' torques do not cancel: it turns as it hovers".into());
        }
    }
    let hover = share.as_ref().and_then(|t| {
        let w: Vec<f64> = (d.rotors.iter().zip(t))
            .map(|(r, t)| (t / r.kt()).sqrt())
            .collect();
        let each = |f: &dyn Fn(&Rotor, f64) -> f64| -> Vec<f64> {
            d.rotors.iter().zip(&w).map(|(r, &w)| f(r, w)).collect()
        };
        let volts = each(&|r, w| r.volts(w)).into_iter().fold(0.0, f64::max);
        let power = d.load_w + each(&|r, w| r.volts(w) * r.current(w)).iter().sum::<f64>();
        // The battery's voltage and current while it delivers that power.
        let on = |soc: f64| {
            let e = (battery.ocv)(soc);
            let d = e * e - 4.0 * battery.r_ohm * power;
            let v = (e + d.max(0.0).sqrt()) / 2.0;
            (d >= 0.0 && volts <= v).then_some((v, power / v))
        };
        let (battery_v, current_a) = on(battery.soc)?;
        // As the voltage falls the current grows: summed over slices of the charge.
        const SLICES: usize = 200;
        let step = battery.soc / SLICES as f64;
        let hours: f64 = (0..SLICES)
            .map_while(|i| on(battery.soc - (i as f64 + 0.5) * step))
            .map(|(_, a)| (battery.life_h)(a) * step)
            .sum();
        Some(Hover {
            throttle: volts / battery_v,
            rpm: w.iter().copied().fold(0.0, f64::max) * 30.0 / PI,
            current_a,
            power_w: power,
            battery_v,
            flight_min: hours * 60.0,
        })
    });
    match &hover {
        None => warnings.push("it cannot hover level".into()),
        Some(h) => {
            if let Some(max) = battery.i_max_a.filter(|&x| h.current_a > x) {
                warnings.push(format!(
                    "hovering draws {:.0} A, the battery is rated {max:.0} A",
                    h.current_a
                ));
            }
        }
    }

    // Room around each propeller; its own mount is meant to be this close.
    let disc = |r: &Rotor| SharedShape::cylinder(DISC / 2.0, r.prop_m as f32 / 2.0);
    let at = |r: &Rotor| Frame::from_parts(v(r.pos), Rotation::IDENTITY);
    let mut clearance: Option<f32> = None;
    let mut room = |a: &Rotor, b: String, gap: f32| {
        clearance = Some(clearance.map_or(gap, |c| c.min(gap)));
        if gap < 0.0 {
            warnings.push(format!("propeller {} hits {b}", a.id));
        } else if gap < ROOM {
            warnings.push(format!(
                "propeller {} passes {:.1} mm from {b}",
                a.id,
                gap * 1e3
            ));
        }
    };
    for (i, r) in d.rotors.iter().enumerate() {
        for o in &d.rotors[i + 1..] {
            let g = gap(&at(r), &*disc(r), &at(o), &*disc(o))?;
            room(r, format!("propeller {}", o.id), g);
        }
        for &b in own.iter().filter(|&&b| m.bodies[b].id != r.body) {
            let c = &world.w.colliders[world.w.bodies[world.bodies[b]].colliders()[0]];
            let g = gap(&at(r), &*disc(r), c.position(), c.shape())?;
            room(r, m.bodies[b].id.clone(), g);
        }
    }
    Ok(Report {
        mass_kg: mass,
        thrust_n,
        full_a,
        tw,
        hover,
        cg_offset_mm: cg * 1e3,
        clearance_mm: clearance.map(|c| f64::from(c) * 1e3),
        warnings,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::{Value, json};

    /// A 0.6 kg X quad, 5-inch propellers 110 mm from the middle.
    pub(crate) fn quad() -> Value {
        let a = 0.0778;
        let rotors: Vec<Value> = [(a, a, true), (-a, a, false), (-a, -a, true), (a, -a, false)]
            .iter()
            .enumerate()
            .map(|(i, (x, z, cw))| {
                json!({"id": format!("m{i}"), "body": "hub", "pos": [x, 0.03, z], "cw": cw,
                       "prop_m": 0.127, "ct": 0.12, "cp": 0.06,
                       "kv": 2300, "r_ohm": 0.06, "i0_a": 0.8})
            })
            .collect();
        json!({"bodies": [{"id": "hub", "shape": {"box": [0.05, 0.02, 0.05]}, "pos": [0, 0, 0], "mass_kg": 0.6}],
               "joints": [], "drone": {"rotors": rotors}})
    }

    fn fly(m: &Value) -> Result<Report, String> {
        // 1500 mAh at 12 V flat, 20 mΩ, 60 A.
        let battery = Battery {
            ocv: &|_| 12.0,
            r_ohm: 0.02,
            soc: 1.0,
            life_h: &|a| 1.5 / a,
            i_max_a: Some(60.0),
        };
        check(&serde_json::from_value(m.clone()).unwrap(), &battery)
    }

    #[test]
    fn a_quad_hovers_as_calculated_by_hand() {
        let r = fly(&quad()).unwrap();
        let h = r.hover.as_ref().unwrap();
        // Per rotor 1.4715 N: n² = 1.4715/(0.12·1.225·0.127⁴) = 38 480, n = 196.2 rev/s;
        // Q = 0.06·1.225·n²·0.127⁵/2π = 14.87 mN·m; I = Q·2300·2π/60 + 0.8 = 4.38 A;
        // V = 4.38·0.06 + 11 770/2300 = 5.38 V; 4·V·I = 94.3 W.
        let near = |got: f64, want: f64| assert!((got / want - 1.0).abs() < 0.01, "{got} {want}");
        near(h.rpm, 11_770.0);
        near(h.power_w, 94.3);
        near(h.battery_v, 11.84);
        near(h.current_a, 7.96);
        near(h.throttle, 0.4545);
        near(h.flight_min, 1.5 / 7.96 * 60.0);
        assert!(r.warnings.is_empty(), "{r:?}");
        assert!(r.cg_offset_mm < 1e-3);
        // Neighbours 155.6 mm apart, less a diameter.
        near(r.clearance_mm.unwrap(), 28.6);
        // Full throttle holds the battery's sag and each motor's volts at once.
        let v = 12.0 - 0.02 * r.full_a;
        let w = (r.thrust_n / 4.0 / 0.12 / 1.225 / 0.127f64.powi(4)).sqrt() * TAU;
        near((r.full_a / 4.0) * 0.06 + w * 60.0 / TAU / 2300.0, v);
        near(r.tw, r.thrust_n / (0.6 * 9.81));
    }

    #[test]
    fn faults_are_named() {
        let warned = |edit: &dyn Fn(&mut Value), want: &str| {
            let mut m = quad();
            edit(&mut m);
            let r = fly(&m).unwrap();
            assert!(r.warnings.iter().any(|w| w.contains(want)), "{want}: {r:?}");
            r
        };
        let heavy = |m: &mut Value| m["bodies"][0]["mass_kg"] = json!(1.2);
        assert!(warned(&heavy, "times the weight").hover.is_some());
        let lead = |m: &mut Value| m["bodies"][0]["mass_kg"] = json!(5);
        assert!(warned(&lead, "cannot hover").hover.is_none());
        // Off centre it still hovers, the rotors on that side harder.
        let r = warned(
            &|m| m["bodies"][0]["pos"] = json!([0.02, 0, 0]),
            "20 mm off",
        );
        assert!(r.hover.unwrap().throttle > 0.48);
        warned(
            &|m| m["bodies"][0]["pos"] = json!([0.2, 0, 0]),
            "cannot hover",
        );
        let spin = |m: &mut Value| {
            for k in 0..4 {
                m["drone"]["rotors"][k]["cw"] = json!(true);
            }
        };
        warned(&spin, "turns as it hovers");
        warned(
            &|m| m["drone"]["rotors"][0]["i_max_a"] = json!(5),
            "rotor m0 draws",
        );
        warned(
            &|m| m["drone"]["rotors"][0]["prop_m"] = json!(0.2),
            "hits propeller m1",
        );
        let mast = |m: &mut Value| {
            m["bodies"].as_array_mut().unwrap().push(
                json!({"id": "mast", "shape": {"box": [0.022, 0.1, 0.022]}, "pos": [0.02, 0.05, 0.02], "mass_kg": 0.01}),
            );
            m["joints"] =
                json!([{"id": "j", "kind": "fixed", "a": "hub", "b": "mast", "anchor": [0, 0, 0]}]);
        };
        warned(&mast, "mm from mast");
    }

    #[test]
    fn a_drone_that_cannot_be_one_is_refused() {
        let refused = |edit: &dyn Fn(&mut Value), want: &str| {
            let mut m = quad();
            edit(&mut m);
            let e = fly(&m).unwrap_err();
            assert!(e.contains(want), "{e}");
        };
        refused(&|m| m["bodies"][0]["fixed"] = json!(true), "cannot fly");
        refused(&|m| m["drone"]["rotors"] = json!([]), "needs rotors");
        refused(&|m| m["drone"]["rotors"][1]["kv"] = json!(0), "must be > 0");
        refused(
            &|m| m["drone"]["rotors"][1]["body"] = json!("x"),
            "unknown body `x`",
        );
    }
}
