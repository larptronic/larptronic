//! Rigid-body mechanics for the 3D bench (§6.4–6.5): primitive bodies, revolute joints driven
//! by servos, fixed-step integration with Rapier in its cross-platform deterministic mode, so
//! native and wasm32 runs give identical poses. Units: m, kg, rad, N·m; y is up.

use rapier3d::prelude::*;
use serde::{Deserialize, Serialize};

/// Fixed integration step (s).
pub const DT: f32 = 0.001;

/// The mechanical part of a project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mech {
    #[serde(default = "default_gravity")]
    pub gravity: [f32; 3],
    pub bodies: Vec<BodyDef>,
    #[serde(default)]
    pub joints: Vec<JointDef>,
}

fn default_gravity() -> [f32; 3] {
    [0.0, -9.81, 0.0]
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    /// Full size along x, y, z.
    Box([f32; 3]),
    /// Radius and full height, along y.
    Cylinder {
        radius: f32,
        height: f32,
    },
    Ball {
        radius: f32,
    },
}

/// shortcut: bodies start unrotated (position only); add an initial rotation with the CAD bench.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BodyDef {
    pub id: String,
    pub shape: Shape,
    /// Centre position in the world.
    pub pos: [f32; 3],
    #[serde(default = "default_mass")]
    pub mass_kg: f32,
    /// Anchored to the world (the bench).
    #[serde(default)]
    pub fixed: bool,
}

fn default_mass() -> f32 {
    0.05
}

/// A revolute (hinge) joint between bodies `a` and `b`, at a world point about a world axis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JointDef {
    pub id: String,
    pub a: String,
    pub b: String,
    pub anchor: [f32; 3],
    pub axis: [f32; 3],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits_deg: Option<[f32; 2]>,
    /// Servo part (circuit id) driving the joint, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub servo: Option<String>,
    /// Servo angle at which the joint is at 0 (its start pose).
    #[serde(default = "default_zero")]
    pub zero_deg: f32,
}

fn default_zero() -> f32 {
    90.0
}

pub struct World {
    w: PhysicsWorld,
    bodies: Vec<RigidBodyHandle>,
    /// Handle, axis (world), bodies a and b, b's inertia about the axis.
    joints: Vec<(
        ImpulseJointHandle,
        Vector,
        RigidBodyHandle,
        RigidBodyHandle,
        f32,
    )>,
}

/// Copies the simulation state; Rapier's pipelines are workspaces, not state, and start fresh.
impl Clone for World {
    fn clone(&self) -> Self {
        let w = &self.w;
        Self {
            w: PhysicsWorld {
                gravity: w.gravity,
                integration_parameters: w.integration_parameters,
                islands: w.islands.clone(),
                broad_phase: w.broad_phase.clone(),
                narrow_phase: w.narrow_phase.clone(),
                bodies: w.bodies.clone(),
                colliders: w.colliders.clone(),
                impulse_joints: w.impulse_joints.clone(),
                multibody_joints: w.multibody_joints.clone(),
                soft_bodies: w.soft_bodies.clone(),
                ..PhysicsWorld::default()
            },
            bodies: self.bodies.clone(),
            joints: self.joints.clone(),
        }
    }
}

/// A body's pose: position and rotation quaternion (x, y, z, w).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub pos: [f32; 3],
    pub quat: [f32; 4],
}

const fn v(a: [f32; 3]) -> Vector {
    Vector::new(a[0], a[1], a[2])
}

/// Servo position loop: full rated torque at this error (rad, ~2°), critically damped for the
/// driven body's inertia.
const SERVO_BAND: f32 = 0.035;

/// Inertia of body `b` about the axis through `anchor` (parallel-axis theorem).
fn inertia_about(b: &BodyDef, anchor: Vector, axis: Vector) -> f32 {
    let m = b.mass_kg;
    let [ix, iy, iz] = match b.shape {
        Shape::Box([x, y, z]) => {
            [y * y + z * z, x * x + z * z, x * x + y * y].map(|s| m * s / 12.0)
        }
        Shape::Cylinder {
            radius: r,
            height: h,
        } => {
            let side = m * (3.0 * r * r + h * h) / 12.0;
            [side, m * r * r / 2.0, side]
        }
        Shape::Ball { radius: r } => [0.4 * m * r * r; 3],
    };
    let r = v(b.pos) - anchor;
    let perp = r - axis * r.dot(axis);
    axis.x * axis.x * ix + axis.y * axis.y * iy + axis.z * axis.z * iz + m * perp.length_squared()
}

