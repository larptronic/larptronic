//! Geometry executor (§6.2): runs a `cad_kernel` `OpProgram` on OpenCascade and
//! keeps the resulting shapes, so a later regeneration only sends the ops from
//! the edited feature on. Profiles are kept by sketch feature id, bodies by name.
//!
//! First slice: profiles, extrude, revolve (new, fuse, cut), boolean, volume and
//! triangle meshes. Fillet, chamfer, patterns, mirror and STEP import report
//! "not supported by the executor yet".

use std::collections::{BTreeMap, HashMap};
use std::ffi::{CStr, c_char, c_void};

use cad_kernel::Op;
use cad_kernel::timeline::{BoolOp, FeatureError, OpProgram, Seg};

#[cfg(occt)]
unsafe extern "C" {
    fn lt_error() -> *const c_char;
    fn lt_free(h: *mut c_void);
    fn lt_profile(
        frame: *const f64,
        nloops: i32,
        loop_len: *const i32,
        kinds: *const i32,
        data: *const f64,
    ) -> *mut c_void;
    fn lt_extrude(p: *const c_void, d0: f64, d1: f64) -> *mut c_void;
    fn lt_revolve(
        p: *const c_void,
        origin: *const f64,
        axis: *const f64,
        angle: f64,
    ) -> *mut c_void;
    fn lt_boolean(a: *const c_void, b: *const c_void, op: i32) -> *mut c_void;
    fn lt_volume(h: *const c_void) -> f64;
    fn lt_mesh(
        h: *const c_void,
        deflection: f64,
        pos: *mut *mut f32,
        npos: *mut i64,
        idx: *mut *mut u32,
    ) -> i64;
    fn lt_free_buf(p: *mut c_void);
}

/// Without OCCT every op fails with this message (see build.rs).
#[cfg(not(occt))]
mod stub {
    use std::ffi::{c_char, c_void};
    const MSG: &CStr =
        c"built without OpenCascade: install libocct-modeling-algorithms-dev and rebuild";
    use std::ffi::CStr;
    pub unsafe fn lt_error() -> *const c_char {
        MSG.as_ptr()
    }
    pub unsafe fn lt_free(_: *mut c_void) {}
    pub unsafe fn lt_profile(
        _: *const f64,
        _: i32,
        _: *const i32,
        _: *const i32,
        _: *const f64,
    ) -> *mut c_void {
        std::ptr::null_mut()
    }
    pub unsafe fn lt_extrude(_: *const c_void, _: f64, _: f64) -> *mut c_void {
        std::ptr::null_mut()
    }
    pub unsafe fn lt_revolve(
        _: *const c_void,
        _: *const f64,
        _: *const f64,
        _: f64,
    ) -> *mut c_void {
        std::ptr::null_mut()
    }
    pub unsafe fn lt_boolean(_: *const c_void, _: *const c_void, _: i32) -> *mut c_void {
        std::ptr::null_mut()
    }
    pub unsafe fn lt_volume(_: *const c_void) -> f64 {
        0.0
    }
    pub unsafe fn lt_mesh(
        _: *const c_void,
        _: f64,
        _: *mut *mut f32,
        _: *mut i64,
        _: *mut *mut u32,
    ) -> i64 {
        -1
    }
    pub unsafe fn lt_free_buf(_: *mut c_void) {}
}
#[cfg(not(occt))]
use stub::*;

/// True when the executor was built against OpenCascade.
pub fn available() -> bool {
    cfg!(occt)
}

/// An owned OCCT handle (a profile or a shape).
struct Shape(*mut c_void);

impl Drop for Shape {
    fn drop(&mut self) {
        unsafe { lt_free(self.0) }
    }
}

fn wrap(h: *mut c_void) -> Result<Shape, String> {
    if h.is_null() {
        Err(unsafe { CStr::from_ptr(lt_error()) }
            .to_string_lossy()
            .into_owned())
    } else {
        Ok(Shape(h))
    }
}

/// A triangle mesh in mm, for the 3D view and STL export.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    pub positions: Vec<f32>,
    pub indices: Vec<u32>,
}

#[derive(Default)]
pub struct Executor {
    profiles: HashMap<String, Shape>,
    bodies: BTreeMap<String, Shape>,
}

