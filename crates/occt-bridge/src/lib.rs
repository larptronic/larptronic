//! Geometry executor (§6.2): runs a `cad_kernel` `OpProgram` on OpenCascade and
//! keeps the resulting shapes, so a later regeneration only sends the ops from
//! the edited feature on. Profiles are kept by sketch feature id, bodies by name.
//! `run` keeps the state after every op and starts the next run from the first op
//! that differs, so callers can always send the whole program.
//!
//! Profiles, extrude, revolve (new, fuse, cut), boolean, linear and circular
//! patterns, mirror, fillet and chamfer on named edges, STEP import, volume,
//! triangle meshes, STEP and STL export.

use std::collections::{BTreeMap, HashMap};
use std::ffi::{CStr, c_char, c_void};
use std::path::Path;

use cad_kernel::Op;
use cad_kernel::timeline::{BoolOp, FeatureError, Generator, OpProgram, Seg, TopoRef};

/// Regenerates a CAD timeline (JSON) on `ex`, which reuses what it kept from its
/// last run up to the first changed op. Import paths are resolved against `base`.
/// Returns one "feature: message" per failed feature; a timeline that does not
/// parse or plan is an error.
pub fn regen(ex: &mut Executor, text: &str, base: &Path) -> Result<Vec<String>, String> {
    let report = |errs: Vec<FeatureError>| {
        errs.iter()
            .map(|e| format!("{}: {}", e.feature, e.message))
            .collect::<Vec<_>>()
    };
    let timeline: cad_kernel::Timeline = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let mut program = timeline.regen_plan(0).map_err(|e| report(e).join("\n"))?;
    for op in &mut program.ops {
        if let Op::ImportStep { path: p, .. } = op {
            *p = base.join(&*p).to_string_lossy().into_owned();
        }
    }
    Ok(ex.run(&program).err().map(report).unwrap_or_default())
}

/// `regen`, then what the CAD view shows: `{bodies: [{name, volume, positions,
/// indices}], errors}`, meshes in mm; a body that fails to mesh is an error. An assembly
/// (`cad_kernel::Assembly`, timelines inline) names its bodies `<part>/<body>`, placed, and
/// when nothing failed adds `mech`, the assembly as a 3D bench.
pub fn regen_view(ex: &mut Executor, text: &str, base: &Path) -> Result<serde_json::Value, String> {
    let doc: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if doc.get("parts").is_some() {
        return assembly_view(ex, doc, base);
    }
    let mut errors = regen(ex, text, base)?;
    let mut bodies = Vec::new();
    for b in ex.bodies() {
        match ex.mesh(b, 0.1) {
            Some(Ok(m)) => bodies.push(serde_json::json!({"name": b, "volume": ex.volume(b),
                "positions": m.positions, "indices": m.indices})),
            Some(Err(e)) => errors.push(format!("{b}: mesh failed: {e}")),
            None => {}
        }
    }
    Ok(serde_json::json!({"bodies": bodies, "errors": errors}))
}

