//! Feature timeline and regeneration planning (§6.2): parameters drive sketch
//! dimensions and feature extents; `regen_plan` turns the features from a dirty
//! one up to the rollback marker into an `OpProgram` for the geometry executor.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::params::{ParamTable, Value, eval_with};
use crate::sketch::{Constraint, Curve, Sketch};

pub type Vec3 = [f64; 3];

/// A sketch plane: the principal planes, or a datum plane feature by id.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaneRef {
    Xy,
    Xz,
    Yz,
    Datum(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoolOp {
    /// A new body.
    New,
    /// Added to the current body.
    Fuse,
    /// Removed from the current body.
    Cut,
}

/// Which part of a feature's result an edge or face came from (§6.2 naming).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Generator {
    /// The lateral face, or an edge along it, swept from a sketch curve.
    Lateral { curve: usize },
    /// An edge on the start or end cap, from a sketch curve.
    CapEdge { curve: usize, end: bool },
    /// The start or end cap face.
    Cap { end: bool },
}

/// A persistent reference to a face or edge: the feature that made it, how, and a
/// geometric fingerprint to tell apart several candidates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TopoRef {
    pub feature: String,
    pub generator: Generator,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub centroid: Option<Vec3>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FeatureKind {
    Sketch {
        plane: PlaneRef,
        sketch: Sketch,
        /// Constraint index → expression for its value (distance, radius, angle).
        #[serde(default, deserialize_with = "usize_keys")]
        dims: BTreeMap<usize, String>,
    },
    Extrude {
        profile: String,
        distance: String,
        #[serde(default)]
        symmetric: bool,
        op: BoolOp,
    },
    /// Revolves a sketch's profile about one of its construction lines.
    Revolve {
        profile: String,
        axis: usize,
        angle: String,
        op: BoolOp,
    },
    Fillet {
        edges: Vec<TopoRef>,
        radius: String,
    },
    Chamfer {
        edges: Vec<TopoRef>,
        distance: String,
    },
    LinearPattern {
        features: Vec<String>,
        dir: Vec3,
        count: u32,
        spacing: String,
    },
    CircularPattern {
        features: Vec<String>,
        origin: Vec3,
        axis: Vec3,
        count: u32,
        angle: String,
    },
    Mirror {
        features: Vec<String>,
        plane: PlaneRef,
    },
    /// Combines the bodies made by `tools` into `target`'s body.
    Boolean {
        target: String,
        tools: Vec<String>,
        op: BoolOp,
    },
    DatumPlane {
        base: PlaneRef,
        offset: String,
    },
    /// A STEP file from the project folder as a new body.
    Import {
        path: String,
    },
}

/// JSON object keys are text, and inside `Feature`'s flattened kind serde no longer
/// reads them as numbers: parse them here.
fn usize_keys<'de, D: serde::Deserializer<'de>>(d: D) -> Result<BTreeMap<usize, String>, D::Error> {
    BTreeMap::<String, String>::deserialize(d)?
        .into_iter()
        .map(|(k, v)| k.parse().map(|k| (k, v)).map_err(serde::de::Error::custom))
        .collect()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Feature {
    pub id: String,
    #[serde(flatten)]
    pub kind: FeatureKind,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Timeline {
    #[serde(default)]
    pub params: ParamTable,
    pub features: Vec<Feature>,
    /// Features from this index on are suppressed (document state, not undo).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollback: Option<usize>,
}

/// A plane in space: sketch (u, v) maps to `origin + u·x + v·y`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub origin: Vec3,
    pub x: Vec3,
    pub y: Vec3,
}

impl Frame {
    pub fn normal(&self) -> Vec3 {
        let (a, b) = (self.x, self.y);
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    }
    pub fn point(&self, p: [f64; 2]) -> Vec3 {
        std::array::from_fn(|i| self.origin[i] + p[0] * self.x[i] + p[1] * self.y[i])
    }
}

/// One edge of a closed profile loop, in sketch coordinates, in loop order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Seg {
    Line {
        curve: usize,
        from: [f64; 2],
        to: [f64; 2],
    },
    Arc {
        curve: usize,
        center: [f64; 2],
        from: [f64; 2],
        to: [f64; 2],
        ccw: bool,
    },
    Circle {
        curve: usize,
        center: [f64; 2],
        r: f64,
    },
}

