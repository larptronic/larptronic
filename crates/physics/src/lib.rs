//! Rigid-body mechanics for the 3D bench (§6.4–6.5): primitive bodies, revolute joints driven
//! by servos, fixed-step integration with Rapier in its cross-platform deterministic mode, so
//! native and wasm32 runs give identical poses. Units: m, kg, rad, N·m; y is up.

pub mod collide;
pub mod drone;
pub mod flight;
pub mod urdf;
pub mod urdf_out;

use rapier3d::math::Pose as Frame;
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
    /// Circuit parts riding on the bench: sensors fed from a body's motion or a joint's angle.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mounts: Vec<MountDef>,
    /// Gear pairs between revolute joints.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gears: Vec<GearDef>,
    /// The multicopter on the bench, for [`drone::check`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drone: Option<drone::Drone>,
}

/// Rays in a sonar's cone ([`World::echo`]).
pub const ECHO_RAYS: usize = 17;
/// Steepest slant (deg from the surface normal) that still echoes back to a sonar.
pub const ECHO_MAX_DEG: f32 = 45.0;

/// Joint `b` turns `ratio` times as far as joint `a` (negative: the other way, as two spur
/// gears in mesh), from the start pose, with the torques this takes on both. `b` is driven
/// through the mesh, so it carries no servo or motor of its own.
/// shortcut: no backlash, tooth friction or efficiency; add them as a dead band and a loss
/// factor on the impulse if a gearbox's play or losses matter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GearDef {
    pub a: String,
    pub b: String,
    pub ratio: f32,
}

/// A circuit part (`part`, its id) on a body (an IMU) or on a joint (an encoder).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MountDef {
    pub part: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joint: Option<String>,
}

fn default_gravity() -> [f32; 3] {
    [0.0, -9.81, 0.0]
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    /// Full size along x, y, z.
    Box([f32; 3]),
    /// Radius and full height, along `axis` (a wheel: `x` or `z`).
    Cylinder {
        radius: f32,
        height: f32,
        #[serde(default)]
        axis: Axis,
    },
    Ball {
        radius: f32,
    },
    /// A triangle mesh (a CAD part), in m around the body's centre: shown as is, colliding
    /// as its convex hull.
    Mesh {
        positions: Vec<f32>,
        indices: Vec<u32>,
    },
}

impl Shape {
    /// Full size along the body's x, y, z (a mesh: its bounding box).
    fn extents(&self) -> [f32; 3] {
        match self {
            Shape::Box(d) => *d,
            Shape::Cylinder {
                radius,
                height,
                axis,
            } => match axis {
                Axis::X => [*height, 2.0 * radius, 2.0 * radius],
                Axis::Y => [2.0 * radius, *height, 2.0 * radius],
                Axis::Z => [2.0 * radius, 2.0 * radius, *height],
            },
            Shape::Ball { radius } => [2.0 * radius; 3],
            Shape::Mesh { positions, .. } => std::array::from_fn(|k| {
                let axis = positions.iter().skip(k).step_by(3);
                let (lo, hi) = axis.fold((f32::MAX, f32::MIN), |(a, b), &p| (a.min(p), b.max(p)));
                hi - lo
            }),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    X,
    #[default]
    Y,
    Z,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BodyDef {
    pub id: String,
    pub shape: Shape,
    /// Centre position in the world.
    pub pos: [f32; 3],
    /// Start rotation: Euler angles (°) about x, then y, then z of the turned body (intrinsic,
    /// three.js's default `XYZ` order).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rot_deg: [f32; 3],
    #[serde(default = "default_mass")]
    pub mass_kg: f32,
    /// Anchored to the world (the bench).
    #[serde(default)]
    pub fixed: bool,
    /// Coulomb friction coefficient of its surface (rubber tyre ~1, caster ball low).
    #[serde(default = "default_friction")]
    pub friction: f32,
    /// Share of infrared light its surface reflects (white paper ~0.9, black tape ~0.05), for
    /// reflective sensors.
    #[serde(
        default = "default_reflectance",
        skip_serializing_if = "is_default_reflectance"
    )]
    pub reflectance: f32,
    /// Measured mass distribution; without it, that of `shape` filled evenly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inertia: Option<Inertia>,
}

/// A body's centre of mass (m, from the body's centre) and inertia tensor about it (kg·m²: xx,
/// xy, xz, yy, yz, zz), both along the body's own axes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Inertia {
    pub com: [f32; 3],
    pub kg_m2: [f32; 6],
}

impl Inertia {
    fn matrix(&self) -> Matrix {
        let [xx, xy, xz, yy, yz, zz] = self.kg_m2;
        Matrix::from_cols_array(&[xx, xy, xz, xy, yy, yz, xz, yz, zz])
    }

    /// Finite, and with positive moments about every axis (Sylvester's criterion).
    fn is_physical(&self) -> bool {
        // Scaled to order 1: a gram-size part's determinant underflows an f32.
        let top = self.kg_m2.iter().fold(0.0f32, |a, x| a.max(x.abs()));
        let [xx, xy, _, yy, ..] = self.kg_m2.map(|x| x / top);
        self.com.iter().chain(&self.kg_m2).all(|x| x.is_finite())
            && xx > 0.0
            && xx * yy - xy * xy > 0.0
            && (self.matrix() * (1.0 / top)).determinant() > 0.0
    }
}

fn default_reflectance() -> f32 {
    0.5
}

fn is_default_reflectance(r: &f32) -> bool {
    *r == default_reflectance()
}

fn is_zero(r: &[f32; 3]) -> bool {
    *r == [0.0; 3]
}

fn default_mass() -> f32 {
    0.05
}

fn default_friction() -> f32 {
    0.5
}