impl Executor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Runs the ops in order. A failed op is reported and leaves its body as it
    /// was; ops that need a missing profile or body report that instead.
    pub fn run(&mut self, program: &OpProgram) -> Result<(), Vec<FeatureError>> {
        let mut errors = Vec::new();
        for op in &program.ops {
            if let Err(message) = self.op(op) {
                errors.push(FeatureError {
                    feature: feature_of(op).to_string(),
                    message,
                });
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    pub fn bodies(&self) -> impl Iterator<Item = &str> {
        self.bodies.keys().map(String::as_str)
    }

    /// Volume in mm³.
    pub fn volume(&self, body: &str) -> Option<f64> {
        self.bodies.get(body).map(|s| unsafe { lt_volume(s.0) })
    }

    /// Triangulates a body with the given chordal deflection in mm.
    pub fn mesh(&self, body: &str, deflection: f64) -> Option<Result<Mesh, String>> {
        let s = self.bodies.get(body)?;
        let (mut pos, mut npos, mut idx) = (std::ptr::null_mut(), 0i64, std::ptr::null_mut());
        let n = unsafe { lt_mesh(s.0, deflection, &mut pos, &mut npos, &mut idx) };
        if n < 0 {
            return Some(Err(unsafe { CStr::from_ptr(lt_error()) }
                .to_string_lossy()
                .into_owned()));
        }
        let mesh = unsafe {
            Mesh {
                positions: std::slice::from_raw_parts(pos, npos as usize).to_vec(),
                indices: std::slice::from_raw_parts(idx, 3 * n as usize).to_vec(),
            }
        };
        unsafe {
            lt_free_buf(pos.cast());
            lt_free_buf(idx.cast());
        }
        Some(Ok(mesh))
    }

    fn body(&self, name: &str) -> Result<&Shape, String> {
        self.bodies
            .get(name)
            .ok_or_else(|| format!("uses missing body {name}"))
    }

    /// Applies a new solid to `body` as the op says.
    fn place(&mut self, body: &str, solid: Shape, op: BoolOp) -> Result<(), String> {
        let solid = match op {
            BoolOp::New => solid,
            BoolOp::Fuse | BoolOp::Cut => {
                let code = if op == BoolOp::Fuse { 1 } else { 2 };
                wrap(unsafe { lt_boolean(self.body(body)?.0, solid.0, code) })?
            }
        };
        self.bodies.insert(body.to_string(), solid);
        Ok(())
    }

    fn op(&mut self, op: &Op) -> Result<(), String> {
        match op {
            Op::Profile {
                feature,
                frame,
                loops,
            } => {
                let f: Vec<f64> = [frame.origin, frame.x, frame.y].concat();
                let (mut lens, mut kinds, mut data) = (Vec::new(), Vec::new(), Vec::new());
                for l in loops {
                    lens.push(l.len() as i32);
                    for s in l {
                        let (k, d) = match *s {
                            Seg::Line { from, to, .. } => {
                                (0, [from[0], from[1], to[0], to[1], 0.0, 0.0])
                            }
                            Seg::Arc {
                                center,
                                from,
                                to,
                                ccw,
                                ..
                            } => (
                                if ccw { 1 } else { 2 },
                                [center[0], center[1], from[0], from[1], to[0], to[1]],
                            ),
                            Seg::Circle { center, r, .. } => {
                                (3, [center[0], center[1], r, 0.0, 0.0, 0.0])
                            }
                        };
                        kinds.push(k);
                        data.extend(d);
                    }
                }
                let p = wrap(unsafe {
                    lt_profile(
                        f.as_ptr(),
                        lens.len() as i32,
                        lens.as_ptr(),
                        kinds.as_ptr(),
                        data.as_ptr(),
                    )
                })?;
                self.profiles.insert(feature.clone(), p);
                Ok(())
            }
            Op::Extrude {
                profile,
                distance,
                symmetric,
                op,
                body,
                ..
            } => {
                let p = self
                    .profiles
                    .get(profile)
                    .ok_or(format!("uses missing profile {profile}"))?;
                // Symmetric splits the distance evenly on both sides of the sketch.
                let (d0, d1) = if *symmetric {
                    (-distance.abs() / 2.0, distance.abs() / 2.0)
                } else {
                    (distance.min(0.0), distance.max(0.0))
                };
                let s = wrap(unsafe { lt_extrude(p.0, d0, d1) })?;
                self.place(body, s, *op)
            }
            Op::Revolve {
                profile,
                origin,
                axis,
                angle,
                op,
                body,
                ..
            } => {
                let p = self
                    .profiles
                    .get(profile)
                    .ok_or(format!("uses missing profile {profile}"))?;
                let s = wrap(unsafe { lt_revolve(p.0, origin.as_ptr(), axis.as_ptr(), *angle) })?;
                self.place(body, s, *op)
            }
            Op::Boolean {
                body, tools, op, ..
            } => {
                for t in tools {
                    let tool = self
                        .bodies
                        .remove(t)
                        .ok_or(format!("uses missing body {t}"))?;
                    self.place(body, tool, *op)?;
                }
                Ok(())
            }
            _ => Err("not supported by the executor yet".into()),
        }
    }
}

fn feature_of(op: &Op) -> &str {
    match op {
        Op::Profile { feature, .. }
        | Op::Extrude { feature, .. }
        | Op::Revolve { feature, .. }
        | Op::Fillet { feature, .. }
        | Op::Chamfer { feature, .. }
        | Op::LinearPattern { feature, .. }
        | Op::CircularPattern { feature, .. }
        | Op::Mirror { feature, .. }
        | Op::Boolean { feature, .. }
        | Op::ImportStep { feature, .. } => feature,
    }
}