/// The kernel op IR: everything resolved to numbers in mm and rad, so the
/// executor needs no parameters, solver or plane lookup. Bodies are named by the
/// feature that created them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Op {
    Profile {
        feature: String,
        frame: Frame,
        loops: Vec<Vec<Seg>>,
    },
    Extrude {
        feature: String,
        profile: String,
        distance: f64,
        symmetric: bool,
        op: BoolOp,
        body: String,
    },
    Revolve {
        feature: String,
        profile: String,
        origin: Vec3,
        axis: Vec3,
        angle: f64,
        op: BoolOp,
        body: String,
    },
    Fillet {
        feature: String,
        body: String,
        edges: Vec<TopoRef>,
        radius: f64,
    },
    Chamfer {
        feature: String,
        body: String,
        edges: Vec<TopoRef>,
        distance: f64,
    },
    LinearPattern {
        feature: String,
        body: String,
        features: Vec<String>,
        step: Vec3,
        count: u32,
    },
    CircularPattern {
        feature: String,
        body: String,
        features: Vec<String>,
        origin: Vec3,
        axis: Vec3,
        step: f64,
        count: u32,
    },
    Mirror {
        feature: String,
        body: String,
        features: Vec<String>,
        frame: Frame,
    },
    Boolean {
        feature: String,
        body: String,
        tools: Vec<String>,
        op: BoolOp,
    },
    ImportStep {
        feature: String,
        path: String,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct OpProgram {
    pub ops: Vec<Op>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FeatureError {
    pub feature: String,
    pub message: String,
}

impl Timeline {
    /// Ops for features `from..rollback`. Earlier features are walked too (their
    /// bodies, planes and profiles are needed) but emit nothing: the executor holds
    /// their shapes. Errors are collected per feature; later features that use a
    /// failed one report it instead of guessing.
    /// shortcut: the IR is serde data (JSON in tests), not yet postcard bytes;
    /// fix the wire format with the OCCT executor.
    pub fn regen_plan(&self, from: usize) -> Result<OpProgram, Vec<FeatureError>> {
        let (values, perrs) = self.params.eval();
        let mut errors: Vec<FeatureError> = perrs
            .iter()
            .map(|(n, e)| FeatureError {
                feature: format!("param:{n}"),
                message: format!("{e:?}"),
            })
            .collect();
        let end = self
            .rollback
            .unwrap_or(self.features.len())
            .min(self.features.len());
        let mut ops = Vec::new();
        let mut known: BTreeMap<&str, Known> = BTreeMap::new();
        let mut body: Option<String> = None;
        for (i, f) in self.features[..end].iter().enumerate() {
            if known.contains_key(f.id.as_str()) {
                errors.push(FeatureError {
                    feature: f.id.clone(),
                    message: "duplicate feature id".into(),
                });
                continue;
            }
            match self.plan(f, &values, &known, &mut body) {
                Ok((k, op)) => {
                    if i >= from
                        && let Some(op) = op
                    {
                        ops.push(op);
                    }
                    known.insert(&f.id, k);
                }
                Err(message) => {
                    errors.push(FeatureError {
                        feature: f.id.clone(),
                        message,
                    });
                    known.insert(&f.id, Known::Failed);
                }
            }
        }
        if errors.is_empty() {
            Ok(OpProgram { ops })
        } else {
            Err(errors)
        }
    }

    fn plan(
        &self,
        f: &Feature,
        values: &BTreeMap<String, Value>,
        known: &BTreeMap<&str, Known>,
        body: &mut Option<String>,
    ) -> Result<(Known, Option<Op>), String> {
        let len = |e: &str| dim(e, values, 1, 0);
        let ang = |e: &str| dim(e, values, 0, 1);
        let id = f.id.clone();
        let mut target = |op: BoolOp| -> Result<String, String> {
            match (op, body.clone()) {
                (BoolOp::New, _) => {
                    *body = Some(id.clone());
                    Ok(id.clone())
                }
                (_, Some(b)) => Ok(b),
                (_, None) => Err("no body to fuse into or cut from".into()),
            }
        };
        let current = |body: &Option<String>| body.clone().ok_or_else(|| "no body yet".to_string());
        Ok(match &f.kind {
            FeatureKind::Sketch {
                plane,
                sketch,
                dims,
            } => {
                let frame = frame(plane, known)?;
                let mut s = sketch.clone();
                for (&ci, expr) in dims {
                    let c = s
                        .constraints
                        .get_mut(ci)
                        .ok_or(format!("dimension on missing constraint {ci}"))?;
                    match c {
                        Constraint::Distance { d, .. } => *d = len(expr)?,
                        Constraint::Radius { r, .. } => *r = len(expr)?,
                        Constraint::Angle { a, .. } => *a = ang(expr)?,
                        _ => return Err(format!("constraint {ci} has no value to drive")),
                    }
                }
                let r = s.solve();
                if !r.conflicting.is_empty() {
                    return Err(format!("conflicting constraints {:?}", r.conflicting));
                }
                if !r.converged {
                    return Err("sketch did not converge".into());
                }
                let loops = profile(&s)?;
                (
                    Known::Sketch(frame, s),
                    Some(Op::Profile {
                        feature: id,
                        frame,
                        loops,
                    }),
                )
            }
            FeatureKind::Extrude {
                profile,
                distance,
                symmetric,
                op,
            } => {
                need_sketch(profile, known)?;
                let distance = len(distance)?;
                if distance == 0.0 {
                    return Err("zero extrude distance".into());
                }
                let body = target(*op)?;
                (
                    Known::Body,
                    Some(Op::Extrude {
                        feature: id,
                        profile: profile.clone(),
                        distance,
                        symmetric: *symmetric,
                        op: *op,
                        body,
                    }),
                )
            }
            FeatureKind::Revolve {
                profile,
                axis,
                angle,
                op,
            } => {
                let (fr, s) = need_sketch(profile, known)?;
                let Some(Curve::Line { a, b }) = s.curves.get(*axis) else {
                    return Err(format!("axis {axis} is not a line of {profile}"));
                };
                if !s.construction.contains(axis) {
                    return Err(format!("axis {axis} must be a construction line"));
                }
                let (p, q) = (fr.point(s.points[*a]), fr.point(s.points[*b]));
                let angle = ang(angle)?;
                let body = target(*op)?;
                (
                    Known::Body,
                    Some(Op::Revolve {
                        feature: id,
                        profile: profile.clone(),
                        origin: p,
                        axis: std::array::from_fn(|i| q[i] - p[i]),
                        angle,
                        op: *op,
                        body,
                    }),
                )
            }
            FeatureKind::Fillet { edges, radius } => {
                need_refs(edges, known)?;
                (
                    Known::Body,
                    Some(Op::Fillet {
                        feature: id,
                        body: current(body)?,
                        edges: edges.clone(),
                        radius: positive(len(radius)?)?,
                    }),
                )
            }
            FeatureKind::Chamfer { edges, distance } => {
                need_refs(edges, known)?;
                (
                    Known::Body,
                    Some(Op::Chamfer {
                        feature: id,
                        body: current(body)?,
                        edges: edges.clone(),
                        distance: positive(len(distance)?)?,
                    }),
                )
            }
            FeatureKind::LinearPattern {
                features,
                dir,
                count,
                spacing,
            } => {
                need_bodies(features, known)?;
                let n = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
                if n == 0.0 || *count < 2 {
                    return Err("pattern needs a direction and a count of at least 2".into());
                }
                let s = len(spacing)?;
                let step = std::array::from_fn(|i| dir[i] / n * s);
                (
                    Known::Body,
                    Some(Op::LinearPattern {
                        feature: id,
                        body: current(body)?,
                        features: features.clone(),
                        step,
                        count: *count,
                    }),
                )
            }
            FeatureKind::CircularPattern {
                features,
                origin,
                axis,
                count,
                angle,
            } => {
                need_bodies(features, known)?;
                if *axis == [0.0; 3] || *count < 2 {
                    return Err("pattern needs an axis and a count of at least 2".into());
                }
                // The angle is the total sweep; a full turn leaves no copy on the first.
                let total = ang(angle)?;
                let full = (total.abs() - std::f64::consts::TAU).abs() < 1e-9;
                let step = total
                    / if full {
                        *count as f64
                    } else {
                        (*count - 1) as f64
                    };
                (
                    Known::Body,
                    Some(Op::CircularPattern {
                        feature: id,
                        body: current(body)?,
                        features: features.clone(),
                        origin: *origin,
                        axis: *axis,
                        step,
                        count: *count,
                    }),
                )
            }
            FeatureKind::Mirror { features, plane } => {
                need_bodies(features, known)?;
                (
                    Known::Body,
                    Some(Op::Mirror {
                        feature: id,
                        body: current(body)?,
                        features: features.clone(),
                        frame: frame(plane, known)?,
                    }),
                )
            }
            FeatureKind::Boolean {
                target: t,
                tools,
                op,
            } => {
                need_bodies(std::slice::from_ref(t), known)?;
                need_bodies(tools, known)?;
                if *op == BoolOp::New || tools.is_empty() {
                    return Err("boolean needs fuse or cut and at least one tool".into());
                }
                *body = Some(t.clone());
                (
                    Known::Body,
                    Some(Op::Boolean {
                        feature: id,
                        body: t.clone(),
                        tools: tools.clone(),
                        op: *op,
                    }),
                )
            }
            FeatureKind::DatumPlane { base, offset } => {
                let b = frame(base, known)?;
                let (d, n) = (len(offset)?, b.normal());
                (
                    Known::Plane(Frame {
                        origin: std::array::from_fn(|i| b.origin[i] + d * n[i]),
                        ..b
                    }),
                    None,
                )
            }
            FeatureKind::Import { path } => {
                *body = Some(id.clone());
                (
                    Known::Body,
                    Some(Op::ImportStep {
                        feature: id,
                        path: path.clone(),
                    }),
                )
            }
        })
    }
}

/// What earlier features left for later ones to refer to.
enum Known {
    Sketch(Frame, Sketch),
    Plane(Frame),
    Body,
    Failed,
}

fn dim(expr: &str, values: &BTreeMap<String, Value>, len: i8, ang: i8) -> Result<f64, String> {
    let v = eval_with(expr, values).map_err(|e| format!("{expr}: {e:?}"))?;
    if (v.len, v.ang) != (len, ang) {
        return Err(format!(
            "{expr}: expected {}",
            if len == 1 { "a length" } else { "an angle" }
        ));
    }
    Ok(v.v)
}

fn positive(v: f64) -> Result<f64, String> {
    if v > 0.0 {
        Ok(v)
    } else {
        Err("must be positive".into())
    }
}

fn frame(plane: &PlaneRef, known: &BTreeMap<&str, Known>) -> Result<Frame, String> {
    let (x, y, z) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let at = |x, y| Frame {
        origin: [0.0; 3],
        x,
        y,
    };
    Ok(match plane {
        PlaneRef::Xy => at(x, y),
        PlaneRef::Xz => at(x, z),
        PlaneRef::Yz => at(y, z),
        PlaneRef::Datum(id) => match known.get(id.as_str()) {
            Some(Known::Plane(f)) => *f,
            Some(Known::Failed) => return Err(format!("uses failed feature {id}")),
            _ => return Err(format!("{id} is not an earlier datum plane")),
        },
    })
}

fn need_sketch<'a>(
    id: &str,
    known: &'a BTreeMap<&str, Known>,
) -> Result<(&'a Frame, &'a Sketch), String> {
    match known.get(id) {
        Some(Known::Sketch(f, s)) => Ok((f, s)),
        Some(Known::Failed) => Err(format!("uses failed feature {id}")),
        _ => Err(format!("{id} is not an earlier sketch")),
    }
}

fn need_bodies(ids: &[String], known: &BTreeMap<&str, Known>) -> Result<(), String> {
    for id in ids {
        match known.get(id.as_str()) {
            Some(Known::Body) => {}
            Some(Known::Failed) => return Err(format!("uses failed feature {id}")),
            _ => return Err(format!("{id} is not an earlier solid feature")),
        }
    }
    Ok(())
}

fn need_refs(edges: &[TopoRef], known: &BTreeMap<&str, Known>) -> Result<(), String> {
    if edges.is_empty() {
        return Err("no edges selected".into());
    }
    need_bodies(
        &edges.iter().map(|e| e.feature.clone()).collect::<Vec<_>>(),
        known,
    )
}

/// Closed loops from the solved sketch's non-construction curves. Endpoints join
/// when they are the same point or tied by a coincident constraint; each joint
/// must have exactly two curve ends.
fn profile(s: &Sketch) -> Result<Vec<Vec<Seg>>, String> {
    let mut root: Vec<usize> = (0..s.points.len()).collect();
    fn find(root: &mut [usize], mut p: usize) -> usize {
        while root[p] != p {
            root[p] = root[root[p]];
            p = root[p];
        }
        p
    }
    for c in &s.constraints {
        if let Constraint::Coincident { p, q } = *c {
            let (a, b) = (find(&mut root, p), find(&mut root, q));
            root[a.max(b)] = a.min(b);
        }
    }
    let mut loops = Vec::new();
    // (curve, start joint, end joint) for open curves.
    let mut ends: Vec<(usize, usize, usize)> = Vec::new();
    for (ci, c) in s
        .curves
        .iter()
        .enumerate()
        .filter(|(ci, _)| !s.construction.contains(ci))
    {
        match *c {
            Curve::Circle { center, r } => loops.push(vec![Seg::Circle {
                curve: ci,
                center: s.points[center],
                r,
            }]),
            Curve::Line { a, b } | Curve::Arc { a, b, .. } => {
                ends.push((ci, find(&mut root, a), find(&mut root, b)))
            }
        }
    }
    let mut degree: BTreeMap<usize, usize> = BTreeMap::new();
    for &(_, a, b) in &ends {
        *degree.entry(a).or_default() += 1;
        *degree.entry(b).or_default() += 1;
    }
    if let Some((p, d)) = degree.iter().find(|(_, d)| **d != 2) {
        return Err(format!(
            "profile not closed: point {p} joins {d} curve ends"
        ));
    }
    let mut used = vec![false; ends.len()];
    for start in 0..ends.len() {
        if used[start] {
            continue;
        }
        let mut lp = Vec::new();
        let (mut k, mut at) = (start, ends[start].1);
        loop {
            used[k] = true;
            let (ci, a, b) = ends[k];
            let forward = a == at;
            let next = if forward { b } else { a };
            lp.push(match s.curves[ci] {
                Curve::Line { a, b } => {
                    let (f, t) = if forward { (a, b) } else { (b, a) };
                    Seg::Line {
                        curve: ci,
                        from: s.points[f],
                        to: s.points[t],
                    }
                }
                Curve::Arc { center, a, b } => {
                    let (f, t) = if forward { (a, b) } else { (b, a) };
                    Seg::Arc {
                        curve: ci,
                        center: s.points[center],
                        from: s.points[f],
                        to: s.points[t],
                        ccw: forward,
                    }
                }
                Curve::Circle { .. } => unreachable!(),
            });
            at = next;
            match (0..ends.len()).find(|&j| !used[j] && (ends[j].1 == at || ends[j].2 == at)) {
                Some(j) => k = j,
                None => break,
            }
        }
        loops.push(lp);
    }
    if loops.is_empty() {
        return Err("sketch has no profile".into());
    }
    Ok(loops)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sketch::Constraint::*;

    /// A rectangle on XY with width/height driven by parameters, plus a
    /// construction line on the y axis for revolves.
    fn rect_sketch() -> FeatureKind {
        let sketch = Sketch {
            points: vec![
                [0.0, 0.0],
                [9.0, 0.5],
                [10.0, 6.0],
                [0.4, 5.0],
                [0.0, -10.0],
                [0.0, 10.0],
            ],
            curves: vec![
                Curve::Line { a: 0, b: 1 },
                Curve::Line { a: 1, b: 2 },
                Curve::Line { a: 2, b: 3 },
                Curve::Line { a: 3, b: 0 },
                Curve::Line { a: 4, b: 5 },
            ],
            constraints: vec![
                Fix {
                    p: 0,
                    x: 5.0,
                    y: 0.0,
                },
                Horizontal { line: 0 },
                Vertical { line: 1 },
                Horizontal { line: 2 },
                Vertical { line: 3 },
                Distance { p: 0, q: 1, d: 1.0 },
                Distance { p: 1, q: 2, d: 1.0 },
                Fix {
                    p: 4,
                    x: 0.0,
                    y: 0.0,
                },
                Fix {
                    p: 5,
                    x: 0.0,
                    y: 10.0,
                },
            ],
            construction: vec![4],
        };
        FeatureKind::Sketch {
            plane: PlaneRef::Xy,
            sketch,
            dims: BTreeMap::from([(5, "width".into()), (6, "height".into())]),
        }
    }

    fn feature(id: &str, kind: FeatureKind) -> Feature {
        Feature {
            id: id.into(),
            kind,
        }
    }

    fn timeline() -> Timeline {
        let mut t = Timeline::default();
        t.params.set("width", "40 mm");
        t.params.set("height", "width / 2");
        t.params.set("depth", "1 cm");
        t.features = vec![
            feature("s1", rect_sketch()),
            feature(
                "pad",
                FeatureKind::Extrude {
                    profile: "s1".into(),
                    distance: "depth".into(),
                    symmetric: false,
                    op: BoolOp::New,
                },
            ),
            feature(
                "round",
                FeatureKind::Fillet {
                    edges: vec![TopoRef {
                        feature: "pad".into(),
                        generator: Generator::Lateral { curve: 1 },
                        centroid: None,
                    }],
                    radius: "2 mm".into(),
                },
            ),
        ];
        t
    }

    #[test]
    fn parameters_drive_the_sketch_and_the_extrude() {
        let p = timeline().regen_plan(0).unwrap();
        assert_eq!(p.ops.len(), 3);
        let Op::Profile { loops, frame, .. } = &p.ops[0] else {
            panic!()
        };
        assert_eq!(frame.normal(), [0.0, 0.0, 1.0]);
        assert_eq!(loops.len(), 1);
        assert_eq!(loops[0].len(), 4); // the construction line is not in the profile
        let corners: Vec<[f64; 2]> = loops[0]
            .iter()
            .map(|s| {
                if let Seg::Line { from, .. } = s {
                    [from[0].round(), from[1].round()]
                } else {
                    panic!()
                }
            })
            .collect();
        assert_eq!(
            corners,
            vec![[5.0, 0.0], [45.0, 0.0], [45.0, 20.0], [5.0, 20.0]]
        );
        assert_eq!(
            p.ops[1],
            Op::Extrude {
                feature: "pad".into(),
                profile: "s1".into(),
                distance: 10.0,
                symmetric: false,
                op: BoolOp::New,
                body: "pad".into()
            }
        );
        let Op::Fillet { body, radius, .. } = &p.ops[2] else {
            panic!()
        };
        assert_eq!((body.as_str(), *radius), ("pad", 2.0));
    }

    #[test]
    fn plan_from_a_dirty_feature_and_rollback() {
        let mut t = timeline();
        let p = t.regen_plan(1).unwrap();
        assert!(matches!(p.ops[0], Op::Extrude { .. }) && p.ops.len() == 2);
        t.rollback = Some(2);
        assert_eq!(t.regen_plan(0).unwrap().ops.len(), 2);
        // Rolled back past the fillet, so its bad radius does not matter.
        let FeatureKind::Fillet { radius, .. } = &mut t.features[2].kind else {
            panic!()
        };
        *radius = "-1 mm".into();
        assert!(t.regen_plan(0).is_ok());
        t.rollback = None;
        assert_eq!(t.regen_plan(0).unwrap_err()[0].message, "must be positive");
    }

    #[test]
    fn errors_name_their_feature_and_dependents() {
        let mut t = timeline();
        t.params.set("depth", "5 deg");
        let e = t.regen_plan(0).unwrap_err();
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].feature, "pad");
        assert_eq!(e[1].message, "uses failed feature pad");
        assert!(e[0].message.contains("expected a length"));

        let mut t = timeline();
        t.params.set("height", "width * 3"); // the sketch still solves; break it instead
        let FeatureKind::Sketch { sketch, .. } = &mut t.features[0].kind else {
            panic!()
        };
        sketch.constraints.push(Distance { p: 2, q: 3, d: 7.0 });
        let e = t.regen_plan(0).unwrap_err();
        assert_eq!(e[0].feature, "s1");
        assert!(e[0].message.contains("conflicting"), "{e:?}");
        assert_eq!(
            e[1],
            FeatureError {
                feature: "pad".into(),
                message: "uses failed feature s1".into()
            }
        );
        assert_eq!(e[2].message, "uses failed feature pad");
    }

    #[test]
    fn open_profiles_and_missing_bodies_are_errors() {
        let mut t = timeline();
        let FeatureKind::Sketch { sketch, .. } = &mut t.features[0].kind else {
            panic!()
        };
        sketch.construction = vec![3, 4]; // the left edge no longer closes the profile
        let e = t.regen_plan(0).unwrap_err();
        assert!(e[0].message.starts_with("profile not closed"), "{e:?}");

        let mut t = timeline();
        let FeatureKind::Extrude { op, .. } = &mut t.features[1].kind else {
            panic!()
        };
        *op = BoolOp::Cut;
        assert_eq!(
            t.regen_plan(0).unwrap_err()[0].message,
            "no body to fuse into or cut from"
        );
    }

    #[test]
    fn revolve_datum_pattern_and_mirror_resolve_to_numbers() {
        let mut t = timeline();
        t.features.truncate(1);
        t.features.extend([
            feature(
                "rev",
                FeatureKind::Revolve {
                    profile: "s1".into(),
                    axis: 4,
                    angle: "360 deg".into(),
                    op: BoolOp::New,
                },
            ),
            feature(
                "top",
                FeatureKind::DatumPlane {
                    base: PlaneRef::Xy,
                    offset: "30 mm".into(),
                },
            ),
            feature(
                "ring",
                FeatureKind::CircularPattern {
                    features: vec!["rev".into()],
                    origin: [0.0; 3],
                    axis: [0.0, 0.0, 1.0],
                    count: 4,
                    angle: "360 deg".into(),
                },
            ),
            feature(
                "row",
                FeatureKind::LinearPattern {
                    features: vec!["rev".into()],
                    dir: [2.0, 0.0, 0.0],
                    count: 3,
                    spacing: "15 mm".into(),
                },
            ),
            feature(
                "flip",
                FeatureKind::Mirror {
                    features: vec!["rev".into()],
                    plane: PlaneRef::Datum("top".into()),
                },
            ),
        ]);
        let p = t.regen_plan(1).unwrap();
        assert_eq!(p.ops.len(), 4); // the datum plane emits nothing
        let Op::Revolve {
            origin,
            axis,
            angle,
            ..
        } = &p.ops[0]
        else {
            panic!()
        };
        assert!(
            origin
                .iter()
                .chain(axis)
                .zip([0.0, 0.0, 0.0, 0.0, 10.0, 0.0])
                .all(|(a, b)| (a - b).abs() < 1e-9),
            "{origin:?} {axis:?}"
        );
        assert!((angle - std::f64::consts::TAU).abs() < 1e-12);
        let Op::CircularPattern { step, .. } = &p.ops[1] else {
            panic!()
        };
        assert!((step - std::f64::consts::FRAC_PI_2).abs() < 1e-12); // full turn: 4 copies 90° apart
        let Op::LinearPattern { step, .. } = &p.ops[2] else {
            panic!()
        };
        assert_eq!(*step, [15.0, 0.0, 0.0]);
        let Op::Mirror { frame, .. } = &p.ops[3] else {
            panic!()
        };
        assert_eq!(frame.origin, [0.0, 0.0, 30.0]);

        // A revolve axis must be construction geometry.
        let FeatureKind::Revolve { axis, .. } = &mut t.features[1].kind else {
            panic!()
        };
        *axis = 0;
        assert_eq!(
            t.regen_plan(0).unwrap_err()[0].message,
            "axis 0 must be a construction line"
        );
    }

    #[test]
    fn arcs_join_lines_into_one_loop_and_the_timeline_round_trips() {
        // A slot: two lines and two half-circle arcs sharing endpoints.
        let sketch = Sketch {
            points: vec![
                [0.0, 0.0],
                [20.0, 0.0],
                [20.0, 10.0],
                [0.0, 10.0],
                [20.0, 5.0],
                [0.0, 5.0],
            ],
            curves: vec![
                Curve::Line { a: 0, b: 1 },
                Curve::Arc {
                    center: 4,
                    a: 1,
                    b: 2,
                },
                Curve::Line { a: 2, b: 3 },
                Curve::Arc {
                    center: 5,
                    a: 3,
                    b: 0,
                },
            ],
            constraints: vec![],
            construction: vec![],
        };
        let t = Timeline {
            features: vec![feature(
                "slot",
                FeatureKind::Sketch {
                    plane: PlaneRef::Xz,
                    sketch,
                    dims: BTreeMap::new(),
                },
            )],
            ..Default::default()
        };
        let p = t.regen_plan(0).unwrap();
        let Op::Profile { loops, frame, .. } = &p.ops[0] else {
            panic!()
        };
        assert_eq!(frame.normal(), [0.0, -1.0, 0.0]);
        assert_eq!(loops.len(), 1);
        assert!(matches!(loops[0][1], Seg::Arc { ccw: true, .. }));
        let json = serde_json::to_string(&t).unwrap();
        assert_eq!(serde_json::from_str::<Timeline>(&json).unwrap(), t);
        // Sketch dims are keyed by constraint index, which JSON writes as text.
        let dims = timeline();
        let json = serde_json::to_string(&dims).unwrap();
        assert_eq!(serde_json::from_str::<Timeline>(&json).unwrap(), dims);
        let back: OpProgram = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back, p);
    }
}