fn assembly_view(
    ex: &mut Executor,
    doc: serde_json::Value,
    base: &Path,
) -> Result<serde_json::Value, String> {
    let asm: cad_kernel::Assembly = serde_json::from_value(doc).map_err(|e| e.to_string())?;
    asm.check()?;
    let (mut bodies, mut errors) = (Vec::new(), Vec::new());
    let mut done = vec![false; asm.parts.len()];
    for i in 0..asm.parts.len() {
        if done[i] {
            continue;
        }
        // Instances of one timeline regenerate once.
        let same: Vec<&cad_kernel::Instance> = (i..asm.parts.len())
            .filter(|&j| asm.parts[j].timeline == asm.parts[i].timeline)
            .map(|j| {
                done[j] = true;
                &asm.parts[j]
            })
            .collect();
        let ids = same
            .iter()
            .map(|p| p.id.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let text = serde_json::to_string(&asm.parts[i].timeline).map_err(|e| e.to_string())?;
        // A part whose timeline does not plan is reported; the other parts still show.
        match regen(ex, &text, base) {
            Ok(errs) => errors.extend(errs.iter().map(|e| format!("{ids}: {e}"))),
            Err(e) => {
                errors.push(format!("{ids}: {e}"));
                continue;
            }
        }
        for b in ex.bodies() {
            match ex.mesh(b, 0.1) {
                Some(Ok(m)) => {
                    for p in &same {
                        let positions: Vec<f32> = m
                            .positions
                            .chunks(3)
                            .flat_map(|v| {
                                p.place([v[0], v[1], v[2]].map(f64::from)).map(|x| x as f32)
                            })
                            .collect();
                        bodies.push(serde_json::json!({"name": format!("{}/{b}", p.id),
                            "volume": ex.volume(b), "positions": positions, "indices": m.indices}));
                    }
                }
                Some(Err(e)) => errors.push(format!("{ids}: {b}: mesh failed: {e}")),
                None => {}
            }
        }
    }
    let mut view = serde_json::json!({"bodies": bodies, "errors": errors});
    if errors.is_empty() {
        view["mech"] = bench(&asm, &bodies);
    }
    Ok(view)
}

/// The assembly as a 3D bench (`physics::Mech`): one body per part, its bodies' meshes moved
/// into the bench's frame (m, y up: CAD (x, y, z) mm → (x, z, −y) / 1000) around their
/// bounding-box centre, mass from volume × density; joints moved the same way.
fn bench(asm: &cad_kernel::Assembly, bodies: &[serde_json::Value]) -> serde_json::Value {
    let to_bench = |p: [f64; 3]| [p[0], p[2], -p[1]];
    let mut out = Vec::new();
    for part in &asm.parts {
        let prefix = format!("{}/", part.id);
        let (mut pts, mut indices, mut volume) = (Vec::<[f64; 3]>::new(), Vec::<u64>::new(), 0.0);
        for b in bodies
            .iter()
            .filter(|b| b["name"].as_str().is_some_and(|n| n.starts_with(&prefix)))
        {
            let base = pts.len() as u64;
            let p: Vec<f64> = b["positions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_f64())
                .collect();
            pts.extend(
                p.chunks(3)
                    .map(|v| to_bench([v[0], v[1], v[2]].map(|x| x / 1000.0))),
            );
            indices.extend(
                b["indices"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|i| i.as_u64())
                    .map(|i| i + base),
            );
            volume += b["volume"].as_f64().unwrap_or(0.0);
        }
        if pts.is_empty() {
            continue;
        }
        let centre: [f64; 3] = std::array::from_fn(|k| {
            let (lo, hi) = pts
                .iter()
                .fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p[k]), b.max(p[k])));
            (lo + hi) / 2.0
        });
        let positions: Vec<f32> = pts
            .iter()
            .flat_map(|p| (0..3).map(move |k| (p[k] - centre[k]) as f32))
            .collect();
        out.push(
            serde_json::json!({"id": part.id, "pos": centre.map(|x| x as f32),
            "shape": {"mesh": {"positions": positions, "indices": indices}},
            "mass_kg": volume * 1e-9 * part.density_kg_m3, "fixed": part.fixed}),
        );
    }
    let joints: Vec<serde_json::Value> = asm
        .joints
        .iter()
        .map(|j| {
            let mut j = j.clone();
            let vec3 = |v: &serde_json::Value| -> Option<[f64; 3]> {
                let a = v.as_array()?;
                Some([
                    a.first()?.as_f64()?,
                    a.get(1)?.as_f64()?,
                    a.get(2)?.as_f64()?,
                ])
            };
            if let Some(a) = j.get("anchor").and_then(vec3) {
                j.insert(
                    "anchor".into(),
                    serde_json::json!(to_bench(a.map(|x| x / 1000.0))),
                );
            }
            if let Some(a) = j.get("axis").and_then(vec3) {
                j.insert("axis".into(), serde_json::json!(to_bench(a)));
            }
            serde_json::Value::Object(j)
        })
        .collect();
    serde_json::json!({"bodies": out, "joints": joints})
}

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
        curves: *const i32,
    ) -> *mut c_void;
    fn lt_extrude(p: *const c_void, d0: f64, d1: f64, feature: *const c_char) -> *mut c_void;
    fn lt_revolve(
        p: *const c_void,
        origin: *const f64,
        axis: *const f64,
        angle: f64,
        feature: *const c_char,
    ) -> *mut c_void;
    fn lt_round(
        h: *const c_void,
        kind: i32,
        v: f64,
        n: i32,
        keys: *const *const c_char,
        centroids: *const f64,
    ) -> *mut c_void;
    fn lt_boolean(a: *const c_void, b: *const c_void, op: i32) -> *mut c_void;
    fn lt_clone(h: *const c_void) -> *mut c_void;
    fn lt_transform(h: *const c_void, kind: i32, d: *const f64) -> *mut c_void;
    fn lt_write_step(hs: *const *const c_void, n: i32, path: *const c_char) -> i32;
    fn lt_read_step(path: *const c_char) -> *mut c_void;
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
    const MSG: &CStr = c"built without OpenCascade: run scripts/occt-dev.sh and rebuild";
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
        _: *const i32,
    ) -> *mut c_void {
        std::ptr::null_mut()
    }
    pub unsafe fn lt_extrude(_: *const c_void, _: f64, _: f64, _: *const c_char) -> *mut c_void {
        std::ptr::null_mut()
    }
    pub unsafe fn lt_revolve(
        _: *const c_void,
        _: *const f64,
        _: *const f64,
        _: f64,
        _: *const c_char,
    ) -> *mut c_void {
        std::ptr::null_mut()
    }
    pub unsafe fn lt_round(
        _: *const c_void,
        _: i32,
        _: f64,
        _: i32,
        _: *const *const c_char,
        _: *const f64,
    ) -> *mut c_void {
        std::ptr::null_mut()
    }
    pub unsafe fn lt_boolean(_: *const c_void, _: *const c_void, _: i32) -> *mut c_void {
        std::ptr::null_mut()
    }
    pub unsafe fn lt_clone(_: *const c_void) -> *mut c_void {
        std::ptr::null_mut()
    }
    pub unsafe fn lt_transform(_: *const c_void, _: i32, _: *const f64) -> *mut c_void {
        std::ptr::null_mut()
    }
    pub unsafe fn lt_write_step(_: *const *const c_void, _: i32, _: *const c_char) -> i32 {
        -1
    }
    pub unsafe fn lt_read_step(_: *const c_char) -> *mut c_void {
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

// Handles share OCCT geometry, whose reference counts are atomic; the executor
// only uses them from one thread at a time (`&mut self`).
unsafe impl Send for Shape {}

impl Clone for Shape {
    fn clone(&self) -> Self {
        // Copying a handle only fails when memory runs out.
        wrap(unsafe { lt_clone(self.0) }).expect("clone of a shape handle")
    }
}

impl Drop for Shape {
    fn drop(&mut self) {
        unsafe { lt_free(self.0) }
    }
}

fn last_error() -> String {
    unsafe { CStr::from_ptr(lt_error()) }
        .to_string_lossy()
        .into_owned()
}

fn wrap(h: *mut c_void) -> Result<Shape, String> {
    if h.is_null() {
        Err(last_error())
    } else {
        Ok(Shape(h))
    }
}

fn cstr(s: &str) -> Result<std::ffi::CString, String> {
    std::ffi::CString::new(s).map_err(|e| e.to_string())
}

/// The executor's naming-map key for an edge reference (see `name_sweep` in executor.cpp).
fn edge_key(r: &TopoRef) -> Result<String, String> {
    let what = match r.generator {
        Generator::Lateral { curve } => format!("lateral edge of curve {curve}"),
        Generator::CapEdge { curve, end } => {
            format!(
                "{} cap edge of curve {curve}",
                if end { "end" } else { "start" }
            )
        }
        Generator::Cap { .. } => {
            return Err(format!("{}: a cap is a face, not an edge", r.feature));
        }
    };
    Ok(format!("{}: {what}", r.feature))
}

/// A moved copy: see `lt_transform` for the kinds.
fn moved(s: &Shape, kind: i32, d: &[f64]) -> Result<Shape, String> {
    wrap(unsafe { lt_transform(s.0, kind, d.as_ptr()) })
}

/// A triangle mesh in mm, for the 3D view and STL export.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    pub positions: Vec<f32>,
    pub indices: Vec<u32>,
}