impl World {
    pub fn new(m: &Mech) -> Result<Self, String> {
        let mut w = PhysicsWorld::new();
        w.gravity = v(m.gravity);
        w.integration_parameters.dt = DT;
        let mut bodies = vec![];
        for b in &m.bodies {
            let rb = if b.fixed {
                RigidBodyBuilder::fixed()
            } else {
                RigidBodyBuilder::dynamic()
            };
            let col = match b.shape {
                Shape::Box([x, y, z]) => ColliderBuilder::cuboid(x / 2.0, y / 2.0, z / 2.0),
                Shape::Cylinder { radius, height } => {
                    ColliderBuilder::cylinder(height / 2.0, radius)
                }
                Shape::Ball { radius } => ColliderBuilder::ball(radius),
            };
            let dims = match b.shape {
                Shape::Box(d) => d.to_vec(),
                Shape::Cylinder { radius, height } => vec![radius, height],
                Shape::Ball { radius } => vec![radius],
            };
            let positive = |x: f32| x.is_finite() && x > 0.0;
            if !positive(b.mass_kg) || !dims.into_iter().all(positive) {
                return Err(format!("body `{}`: mass and sizes must be > 0", b.id));
            }
            let (h, _) = w.insert(rb.translation(v(b.pos)), col.mass(b.mass_kg));
            bodies.push(h);
        }
        let find = |id: &str| {
            m.bodies
                .iter()
                .position(|b| b.id == id)
                .ok_or_else(|| format!("unknown body `{id}`"))
        };
        let mut joints = vec![];
        for j in &m.joints {
            let (a, b) = (find(&j.a)?, find(&j.b)?);
            let axis = v(j.axis);
            if axis.length() < 1e-6 {
                return Err(format!("joint `{}`: axis is zero", j.id));
            }
            let axis = axis.normalize();
            let anchor = v(j.anchor);
            // Everything the joint swings: b and the bodies joined to it beyond this joint.
            let mut chain = vec![b];
            let mut k = 0;
            while k < chain.len() {
                for o in &m.joints {
                    let ends = [find(&o.a)?, find(&o.b)?];
                    for (x, y) in [(ends[0], ends[1]), (ends[1], ends[0])] {
                        let back = std::ptr::eq(o, j) || y == a;
                        if x == chain[k] && !back && !chain.contains(&y) && !m.bodies[y].fixed {
                            chain.push(y);
                        }
                    }
                }
                k += 1;
            }
            let inertia: f32 = chain
                .iter()
                .map(|&c| inertia_about(&m.bodies[c], anchor, axis))
                .sum();
            let mut jb = RevoluteJointBuilder::new(axis)
                .motor_model(MotorModel::ForceBased)
                .local_anchor1(anchor - v(m.bodies[a].pos))
                .local_anchor2(anchor - v(m.bodies[b].pos))
                .contacts_enabled(false);
            if let Some([lo, hi]) = j.limits_deg {
                jb = jb.limits([lo.to_radians(), hi.to_radians()]);
            }
            let h = w.insert_impulse_joint(bodies[a], bodies[b], jb);
            joints.push((h, axis, bodies[a], bodies[b], inertia));
        }
        Ok(Self { w, bodies, joints })
    }

    /// Drives joint `j` to `target` rad with at most `max_torque` N·m (0 = limp). The loop is
    /// critically damped for the joint's whole chain held straight (its start pose).
    pub fn drive(&mut self, j: usize, target: f32, max_torque: f32) {
        let (h, .., inertia) = self.joints[j];
        let torque = max_torque.max(0.0);
        let k = torque / SERVO_BAND;
        let joint = self.w.impulse_joints.get_mut(h, true).expect("joint");
        joint
            .data
            .set_motor_position(JointAxis::AngX, target, k, 2.0 * libm::sqrtf(k * inertia))
            .set_motor_max_force(JointAxis::AngX, torque);
    }

    /// Magnitude of the torque (N·m) joint `j`'s motor applied in the last step. Rapier keeps
    /// the impulse of the last substep (`num_solver_iterations` substeps per step).
    pub fn torque(&self, j: usize) -> f32 {
        let joint = self.w.impulse_joints.get(self.joints[j].0).expect("joint");
        let substeps = self.w.integration_parameters.num_solver_iterations as f32;
        (joint.data.motors[JointAxis::AngX as usize].impulse * substeps / DT).abs()
    }