/// A joint between bodies `a` and `b`, at a world point (`anchor`) and, for a hinge or a slide,
/// along a world axis, both taken in the start pose.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JointDef {
    pub id: String,
    #[serde(default, skip_serializing_if = "is_revolute")]
    pub kind: JointKind,
    pub a: String,
    pub b: String,
    pub anchor: [f32; 3],
    #[serde(default)]
    pub axis: [f32; 3],
    /// Hinge travel (revolute).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits_deg: Option<[f32; 2]>,
    /// Slide travel (prismatic), from the start pose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits_mm: Option<[f32; 2]>,
    /// Servo part (circuit id) driving the joint, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub servo: Option<String>,
    /// DC motor part (circuit id) turning the joint freely, if any: a wheel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motor: Option<String>,
    /// Servo angle at which the joint is at 0 (its start pose).
    #[serde(default = "default_zero")]
    pub zero_deg: f32,
    /// Viscous load on a hinge without a servo, N·m per rad/s: a brake or a dynamometer
    /// resisting with `damping`·speed. On a joint a gear mesh drives, the mesh carries it.
    #[serde(default, skip_serializing_if = "no_damping")]
    pub damping: f32,
}

fn no_damping(d: &f32) -> bool {
    *d == 0.0
}

fn default_zero() -> f32 {
    90.0
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JointKind {
    /// Hinge about `axis`: the only kind a servo, a motor or an encoder can sit on.
    #[default]
    Revolute,
    /// Slide along `axis`.
    Prismatic,
    /// Glued: no relative motion.
    Fixed,
    /// Ball and socket about `anchor`.
    Ball,
}

fn is_revolute(k: &JointKind) -> bool {
    *k == JointKind::Revolute
}

/// A joint in the world: its handle and the bodies it joins.
#[derive(Clone)]
struct Joint {
    h: ImpulseJointHandle,
    kind: JointKind,
    a: RigidBodyHandle,
    b: RigidBodyHandle,
    /// Inertia of what a hinge swings, about its axis (servo loop gain).
    inertia: f32,
    damping: f32,
}

pub struct World {
    w: PhysicsWorld,
    bodies: Vec<RigidBodyHandle>,
    /// Each body's linear velocity before the last step, for its acceleration.
    before: Vec<Vector>,
    joints: Vec<Joint>,
    gears: Vec<Gear>,
    /// Per joint a mesh drives: the torque the meshes it drives put back on it last step.
    pushed: Vec<f32>,
    /// The drone in test flight, if it flies.
    flight: Option<flight::Flight>,
}

/// A gear pair in the world: joints `a` and `b`, the ratio, each joint's angle unwrapped from
/// the start (rad) with the raw angle it was last unwrapped from, `b`'s speed before the last
/// step (rad/s) and the torque the mesh put on `b` in it (N·m).
#[derive(Clone)]
struct Gear {
    a: usize,
    b: usize,
    ratio: f32,
    turned: [f32; 2],
    last: [f32; 2],
    spun: f32,
    torque: f32,
}

/// Share of the gear pair's angle error corrected per step (Baumgarte).
const GEAR_BETA: f32 = 0.2;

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
            before: self.before.clone(),
            joints: self.joints.clone(),
            gears: self.gears.clone(),
            pushed: self.pushed.clone(),
            flight: self.flight.clone(),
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

/// Body `b`'s start rotation.
fn rotation(b: &BodyDef) -> Rotation {
    let [x, y, z] = b.rot_deg.map(f32::to_radians);
    Rotation::from_euler(glamx::EulerRot::XYZ, x, y, z)
}

/// Inertia of body `b` about the world axis through `anchor` (parallel-axis theorem).
fn inertia_about(b: &BodyDef, anchor: Vector, axis: Vector) -> f32 {
    let m = b.mass_kg;
    let com = b.inertia.map_or(Vector::ZERO, |i| v(i.com));
    let r = v(b.pos) + rotation(b) * com - anchor;
    let perp = r - axis * r.dot(axis);
    let axis = rotation(b).inverse() * axis;
    if let Some(i) = &b.inertia {
        return axis.dot(i.matrix() * axis) + m * perp.length_squared();
    }
    let [ix, iy, iz] = match &b.shape {
        Shape::Box([x, y, z]) => {
            [y * y + z * z, x * x + z * z, x * x + y * y].map(|s| m * s / 12.0)
        }
        Shape::Cylinder {
            radius: r,
            height: h,
            axis,
        } => {
            let (side, along) = (m * (3.0 * r * r + h * h) / 12.0, m * r * r / 2.0);
            match axis {
                Axis::X => [along, side, side],
                Axis::Y => [side, along, side],
                Axis::Z => [side, side, along],
            }
        }
        Shape::Ball { radius: r } => [0.4 * m * r * r; 3],
        // shortcut: a mesh counts as its bounding box; use its hull's inertia when gear trains
        // drive CAD parts whose shape is far from a box.
        Shape::Mesh { .. } => {
            let [x, y, z] = b.shape.extents();
            [y * y + z * z, x * x + z * z, x * x + y * y].map(|s| m * s / 12.0)
        }
    };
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
            let col = match &b.shape {
                Shape::Box([x, y, z]) => ColliderBuilder::cuboid(x / 2.0, y / 2.0, z / 2.0),
                Shape::Cylinder {
                    radius,
                    height,
                    axis,
                } => {
                    // Rapier's cylinder runs along y: turn the collider within the body.
                    let turn = match axis {
                        Axis::X => Vector::new(0.0, 0.0, core::f32::consts::FRAC_PI_2),
                        Axis::Y => Vector::ZERO,
                        Axis::Z => Vector::new(core::f32::consts::FRAC_PI_2, 0.0, 0.0),
                    };
                    ColliderBuilder::cylinder(height / 2.0, *radius).rotation(turn)
                }
                Shape::Ball { radius } => ColliderBuilder::ball(*radius),
                Shape::Mesh { positions, indices } => {
                    if positions.len() % 3 != 0 {
                        return Err(format!("body `{}`: mesh positions come in threes", b.id));
                    }
                    let points: Vec<Vector> = positions
                        .chunks(3)
                        .map(|p| Vector::new(p[0], p[1], p[2]))
                        .collect();
                    if indices.iter().any(|&i| i as usize >= points.len()) {
                        return Err(format!("body `{}`: mesh index out of range", b.id));
                    }
                    ColliderBuilder::convex_hull(&points)
                        .ok_or_else(|| format!("body `{}`: mesh has no volume", b.id))?
                }
            };
            let dims = b.shape.extents();
            let positive = |x: f32| x.is_finite() && x > 0.0;
            if !positive(b.mass_kg) || !dims.into_iter().all(positive) {
                return Err(format!("body `{}`: mass and sizes must be > 0", b.id));
            }
            if !(b.friction.is_finite() && b.friction >= 0.0) {
                return Err(format!("body `{}`: friction must be ≥ 0", b.id));
            }
            if !(0.0..=1.0).contains(&b.reflectance) {
                return Err(format!("body `{}`: reflectance must be 0–1", b.id));
            }
            let col = match &b.inertia {
                None => col.mass(b.mass_kg),
                Some(i) if !i.is_physical() => {
                    return Err(format!("body `{}`: not a physical inertia", b.id));
                }
                Some(i) => {
                    // Rapier wants it in the collider's axes (a lying cylinder is turned).
                    let turn = col.position.inverse();
                    let p = MassProperties::with_inertia_matrix(v(i.com), b.mass_kg, i.matrix());
                    col.mass_properties(p.transform_by(&turn))
                }
            };
            let col = col.friction(b.friction);
            if !b.rot_deg.iter().all(|x| x.is_finite()) {
                return Err(format!("body `{}`: rotation must be finite", b.id));
            }
            let rb = rb.pose(Frame::from_parts(v(b.pos), rotation(b)));
            let (h, _) = w.insert(rb, col);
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
            let hinge = j.kind == JointKind::Revolute;
            if !hinge && (j.servo.is_some() || j.motor.is_some()) {
                return Err(format!(
                    "joint `{}`: a servo or a motor turns a revolute joint",
                    j.id
                ));
            }
            if !(j.damping >= 0.0 && j.damping.is_finite())
                || (j.damping > 0.0 && (!hinge || j.servo.is_some()))
            {
                return Err(format!(
                    "joint `{}`: damping is a load of 0 or more on a revolute joint without a servo",
                    j.id
                ));
            }
            let axis = v(j.axis);
            let axis = match j.kind {
                JointKind::Revolute | JointKind::Prismatic if axis.length() < 1e-6 => {
                    return Err(format!("joint `{}`: axis is zero", j.id));
                }
                JointKind::Revolute | JointKind::Prismatic => axis.normalize(),
                JointKind::Fixed | JointKind::Ball => Vector::X,
            };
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
            let mut data: GenericJoint = match j.kind {
                JointKind::Revolute => RevoluteJointBuilder::new(Vector::X)
                    .motor_model(MotorModel::ForceBased)
                    .into(),
                JointKind::Prismatic => PrismaticJointBuilder::new(Vector::X).into(),
                JointKind::Fixed => FixedJointBuilder::new().into(),
                JointKind::Ball => SphericalJointBuilder::new().into(),
            };
            // One world frame at the anchor, its x along the axis, seen from each body.
            let frame = Frame::from_parts(anchor, Rotation::from_rotation_arc(Vector::X, axis));
            let pose = |i: usize| Frame::from_parts(v(m.bodies[i].pos), rotation(&m.bodies[i]));
            data.set_local_frame1(pose(a).inverse() * frame)
                .set_local_frame2(pose(b).inverse() * frame)
                .set_contacts_enabled(false);
            match (j.kind, j.limits_deg, j.limits_mm) {
                (JointKind::Revolute, Some([lo, hi]), _) => {
                    data.set_limits(JointAxis::AngX, [lo.to_radians(), hi.to_radians()]);
                }
                (JointKind::Prismatic, _, Some([lo, hi])) => {
                    data.set_limits(JointAxis::LinX, [lo / 1e3, hi / 1e3]);
                }
                _ => {}
            }
            let h = w.insert_impulse_joint(bodies[a], bodies[b], data);
            joints.push(Joint {
                h,
                kind: j.kind,
                a: bodies[a],
                b: bodies[b],
                inertia,
                damping: j.damping,
            });
        }
        if let Some(d) = &m.drone {
            drone::validate(m, d)?;
        }
        for mt in &m.mounts {
            let on = |id: &str| m.joints.iter().find(|j| j.id == id);
            if let Some(j) = mt.joint.as_deref().and_then(on)
                && j.kind != JointKind::Revolute
            {
                return Err(format!(
                    "mount `{}`: an encoder turns with a revolute joint",
                    mt.part
                ));
            }
        }
        let mut gears = vec![];
        let mut extras: Vec<(RigidBodyHandle, MassProperties)> = vec![];
        for g in &m.gears {
            let at = |id: &str| {
                let k = m.joints.iter().position(|j| j.id == id);
                k.filter(|&k| m.joints[k].kind == JointKind::Revolute)
                    .ok_or_else(|| {
                        format!("gear `{}`–`{}`: `{id}` is not a revolute joint", g.a, g.b)
                    })
            };
            let (a, b) = (at(&g.a)?, at(&g.b)?);
            if a == b || !(g.ratio.is_finite() && g.ratio != 0.0) {
                return Err(format!(
                    "gear `{}`–`{}`: two different joints and a nonzero ratio",
                    g.a, g.b
                ));
            }
            let jb = &m.joints[b];
            if jb.servo.is_some()
                || jb.motor.is_some()
                || m.gears.iter().filter(|o| o.b == g.b).count() > 1
            {
                return Err(format!(
                    "gear `{}`–`{}`: `{}` is driven through one mesh only",
                    g.a, g.b, g.b
                ));
            }
            // `a` swings `b`'s inertia seen through the ratio: Rapier carries it on `a`'s body,
            // about the axis, so the mesh's inertial coupling is implicit; a servo on `a` is tuned
            // for it too.
            let reflected = g.ratio * g.ratio * joints[b].inertia;
            joints[a].inertia += reflected;
            let data = &w.impulse_joints.get(joints[a].h).expect("joint").data;
            let axis = data.local_frame2.rotation * Vector::X;
            let extra = MassProperties::with_principal_inertia_frame(
                Vector::ZERO,
                0.0,
                Vector::new(reflected, 0.0, 0.0),
                Rotation::from_rotation_arc(Vector::X, axis),
            );
            match extras.iter_mut().find(|(h, _)| *h == joints[a].b) {
                Some((_, sum)) => *sum += extra,
                None => extras.push((joints[a].b, extra)),
            }
            gears.push(Gear {
                a,
                b,
                ratio: g.ratio,
                turned: [0.0; 2],
                last: [0.0; 2],
                spun: 0.0,
                torque: 0.0,
            });
        }
        for (h, extra) in extras {
            w.bodies[h].set_additional_mass_properties(extra, false);
        }
        // A brake in Rapier's solver: implicit, so stable on however light a body. On a joint a
        // mesh drives, the gear's motor holds the speed and the mesh takes the load instead.
        for (j, joint) in joints.iter().enumerate() {
            if joint.damping > 0.0 && !gears.iter().any(|g: &Gear| g.b == j) {
                (w.impulse_joints
                    .get_mut(joint.h, false)
                    .expect("joint")
                    .data)
                    .set_motor_velocity(JointAxis::AngX, 0.0, joint.damping)
                    .set_motor_max_force(JointAxis::AngX, f32::MAX);
            }
        }
        Ok(Self {
            w,
            before: vec![Vector::ZERO; bodies.len()],
            bodies,
            pushed: vec![0.0; joints.len()],
            joints,
            gears,
            flight: flight::Flight::new(m)?,
        })
    }

    /// Drives joint `j` to `target` rad with at most `max_torque` N·m (0 = limp). The loop is
    /// critically damped for the joint's whole chain held straight (its start pose).
    pub fn drive(&mut self, j: usize, target: f32, max_torque: f32) {
        let Joint { h, inertia, .. } = self.joints[j];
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
        let joint = self.w.impulse_joints.get(self.joints[j].h).expect("joint");
        let substeps = self.w.integration_parameters.num_solver_iterations as f32;
        (joint.data.motors[JointAxis::AngX as usize].impulse * substeps / DT).abs()
    }

    /// Joint `j`'s frames in the world, as seen from `a` and from `b` (they coincide at the start).
    fn frames(&self, j: usize) -> (Frame, Frame) {
        let Joint { h, a, b, .. } = self.joints[j];
        let data = &self.w.impulse_joints.get(h).expect("joint").data;
        let (pa, pb) = (self.w.bodies[a].position(), self.w.bodies[b].position());
        (*pa * data.local_frame1, *pb * data.local_frame2)
    }

    /// Adds a torque `tau` (N·m) about joint `j`'s axis for the next step: on `b`, and its
    /// reaction on `a`. Torques from several joints on one body add up.
    pub fn drive_torque(&mut self, j: usize, tau: f32) {
        let Joint { a, b, .. } = self.joints[j];
        let t = self.frames(j).0.rotation * Vector::X * tau;
        self.w.bodies[b].add_torque(t, true);
        self.w.bodies[a].add_torque(-t, true);
    }

    /// Torque (N·m) the gear mesh driving joint `j` put on it in the last step, about the
    /// joint's axis; `None` if no mesh drives the joint.
    pub fn mesh_torque(&self, j: usize) -> Option<f32> {
        self.gears.iter().find(|g| g.b == j).map(|g| g.torque)
    }

    /// Angular speed (rad/s) of `b` relative to `a` about joint `j`'s axis.
    pub fn speed(&self, j: usize) -> f32 {
        let Joint { a, b, .. } = self.joints[j];
        let (ra, rb) = (&self.w.bodies[a], &self.w.bodies[b]);
        (rb.angvel() - ra.angvel()).dot(self.frames(j).0.rotation * Vector::X)
    }

    /// What an IMU fixed to body `b` senses, in the body's axes (its start axes are the world's):
    /// specific force (m/s², acceleration minus gravity: +9.81 up at rest) over the last step,
    /// and angular velocity (rad/s).
    pub fn imu(&self, b: usize) -> ([f32; 3], [f32; 3]) {
        let rb = &self.w.bodies[self.bodies[b]];
        let to_body = rb.rotation().inverse();
        let f = to_body * ((rb.linvel() - self.before[b]) / DT - self.w.gravity);
        let w = to_body * rb.angvel();
        ([f.x, f.y, f.z], [w.x, w.y, w.z])
    }

    /// The battery a flying drone has for the next steps: open-circuit volts and internal
    /// resistance. Without one its rotors stand still.
    pub fn supply(&mut self, ocv: f64, r_ohm: f64) {
        if let Some(f) = &mut self.flight {
            f.supply(ocv, r_ohm);
        }
    }

    /// How the drone's test flight goes; `None` if it does not fly.
    pub fn flight(&self) -> Option<flight::Report> {
        self.flight.as_ref().map(flight::Flight::report)
    }

    /// Number of bodies.
    pub fn len(&self) -> usize {
        self.bodies.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bodies.is_empty()
    }

    /// Advances one `DT`; torques added with `drive_torque` last for this step only.
    pub fn step(&mut self) {
        for (v, &h) in self.before.iter_mut().zip(&self.bodies) {
            *v = self.w.bodies[h].linvel();
        }
        // Gears: `b`'s motor (in Rapier's solver, so stiff and stable) holds its speed at the
        // ratio of `a`'s and pulls back a fifth of any angle drift. The load it carried last
        // step, less what went into `b`'s own inertia (already on `a`'s body), goes back to `a`
        // through the mesh: τ_a = −ratio·(τ_b − I_b·α_b). A brake on `b`, and the meshes `b`
        // drives in turn, add their load to what the mesh delivers.
        let substeps = self.w.integration_parameters.num_solver_iterations as f32;
        let mut pushed = vec![0.0; self.joints.len()];
        for k in 0..self.gears.len() {
            let Gear { a, b, ratio, .. } = self.gears[k];
            for (i, j) in [a, b].into_iter().enumerate() {
                let raw = self.angle(j);
                let g = &mut self.gears[k];
                let d = raw - g.last[i];
                g.turned[i] +=
                    d - core::f32::consts::TAU * libm::roundf(d / core::f32::consts::TAU);
                g.last[i] = raw;
            }
            let [ta, tb] = self.gears[k].turned;
            let target = ratio * self.speed(a) + GEAR_BETA * (ratio * ta - tb) / DT;
            let alpha = (self.speed(b) - self.gears[k].spun) / DT;
            self.gears[k].spun = self.speed(b);
            let Joint {
                h,
                inertia,
                damping,
                ..
            } = self.joints[b];
            let brake = damping * self.speed(b) - self.pushed[b];
            let joint = self.w.impulse_joints.get_mut(h, true).expect("joint");
            // Rapier's motor impulse counts the other way round from `speed`'s axis.
            let tau_b =
                -joint.data.motors[JointAxis::AngX as usize].impulse * substeps / DT + brake;
            self.gears[k].torque = tau_b;
            joint
                .data
                .set_motor_velocity(JointAxis::AngX, target, inertia / DT)
                .set_motor_max_force(JointAxis::AngX, f32::MAX);
            // A joint another mesh drives passes the load on up the train, as a brake, rather
            // than taking it on its light body outside the solver.
            let tau_a = -ratio * (tau_b - inertia * alpha);
            if self.gears.iter().any(|g| g.b == a) {
                pushed[a] += tau_a;
            } else {
                self.drive_torque(a, tau_a);
            }
        }
        self.pushed = pushed;
        if let Some(f) = &mut self.flight {
            f.step(&mut self.w, &self.bodies);
        }
        self.w.step();
        for &h in &self.bodies {
            self.w.bodies[h].reset_torques(false);
            self.w.bodies[h].reset_forces(false);
        }
    }

    pub fn pose(&self, b: usize) -> Pose {
        let rb = &self.w.bodies[self.bodies[b]];
        let (t, r) = (rb.translation(), rb.rotation());
        Pose {
            pos: [t.x, t.y, t.z],
            quat: [r.x, r.y, r.z, r.w],
        }
    }

    /// Joint position from the start pose: a hinge's angle (rad) of `b` relative to `a` about
    /// the axis, a slide's travel (m) along it; 0 for a fixed or a ball joint.
    pub fn angle(&self, j: usize) -> f32 {
        let (f1, f2) = self.frames(j);
        match self.joints[j].kind {
            JointKind::Revolute => {
                let q = f1.rotation.inverse() * f2.rotation;
                2.0 * libm::atan2f(q.x, q.w)
            }
            JointKind::Prismatic => (f2.translation - f1.translation).dot(f1.rotation * Vector::X),
            JointKind::Fixed | JointKind::Ball => 0.0,
        }
    }

    /// The first other body along body `b`'s own x axis from its centre, if one is within
    /// `max`, and its distance (m): what a sensor on `b` sees, after the last step.
    /// shortcut: one thin ray, no surface angle; `echo` is the beam for a sonar.
    /// `from` shifts the ray's start off the centre, in the body's own frame (m).
    pub fn range(&self, b: usize, from: [f32; 3], max: f32) -> Option<(usize, f32)> {
        let (c, hit) = self.cast(b, from, Vector::X, max)?;
        Some((c, hit.time_of_impact))
    }

    /// What a sonar on body `b` hears: the nearest other body within `max` along any of
    /// `ECHO_RAYS` rays in a cone of half-angle `half` (rad) about the body's x, counting a
    /// hit only where the surface faces back within `ECHO_MAX_DEG` of the ray (a smooth
    /// surface met at a slant, the floor at a glance, mirrors the ping away).
    /// shortcut: a centre ray and two rings of 8, all equally loud; sample finer (or weight
    /// by the transducer's lobe) if thin poles at the beam's edge matter.
    pub fn echo(&self, b: usize, half: f32, max: f32) -> Option<(usize, f32)> {
        let cos_max = ECHO_MAX_DEG.to_radians().cos();
        let mut best: Option<(usize, f32)> = None;
        for i in 0..ECHO_RAYS {
            // Ray 0 on the axis, 1..=8 at half/2, 9..=16 at half (the rings staggered).
            let (ring, k) = if i == 0 {
                (0.0, 0)
            } else {
                (i.div_ceil(8) as f32 / 2.0, i)
            };
            let (a, phi) = (
                half * ring,
                k as f32 * core::f32::consts::FRAC_PI_4 + ring * 0.4,
            );
            let dir = Vector::new(a.cos(), a.sin() * phi.cos(), a.sin() * phi.sin());
            if let Some((c, hit)) = self.cast(b, [0.0; 3], dir, max) {
                let p = self.w.bodies[self.bodies[b]].position();
                let facing = -hit.normal.dot(p.rotation * dir);
                if facing >= cos_max && best.is_none_or(|(_, t)| hit.time_of_impact < t) {
                    best = Some((c, hit.time_of_impact));
                }
            }
        }
        best
    }

    /// The first hit of a ray from `from` along `dir`, both in body `b`'s own frame.
    fn cast(
        &self,
        b: usize,
        from: [f32; 3],
        dir: Vector,
        max: f32,
    ) -> Option<(usize, RayIntersection)> {
        let h = self.bodies[b];
        let p = self.w.bodies[h].position();
        let ray = Ray::new(
            p.translation + p.rotation * Vector::from(from),
            p.rotation * dir,
        );
        let filter = QueryFilter::default().exclude_rigid_body(h);
        let (c, hit) = self.w.cast_ray_and_get_normal(&ray, max, true, filter)?;
        let body = self.w.colliders[c].parent().expect("parent");
        Some((
            self.bodies.iter().position(|&x| x == body).expect("body"),
            hit,
        ))
    }

    /// Kind of joint `j`.
    pub fn kind(&self, j: usize) -> JointKind {
        self.joints[j].kind
    }

    /// Pairs of bodies (indices, lower first, sorted) touching after the last step. Bodies joined
    /// by a joint do not collide.
    pub fn contacts(&self) -> Vec<(usize, usize)> {
        let body = |c: ColliderHandle| {
            let h = self.w.colliders[c].parent().expect("parent");
            self.bodies.iter().position(|&b| b == h).expect("body")
        };
        let mut out: Vec<_> = (self.w.narrow_phase.contact_pairs())
            .filter(|p| p.has_any_active_contact())
            .map(|p| {
                let (x, y) = (body(p.collider1), body(p.collider2));
                (x.min(y), x.max(y))
            })
            .collect();
        out.sort_unstable();
        out.dedup();
        out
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
                    friction: 0.5,
                    reflectance: 0.5,
                    rot_deg: [0.0; 3],
                    inertia: None,
                },
                BodyDef {
                    id: "arm".into(),
                    shape: Shape::Box([0.1, 0.01, 0.01]),
                    pos: [0.05, 0.0, 0.0],
                    mass_kg: mass,
                    fixed: false,
                    friction: 0.5,
                    reflectance: 0.5,
                    rot_deg: [0.0; 3],
                    inertia: None,
                },
            ],
            mounts: vec![],
            gears: vec![],
            drone: None,
            joints: vec![JointDef {
                id: "j".into(),
                a: "base".into(),
                b: "arm".into(),
                anchor: [0.0, 0.0, 0.0],
                axis: [0.0, 0.0, 1.0],
                kind: JointKind::Revolute,
                limits_deg: None,
                limits_mm: None,
                servo: None,
                motor: None,
                zero_deg: 90.0,
                damping: 0.0,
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
        // Held still, an IMU on the arm feels 1 g upwards.
        let (f, _) = w.imu(1);
        assert!((f[1] - 9.81).abs() < 0.05 && f[0].abs() < 0.05, "{f:?}");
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

    #[test]
    fn a_torque_spins_a_wheel_about_its_axle() {
        // 100 g disc, r = 3 cm, on an axle along z: I = m·r²/2 = 4.5e-5 kg·m².
        let mut w = World::new(&Mech {
            gravity: [0.0; 3],
            bodies: vec![
                BodyDef {
                    id: "frame".into(),
                    shape: Shape::Box([0.02; 3]),
                    pos: [0.0; 3],
                    mass_kg: 1.0,
                    fixed: true,
                    friction: 0.5,
                    reflectance: 0.5,
                    rot_deg: [0.0; 3],
                    inertia: None,
                },
                BodyDef {
                    id: "wheel".into(),
                    shape: Shape::Cylinder {
                        radius: 0.03,
                        height: 0.01,
                        axis: Axis::Z,
                    },
                    pos: [0.0, 0.0, 0.03],
                    mass_kg: 0.1,
                    fixed: false,
                    friction: 1.0,
                    reflectance: 0.5,
                    rot_deg: [0.0; 3],
                    inertia: None,
                },
            ],
            mounts: vec![],
            gears: vec![],
            drone: None,
            joints: vec![JointDef {
                id: "axle".into(),
                a: "frame".into(),
                b: "wheel".into(),
                anchor: [0.0, 0.0, 0.03],
                axis: [0.0, 0.0, 1.0],
                kind: JointKind::Revolute,
                limits_deg: None,
                limits_mm: None,
                servo: None,
                motor: Some("m".into()),
                zero_deg: 90.0,
                damping: 0.0,
            }],
        })
        .unwrap();
        for _ in 0..100 {
            w.drive_torque(0, 0.001);
            w.step();
        }
        // ω = τ·t / I = 0.001 · 0.1 / 4.5e-5 ≈ 2.22 rad/s, angle = ω·t/2 ≈ 0.111 rad.
        assert!((w.speed(0) - 2.222).abs() < 0.03, "speed {}", w.speed(0));
        assert!((w.angle(0) - 0.111).abs() < 0.003, "angle {}", w.angle(0));
        // An IMU on the wheel: no linear motion, spin about the axle (body z).
        let (f, g) = w.imu(1);
        assert!(f.iter().all(|x| x.abs() < 1e-3), "{f:?}");
        assert!(
            (g[2] - w.speed(0)).abs() < 1e-3 && g[0].abs() < 1e-3,
            "{g:?}"
        );
        // Without torque it coasts (torques last one step).
        w.step();
        assert!((w.speed(0) - 2.222).abs() < 0.03, "coasts {}", w.speed(0));
    }

    fn world(json: &str) -> World {
        World::new(&serde_json::from_str(json).unwrap()).unwrap()
    }

    #[test]
    fn a_turned_arm_behaves_like_the_straight_one() {
        // The arm of `arm()`, modelled upright and turned −90° about z to lie along +x.
        let mut w = world(
            r#"{"bodies":[
              {"id":"base","shape":{"box":[0.04,0.04,0.04]},"pos":[0,-0.03,0],"mass_kg":0.1,"fixed":true},
              {"id":"arm","shape":{"box":[0.01,0.1,0.01]},"pos":[0.05,0,0],"rot_deg":[0,0,-90],"mass_kg":0.02}],
             "joints":[{"id":"j","a":"base","b":"arm","anchor":[0,0,0],"axis":[0,0,1]}]}"#,
        );
        run(&mut w, 0.0, 0.176, 500);
        assert!(w.angle(0).abs() < 0.02, "holds level: {}", w.angle(0));
        assert!((w.torque(0) - 0.02 * 9.81 * 0.05).abs() < 5e-4);
        // Its own y runs along the world's +x: 1 g up is along its −x.
        let (f, _) = w.imu(1);
        assert!((f[0] + 9.81).abs() < 0.05 && f[1].abs() < 0.05, "{f:?}");
        run(&mut w, 1.0, 0.176, 1000);
        let p = w.pose(1).pos;
        assert!((p[0] - 0.05 * 1f32.cos()).abs() < 2e-3, "{p:?}");
        assert!((p[1] - 0.05 * 1f32.sin()).abs() < 2e-3, "{p:?}");
    }

    #[test]
    fn a_slide_stops_at_its_limit_and_glued_or_balled_bodies_hang() {
        let mut w = world(
            r#"{"bodies":[
              {"id":"frame","shape":{"box":[0.02,0.02,0.02]},"pos":[0,0,0],"rot_deg":[0,0,30],"fixed":true},
              {"id":"slider","shape":{"box":[0.02,0.02,0.02]},"pos":[0,0.05,0]},
              {"id":"glued","shape":{"box":[0.02,0.02,0.02]},"pos":[0.05,0,0],"rot_deg":[45,0,0]},
              {"id":"bob","shape":{"ball":{"radius":0.01}},"pos":[0,0,0.1]}],
             "joints":[
              {"id":"slide","kind":"prismatic","a":"frame","b":"slider","anchor":[0,0.05,0],"axis":[0,1,0],"limits_mm":[-20,0]},
              {"id":"glue","kind":"fixed","a":"frame","b":"glued","anchor":[0.03,0,0]},
              {"id":"ball","kind":"ball","a":"frame","b":"bob","anchor":[0,0,0]}]}"#,
        );
        let start = w.pose(2);
        for _ in 0..1000 {
            w.step();
        }
        assert!(
            (w.angle(0) + 0.02).abs() < 1e-3,
            "slid down to the stop: {}",
            w.angle(0)
        );
        assert!((w.pose(1).pos[1] - 0.03).abs() < 1e-3);
        let g = w.pose(2);
        assert!(
            (0..3).all(|i| (g.pos[i] - start.pos[i]).abs() < 1e-3),
            "{g:?} {start:?}"
        );
        assert!((0..4).all(|i| (g.quat[i] - start.quat[i]).abs() < 1e-2));
        // The bob swings down from level, 10 cm from the socket.
        let b = w.pose(3).pos;
        let r = (b[0] * b[0] + b[1] * b[1] + b[2] * b[2]).sqrt();
        assert!(b[1] < -0.05 && (r - 0.1).abs() < 2e-3, "{b:?}");
        assert_eq!(w.angle(1), 0.0);
        assert!(w.contacts().is_empty(), "joined bodies do not collide");
    }

    #[test]
    fn a_dropped_ball_reports_touching_the_floor() {
        let mut w = world(
            r#"{"bodies":[
              {"id":"floor","shape":{"box":[0.2,0.02,0.2]},"pos":[0,-0.01,0],"fixed":true},
              {"id":"ball","shape":{"ball":{"radius":0.01}},"pos":[0,0.05,0]},
              {"id":"tag","shape":{"ball":{"radius":0.01}},"pos":[1,0,0],"rot_deg":[30,40,50],"fixed":true}]}"#,
        );
        // Turned as three.js turns an object with the same Euler angles: Rx · Ry · Rz.
        let q = Rotation::from_axis_angle(Vector::X, 30f32.to_radians())
            * Rotation::from_axis_angle(Vector::Y, 40f32.to_radians())
            * Rotation::from_axis_angle(Vector::Z, 50f32.to_radians());
        let t = w.pose(2).quat;
        assert!(
            (0..4).all(|i| (t[i] - q.to_array()[i]).abs() < 1e-5),
            "{t:?} {q:?}"
        );
        w.step();
        assert!(w.contacts().is_empty());
        for _ in 0..300 {
            w.step();
        }
        assert_eq!(w.contacts(), vec![(0, 1)]);
    }

    #[test]
    fn a_mesh_body_collides_as_its_hull() {
        // A 2 cm cube given as a mesh (8 corners, 12 triangles) rests on the floor at y = 1 cm.
        let c = 0.01;
        let mut positions = vec![];
        for i in 0..8 {
            positions.extend([i & 1, i >> 1 & 1, i >> 2 & 1].map(|b| if b == 1 { c } else { -c }));
        }
        let indices = vec![
            0, 1, 3, 0, 3, 2, 4, 6, 7, 4, 7, 5, 0, 4, 5, 0, 5, 1, 2, 3, 7, 2, 7, 6, 0, 2, 6, 0, 6,
            4, 1, 5, 7, 1, 7, 3,
        ];
        let mesh = serde_json::json!({"mesh": {"positions": positions, "indices": indices}});
        let mut w = world(&format!(
            r#"{{"bodies":[{{"id":"floor","shape":{{"box":[0.2,0.02,0.2]}},"pos":[0,-0.01,0],"fixed":true}},
              {{"id":"cube","shape":{mesh},"pos":[0,0.05,0]}}]}}"#
        ));
        for _ in 0..600 {
            w.step();
        }
        let y = w.pose(1).pos[1];
        assert!((y - c).abs() < 1e-3, "{y}");
        let flat = r#"{"bodies":[{"id":"f","shape":{"mesh":{"positions":[0,0,0,1,0,0,0,1,0],"indices":[0,1,2]}},"pos":[0,0,0]}]}"#;
        let m: Mech = serde_json::from_str(flat).unwrap();
        assert!(World::new(&m).err().unwrap().contains("sizes must be > 0"));
    }

    #[test]
    fn only_a_hinge_takes_a_motor_or_an_encoder() {
        let bodies = r#""bodies":[{"id":"a","shape":{"ball":{"radius":0.01}},"pos":[0,0,0]},
                                    {"id":"b","shape":{"ball":{"radius":0.01}},"pos":[0,0.1,0]}]"#;
        let make = |rest: &str| {
            World::new(&serde_json::from_str(&format!("{{{bodies},{rest}}}")).unwrap())
        };
        let e = make(
            r#""joints":[{"id":"s","kind":"prismatic","a":"a","b":"b","anchor":[0,0,0],"axis":[0,1,0],"servo":"sv"}]"#,
        );
        assert!(e.err().unwrap().contains("revolute"));
        let e = make(
            r#""joints":[{"id":"s","kind":"ball","a":"a","b":"b","anchor":[0,0,0]}],"mounts":[{"part":"enc","joint":"s"}]"#,
        );
        assert!(e.err().unwrap().contains("revolute"));
    }

    #[test]
    fn a_ray_along_a_body_finds_the_nearest_other_body() {
        // A sensor at the origin looking along +x (the wall's face is at 0.49 m); turned 90°
        // about y (and 0.5 m higher) it looks along −z (the post's face is at 0.29 m).
        let mut w = world(
            r#"{"gravity":[0,0,0],"bodies":[
              {"id":"eye","shape":{"box":[0.004,0.02,0.04]},"pos":[0,0,0],"fixed":true},
              {"id":"wall","shape":{"box":[0.02,0.2,0.2]},"pos":[0.5,0,0],"fixed":true},
              {"id":"post","shape":{"box":[0.02,0.2,0.02]},"pos":[0,0.5,-0.3],"fixed":true},
              {"id":"turned","shape":{"box":[0.004,0.02,0.04]},"pos":[0,0.5,0],"rot_deg":[0,90,0],"fixed":true}]}"#,
        );
        w.step();
        let (hit, r) = w.range(0, [0.0; 3], 4.0).unwrap();
        assert!(hit == 1 && (r - 0.49).abs() < 1e-4, "{hit} {r}");
        let (hit, r) = w.range(3, [0.0; 3], 4.0).unwrap();
        assert!(hit == 2 && (r - 0.29).abs() < 1e-4, "{hit} {r}");
        assert_eq!(w.range(0, [0.0; 3], 0.3), None, "out of range");
        // A start shifted along the turned sensor's own z (world +x) still meets the 2 cm post
        // 5 mm off its centre, and misses it 2 cm off.
        assert_eq!(w.range(3, [0.0, 0.0, 0.005], 4.0).map(|h| h.0), Some(2));
        assert_eq!(w.range(3, [0.0, 0.0, 0.02], 4.0), None);
    }

    #[test]
    fn a_sonar_hears_its_cone_but_not_a_glancing_floor() {
        // Sonar 5 cm above a floor looking along +x; a 2 cm pole 0.5 m ahead and 5 cm to the
        // side (5.7° off the axis) is missed by the thin ray, heard in the 7.5° half-cone;
        // the floor (met at ≤ 7.5° from its plane) echoes nothing.
        let mut w = world(
            r#"{"gravity":[0,0,0],"bodies":[
              {"id":"eye","shape":{"box":[0.004,0.02,0.04]},"pos":[0,0.05,0],"fixed":true},
              {"id":"floor","shape":{"box":[3,0.02,3]},"pos":[0,-0.01,0],"fixed":true},
              {"id":"pole","shape":{"box":[0.02,0.3,0.02]},"pos":[0.5,0.15,0.05],"fixed":true}]}"#,
        );
        w.step();
        let half = 7.5_f32.to_radians();
        assert_eq!(w.range(0, [0.0; 3], 4.0), None);
        let (hit, r) = w.echo(0, half, 4.0).unwrap();
        assert!(hit == 2 && (0.49..0.5).contains(&r), "{hit} {r}");
        assert_eq!(
            w.echo(0, half / 4.0, 4.0),
            None,
            "narrower cone misses the pole"
        );
    }

    #[test]
    fn a_gear_pair_turns_in_ratio_and_carries_the_load() {
        // A driver shaft and an arm shaft on a fixed plate, in mesh at −0.5: the arm turns half
        // as far, the other way. Holding the 20 g arm level at 5 cm takes ~9.8 mN·m at the arm,
        // so half that at the driver.
        let mut w = world(
            r#"{"bodies":[
              {"id":"plate","shape":{"box":[0.1,0.1,0.01]},"pos":[0,0,-0.02],"fixed":true},
              {"id":"pinion","shape":{"cylinder":{"radius":0.01,"height":0.005,"axis":"z"}},"pos":[0,0,0],"mass_kg":0.005},
              {"id":"arm","shape":{"box":[0.1,0.01,0.01]},"pos":[0.05,0.03,0],"mass_kg":0.02}],
             "joints":[
              {"id":"in","a":"plate","b":"pinion","anchor":[0,0,0],"axis":[0,0,1]},
              {"id":"out","a":"plate","b":"arm","anchor":[0,0.03,0],"axis":[0,0,1]}],
             "gears":[{"a":"in","b":"out","ratio":-0.5}]}"#,
        );
        run(&mut w, 0.0, 0.176, 500);
        assert!(w.angle(1).abs() < 0.02, "held level: {}", w.angle(1));
        let t = w.torque(0);
        assert!(
            (t - 0.5 * 0.02 * 9.81 * 0.05).abs() < 1e-3,
            "driver torque {t}"
        );
        run(&mut w, 1.0, 0.176, 1000);
        assert!(
            (w.angle(0) - 1.0).abs() < 0.02,
            "driver at 1 rad: {}",
            w.angle(0)
        );
        assert!(
            (w.angle(1) + 0.5).abs() < 0.02,
            "arm at −0.5 rad: {}",
            w.angle(1)
        );
        // Spinning the driver past a full turn keeps the mesh (angles unwrap).
        let mut w = world(
            r#"{"gravity":[0,0,0],"bodies":[
              {"id":"plate","shape":{"box":[0.1,0.1,0.01]},"pos":[0,0,-0.02],"fixed":true},
              {"id":"x","shape":{"cylinder":{"radius":0.01,"height":0.005,"axis":"z"}},"pos":[0,0,0]},
              {"id":"y","shape":{"cylinder":{"radius":0.02,"height":0.005,"axis":"z"}},"pos":[0.03,0,0]}],
             "joints":[
              {"id":"x","a":"plate","b":"x","anchor":[0,0,0],"axis":[0,0,1],"motor":"m"},
              {"id":"y","a":"plate","b":"y","anchor":[0.03,0,0],"axis":[0,0,1]}],
             "gears":[{"a":"x","b":"y","ratio":-0.5}]}"#,
        );
        for _ in 0..2000 {
            w.drive_torque(0, 1e-4);
            w.step();
        }
        let (sx, sy) = (w.speed(0), w.speed(1));
        assert!(sx > 10.0 && (sy + 0.5 * sx).abs() < 0.01 * sx, "{sx} {sy}");
        let g = &w.gears[0];
        assert!(
            (g.turned[1] + 0.5 * g.turned[0]).abs() < 0.01,
            "{:?}",
            g.turned
        );
        assert!(g.turned[0] > 2.0 * core::f32::consts::TAU, "{:?}", g.turned);
    }

    #[test]
    fn a_gear_needs_two_revolute_joints() {
        let base = r#""bodies":[{"id":"a","shape":{"ball":{"radius":0.01}},"pos":[0,0,0],"fixed":true},
                                 {"id":"b","shape":{"ball":{"radius":0.01}},"pos":[0,0.1,0]}],
                      "joints":[{"id":"h","a":"a","b":"b","anchor":[0,0,0],"axis":[0,0,1]},
                                {"id":"s","kind":"prismatic","a":"a","b":"b","anchor":[0,0,0],"axis":[0,1,0]}]"#;
        let make = |g: &str| {
            World::new(&serde_json::from_str(&format!("{{{base},\"gears\":[{g}]}}")).unwrap())
        };
        assert!(
            make(r#"{"a":"h","b":"s","ratio":2}"#)
                .err()
                .unwrap()
                .contains("not a revolute")
        );
        assert!(
            make(r#"{"a":"h","b":"h","ratio":2}"#)
                .err()
                .unwrap()
                .contains("two different")
        );
        assert!(
            make(r#"{"a":"h","b":"x","ratio":2}"#)
                .err()
                .unwrap()
                .contains("not a revolute")
        );
    }
}