impl Mesh {
    /// Binary STL of the given meshes as one solid, in mm.
    pub fn stl<'a>(meshes: impl IntoIterator<Item = &'a Mesh>) -> Vec<u8> {
        let meshes: Vec<&Mesh> = meshes.into_iter().collect();
        let n: usize = meshes.iter().map(|m| m.indices.len() / 3).sum();
        let mut out = vec![0u8; 80];
        out[..13].copy_from_slice(b"larptronic mm");
        out.extend((n as u32).to_le_bytes());
        for m in meshes {
            let p = |i: u32| {
                let i = 3 * i as usize;
                [m.positions[i], m.positions[i + 1], m.positions[i + 2]]
            };
            for t in m.indices.chunks(3) {
                let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
                let (u, v) = (
                    [b[0] - a[0], b[1] - a[1], b[2] - a[2]],
                    [c[0] - a[0], c[1] - a[1], c[2] - a[2]],
                );
                let nrm = [
                    u[1] * v[2] - u[2] * v[1],
                    u[2] * v[0] - u[0] * v[2],
                    u[0] * v[1] - u[1] * v[0],
                ];
                let l = (nrm[0] * nrm[0] + nrm[1] * nrm[1] + nrm[2] * nrm[2]).sqrt();
                let nrm = if l > 0.0 {
                    nrm.map(|x| x / l)
                } else {
                    [0.0; 3]
                };
                for x in [nrm, a, b, c].concat() {
                    out.extend(x.to_le_bytes());
                }
                out.extend([0, 0]);
            }
        }
        out
    }
}