    /// Number of bodies.
    pub fn len(&self) -> usize {
        self.bodies.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bodies.is_empty()
    }

    pub fn step(&mut self) {
        self.w.step();
    }

    pub fn pose(&self, b: usize) -> Pose {
        let rb = &self.w.bodies[self.bodies[b]];
        let (t, r) = (rb.translation(), rb.rotation());
        Pose {
            pos: [t.x, t.y, t.z],
            quat: [r.x, r.y, r.z, r.w],
        }
    }

    /// Joint angle (rad): the rotation of `b` relative to `a` about the joint axis.
    pub fn angle(&self, j: usize) -> f32 {
        let (_, axis, a, b, _) = self.joints[j];
        let (r1, r2) = (self.w.bodies[a].rotation(), self.w.bodies[b].rotation());
        let q = r1.inverse() * *r2;
        let s = q.x * axis.x + q.y * axis.y + q.z * axis.z;
        2.0 * libm::atan2f(s, q.w)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 10 cm arm on a hinge about z at the origin, horizontal along +x.
    fn arm(mass: f32) -> World {
        World::new(&Mech {
            gravity: default_gravity(),
            bodies: vec![
                BodyDef {
                    id: "base".into(),
                    shape: Shape::Box([0.04, 0.04, 0.04]),
                    pos: [0.0, -0.03, 0.0],
                    mass_kg: 0.1,
                    fixed: true,
                },
                BodyDef {
                    id: "arm".into(),
                    shape: Shape::Box([0.1, 0.01, 0.01]),
                    pos: [0.05, 0.0, 0.0],
                    mass_kg: mass,
                    fixed: false,
                },
            ],
            joints: vec![JointDef {
                id: "j".into(),
                a: "base".into(),
                b: "arm".into(),
                anchor: [0.0, 0.0, 0.0],
                axis: [0.0, 0.0, 1.0],
                limits_deg: None,
                servo: None,
                zero_deg: 90.0,
            }],
        })
        .unwrap()
    }

    fn run(w: &mut World, target: f32, torque: f32, steps: usize) {
        for _ in 0..steps {
            w.drive(0, target, torque);
            w.step();
        }
    }

    #[test]
    fn a_servo_holds_and_turns_a_light_arm() {
        let mut w = arm(0.02);
        run(&mut w, 0.0, 0.176, 500);
        assert!(w.angle(0).abs() < 0.02, "holds level: {}", w.angle(0));
        // Holding 20 g level at 5 cm takes m·g·r ≈ 9.8 mN·m.
        let t = w.torque(0);
        assert!((t - 0.02 * 9.81 * 0.05).abs() < 5e-4, "torque: {t}");
        run(&mut w, 1.0, 0.176, 1000);
        assert!((w.angle(0) - 1.0).abs() < 0.02, "at 1 rad: {}", w.angle(0));
        // Tip of the arm follows: 10 cm at 1 rad.
        let p = w.pose(1).pos;
        assert!(
            (p[0] - 0.05 * 1f32.cos()).abs() < 2e-3 && (p[1] - 0.05 * 1f32.sin()).abs() < 2e-3,
            "{p:?}"
        );
    }

    #[test]
    fn too_much_load_droops_and_limp_falls() {
        // 1 kg at 5 cm needs ~0.49 N·m to hold level: an SG90 (0.176 N·m) cannot.
        let mut w = arm(1.0);
        run(&mut w, 0.0, 0.176, 1000);
        assert!(w.angle(0) < -0.5, "droops: {}", w.angle(0));
        assert!(
            (w.torque(0) - 0.176).abs() < 1e-3,
            "saturated: {}",
            w.torque(0)
        );
        let mut w = arm(0.02);
        run(&mut w, 0.0, 0.0, 1000);
        assert!(w.angle(0) < -1.4, "falls: {}", w.angle(0));
    }

    #[test]
    fn a_clone_continues_identically() {
        let mut w = arm(0.02);
        run(&mut w, 0.5, 0.176, 300);
        let mut c = w.clone();
        run(&mut w, -0.5, 0.176, 300);
        run(&mut c, -0.5, 0.176, 300);
        assert_eq!(w.pose(1), c.pose(1));
    }
}