#[derive(Clone, Default)]
struct State {
    profiles: HashMap<String, Shape>,
    bodies: BTreeMap<String, Shape>,
    /// What each extrude or revolve added to or cut from its body, so patterns
    /// and mirrors can repeat it. A `new` feature's copies are fused.
    tools: HashMap<String, (Shape, BoolOp)>,
}

/// One op of the last run: what it was, its import file's size and time, its
/// outcome and the state after it.
struct Done {
    op: Op,
    stamp: Option<(u64, std::time::SystemTime)>,
    result: Result<(), String>,
    after: State,
}

#[derive(Default)]
pub struct Executor {
    state: State,
    done: Vec<Done>,
    reused: usize,
}

/// Size and time of an imported file, so an edit to it reruns the import.
fn stamp(op: &Op) -> Option<(u64, std::time::SystemTime)> {
    let Op::ImportStep { path, .. } = op else {
        return None;
    };
    let m = std::fs::metadata(path).ok()?;
    Some((m.len(), m.modified().ok()?))
}

impl Executor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Runs the ops in order. A failed op is reported and leaves its body as it
    /// was; ops that need a missing profile or body report that instead. Ops equal
    /// to the last run's, from the start up to the first change, are not rerun:
    /// their state and errors are reused.
    pub fn run(&mut self, program: &OpProgram) -> Result<(), Vec<FeatureError>> {
        let same = self
            .done
            .iter()
            .zip(&program.ops)
            .take_while(|(d, op)| d.op == **op && d.stamp == stamp(op))
            .count();
        self.done.truncate(same);
        self.reused = same;
        self.state = self
            .done
            .last()
            .map(|d| d.after.clone())
            .unwrap_or_default();
        // shortcut: a full state snapshot per op (handle copies, not geometry); keep
        // only changed entries if timelines reach thousands of ops.
        for op in &program.ops[same..] {
            let result = self.state.op(op);
            self.done.push(Done {
                op: op.clone(),
                stamp: stamp(op),
                result,
                after: self.state.clone(),
            });
        }
        let errors: Vec<FeatureError> = self
            .done
            .iter()
            .filter_map(|d| {
                d.result.as_ref().err().map(|message| FeatureError {
                    feature: feature_of(&d.op).to_string(),
                    message: message.clone(),
                })
            })
            .collect();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    /// How many ops at the start of the last run came from the previous one.
    pub fn reused(&self) -> usize {
        self.reused
    }

    pub fn bodies(&self) -> impl Iterator<Item = &str> {
        self.state.bodies.keys().map(String::as_str)
    }

    /// Volume in mm³.
    pub fn volume(&self, body: &str) -> Option<f64> {
        self.state
            .bodies
            .get(body)
            .map(|s| unsafe { lt_volume(s.0) })
    }

    /// Triangulates a body with the given chordal deflection in mm.
    pub fn mesh(&self, body: &str, deflection: f64) -> Option<Result<Mesh, String>> {
        let s = self.state.bodies.get(body)?;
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

    /// Writes the named bodies to one STEP file (AP214, mm).
    pub fn write_step(&self, bodies: &[&str], path: &str) -> Result<(), String> {
        let hs = bodies
            .iter()
            .map(|b| self.state.body(b).map(|s| s.0.cast_const()))
            .collect::<Result<Vec<_>, _>>()?;
        let c = cstr(path)?;
        if unsafe { lt_write_step(hs.as_ptr(), hs.len() as i32, c.as_ptr()) } < 0 {
            return Err(last_error());
        }
        Ok(())
    }
}

impl State {
    /// Applies `copy(tool, k)` for k in 1..count of every listed feature's tool to `body`.
    fn repeat(
        &mut self,
        body: &str,
        features: &[String],
        count: u32,
        copy: impl Fn(&Shape, u32) -> Result<Shape, String>,
    ) -> Result<(), String> {
        let mut copies = Vec::new();
        for f in features {
            let (tool, op) = self.tools.get(f).ok_or(format!(
                "{f} is not an extrude or revolve, so it cannot be repeated"
            ))?;
            let op = if *op == BoolOp::New {
                BoolOp::Fuse
            } else {
                *op
            };
            for k in 1..count {
                copies.push((copy(tool, k)?, op));
            }
        }
        for (s, op) in copies {
            self.place(body, s, op)?;
        }
        Ok(())
    }

    fn body(&self, name: &str) -> Result<&Shape, String> {
        self.bodies
            .get(name)
            .ok_or_else(|| format!("uses missing body {name}"))
    }

    fn keep(&mut self, feature: &str, s: &Shape, op: BoolOp) -> Result<(), String> {
        let copy = wrap(unsafe { lt_clone(s.0) })?;
        self.tools.insert(feature.to_string(), (copy, op));
        Ok(())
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

    /// Fillet (kind 1) or chamfer (kind 2) of the referenced edges of `body`.
    fn round(&mut self, body: &str, edges: &[TopoRef], kind: i32, v: f64) -> Result<(), String> {
        let keys = edges
            .iter()
            .map(|r| edge_key(r).and_then(|k| cstr(&k)))
            .collect::<Result<Vec<_>, _>>()?;
        let ptrs: Vec<*const c_char> = keys.iter().map(|k| k.as_ptr()).collect();
        let cents: Vec<f64> = edges
            .iter()
            .flat_map(|r| r.centroid.unwrap_or([f64::NAN; 3]))
            .collect();
        let s = wrap(unsafe {
            lt_round(
                self.body(body)?.0,
                kind,
                v,
                ptrs.len() as i32,
                ptrs.as_ptr(),
                cents.as_ptr(),
            )
        })?;
        self.bodies.insert(body.to_string(), s);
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
                let (mut lens, mut kinds, mut data, mut curves) =
                    (Vec::new(), Vec::new(), Vec::new(), Vec::new());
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
                        curves.push(match *s {
                            Seg::Line { curve, .. }
                            | Seg::Arc { curve, .. }
                            | Seg::Circle { curve, .. } => curve as i32,
                        });
                    }
                }
                let p = wrap(unsafe {
                    lt_profile(
                        f.as_ptr(),
                        lens.len() as i32,
                        lens.as_ptr(),
                        kinds.as_ptr(),
                        data.as_ptr(),
                        curves.as_ptr(),
                    )
                })?;
                self.profiles.insert(feature.clone(), p);
                Ok(())
            }
            Op::Extrude {
                feature,
                profile,
                distance,
                symmetric,
                op,
                body,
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
                let name = cstr(feature)?;
                let s = wrap(unsafe { lt_extrude(p.0, d0, d1, name.as_ptr()) })?;
                self.keep(feature, &s, *op)?;
                self.place(body, s, *op)
            }
            Op::Revolve {
                feature,
                profile,
                origin,
                axis,
                angle,
                op,
                body,
            } => {
                let p = self
                    .profiles
                    .get(profile)
                    .ok_or(format!("uses missing profile {profile}"))?;
                let name = cstr(feature)?;
                let s = wrap(unsafe {
                    lt_revolve(p.0, origin.as_ptr(), axis.as_ptr(), *angle, name.as_ptr())
                })?;
                self.keep(feature, &s, *op)?;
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
            Op::LinearPattern {
                body,
                features,
                step,
                count,
                ..
            } => self.repeat(body, features, *count, |t, k| {
                moved(t, 1, &step.map(|x| x * k as f64))
            }),
            Op::CircularPattern {
                body,
                features,
                origin,
                axis,
                step,
                count,
                ..
            } => self.repeat(body, features, *count, |t, k| {
                moved(
                    t,
                    2,
                    &[origin.as_slice(), axis, &[step * k as f64]].concat(),
                )
            }),
            Op::Mirror {
                body,
                features,
                frame,
                ..
            } => self.repeat(body, features, 2, |t, _| {
                moved(t, 3, &[frame.origin, frame.normal()].concat())
            }),
            // The path is used as given: callers resolve it against the project folder.
            Op::ImportStep { feature, path } => {
                let c = cstr(path)?;
                let s = wrap(unsafe { lt_read_step(c.as_ptr()) })
                    .map_err(|e| format!("{path}: {e}"))?;
                self.bodies.insert(feature.clone(), s);
                Ok(())
            }
            Op::Fillet {
                body,
                edges,
                radius,
                ..
            } => self.round(body, edges, 1, *radius),
            Op::Chamfer {
                body,
                edges,
                distance,
                ..
            } => self.round(body, edges, 2, *distance),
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
