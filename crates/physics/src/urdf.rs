//! URDF import (§6.5): a robot description becomes a 3D bench. Links are bodies, joints are
//! joints, `mimic` is a gear pair. URDF is z up, the bench y up: (x, y, z) → (x, z, −y).
//! shortcut: STL meshes only; add OBJ/COLLADA readers when a robot whose collision meshes
//! come in no other format matters.

use crate::{Axis, BodyDef, GearDef, Inertia, JointDef, JointKind, Mech, Shape, World};
use rapier3d::glamx::{DMat3, DQuat, DVec3, EulerRot};
use roxmltree::{Document, Node};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};

/// An imported robot: its bench, and what the import left out or changed.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Import {
    pub mech: Mech,
    pub notes: Vec<String>,
}

/// Radius (m) of the ball that stands in for a moving link without geometry.
const STAND_IN: f32 = 0.005;

/// A placement in URDF axes.
#[derive(Clone, Copy)]
struct At {
    p: DVec3,
    q: DQuat,
}

impl At {
    fn then(self, o: At) -> At {
        At {
            p: self.p + self.q * o.p,
            q: self.q * o.q,
        }
    }
}

/// Triangles, in URDF axes: points and indices.
type Tris = (Vec<DVec3>, Vec<u32>);

enum Geo {
    /// A primitive, its shape already along the bench's axes.
    Prim(Shape),
    Tris(Tris),
}

/// Rounds away trigonometric noise (1 nm, 1e-9°).
fn tidy(x: f64) -> f32 {
    ((x * 1e9).round() / 1e9) as f32
}

/// URDF axes → bench axes.
fn bench(p: DVec3) -> [f32; 3] {
    [tidy(p.x), tidy(p.z), tidy(-p.y)]
}

fn bench_rot(q: DQuat) -> [f32; 3] {
    let (x, y, z) = DQuat::from_xyzw(q.x, q.z, -q.y, q.w).to_euler(EulerRot::XYZ);
    [x, y, z].map(|a| tidy(a.to_degrees()))
}

fn child<'a, 'b>(n: Node<'a, 'b>, tag: &str) -> Option<Node<'a, 'b>> {
    n.children().find(|c| c.has_tag_name(tag))
}

fn name<'a>(n: Node<'a, '_>) -> Result<&'a str, String> {
    (n.attribute("name")).ok_or_else(|| format!("a <{}> has no name", n.tag_name().name()))
}

/// `N` numbers from attribute `attr`, `default` when it is absent.
fn nums<const N: usize>(
    n: Node,
    attr: &str,
    default: Option<[f64; N]>,
) -> Result<[f64; N], String> {
    let tag = n.tag_name().name();
    let Some(text) = n.attribute(attr) else {
        return default.ok_or_else(|| format!("<{tag}> has no `{attr}`"));
    };
    let v: Option<Vec<f64>> = text
        .split_whitespace()
        .map(|t| t.parse().ok().filter(|x: &f64| x.is_finite()))
        .collect();
    v.and_then(|v| v.try_into().ok())
        .ok_or_else(|| format!("<{tag}> {attr}=\"{text}\": expected {N} number(s)"))
}

fn num(n: Node, attr: &str, default: Option<f64>) -> Result<f64, String> {
    Ok(nums::<1>(n, attr, default.map(|d| [d]))?[0])
}

/// The element's `<origin>`: roll, pitch, yaw turn about the fixed x, y, z axes.
fn origin(n: Node) -> Result<At, String> {
    let Some(o) = child(n, "origin") else {
        return Ok(At {
            p: DVec3::ZERO,
            q: DQuat::IDENTITY,
        });
    };
    let [r, p, y] = nums(o, "rpy", Some([0.0; 3]))?;
    Ok(At {
        p: nums(o, "xyz", Some([0.0; 3]))?.into(),
        q: DQuat::from_rotation_z(y) * DQuat::from_rotation_y(p) * DQuat::from_rotation_x(r),
    })
}

/// Reads an STL, binary or ASCII, sharing the corners its triangles repeat.
pub fn stl(bytes: &[u8]) -> Result<(Vec<[f32; 3]>, Vec<u32>), String> {
    let count = bytes.get(80..84).map_or(0, |b| {
        u32::from_le_bytes(b.try_into().expect("4 bytes")) as usize
    });
    let size = count.saturating_mul(50).saturating_add(84);
    let text = (bytes.len() != size && bytes.trim_ascii_start().starts_with(b"solid"))
        .then(|| std::str::from_utf8(bytes).ok())
        .flatten();
    let corners: Vec<[f32; 3]> = if let Some(text) = text {
        text.lines()
            .filter_map(|l| l.trim().strip_prefix("vertex"))
            .map(|l| {
                let v: Vec<f32> = l.split_whitespace().flat_map(str::parse).collect();
                v.try_into()
                    .map_err(|_| format!("bad STL vertex `{}`", l.trim()))
            })
            .collect::<Result<_, _>>()?
    } else if bytes.len() >= size && count > 0 {
        let f = |b: &[u8]| f32::from_le_bytes(b.try_into().expect("4 bytes"));
        bytes[84..size]
            .chunks(50)
            .flat_map(|t| t[12..48].chunks(12))
            .map(|c| [f(&c[..4]), f(&c[4..8]), f(&c[8..])])
            .collect()
    } else {
        return Err("not an STL file, or cut short".into());
    };
    if corners.is_empty()
        || !corners.len().is_multiple_of(3)
        || corners.iter().flatten().any(|x| !x.is_finite())
    {
        return Err("the STL has no whole, finite triangles".into());
    }
    let mut seen = HashMap::new();
    let mut points = vec![];
    let indices = (corners.iter())
        .map(|c| {
            *seen.entry(c.map(f32::to_bits)).or_insert_with(|| {
                points.push(*c);
                points.len() as u32 - 1
            })
        })
        .collect();
    Ok((points, indices))
}

/// A closed surface of revolution about z: rings of (radius, z) from the bottom pole to the top.
fn turned(rings: &[(f64, f64)]) -> Tris {
    const N: u32 = 24;
    let (mut p, mut t) = (vec![], vec![]);
    for &(r, z) in rings {
        for k in 0..N {
            let a = core::f64::consts::TAU * f64::from(k) / f64::from(N);
            p.push(DVec3::new(r * libm::cos(a), r * libm::sin(a), z));
        }
    }
    for i in 0..rings.len() as u32 - 1 {
        for k in 0..N {
            let (a, b) = (i * N + k, i * N + (k + 1) % N);
            t.extend([a, b, b + N, a, b + N, a + N]);
        }
    }
    (p, t)
}

/// A primitive as triangles, for a link made of several shapes.
fn triangles(s: &Shape) -> Tris {
    match *s {
        // Bench order: x, z, y.
        Shape::Box([x, z, y]) => {
            let h = [x, y, z].map(|d| f64::from(d) / 2.0);
            let p = (0..8)
                .map(|i| {
                    DVec3::from_array(std::array::from_fn(|k| {
                        if i >> k & 1 == 1 { h[k] } else { -h[k] }
                    }))
                })
                .collect();
            let quads = [
                [0, 2, 3, 1],
                [4, 5, 7, 6],
                [0, 1, 5, 4],
                [2, 6, 7, 3],
                [0, 4, 6, 2],
                [1, 3, 7, 5],
            ];
            let t = quads.iter().flat_map(|&[a, b, c, d]| [a, b, c, a, c, d]);
            (p, t.collect())
        }
        Shape::Cylinder { radius, height, .. } => {
            let (r, h) = (f64::from(radius), f64::from(height) / 2.0);
            turned(&[(0.0, -h), (r, -h), (r, h), (0.0, h)])
        }
        Shape::Ball { radius } => {
            let rings: Vec<_> = (0..=12)
                .map(|i| {
                    let a = core::f64::consts::PI * f64::from(i) / 12.0;
                    let r = f64::from(radius);
                    (r * libm::sin(a), -r * libm::cos(a))
                })
                .collect();
            turned(&rings)
        }
        Shape::Mesh { .. } => unreachable!("meshes are triangles already"),
    }
}

/// What mesh files are needed and which were not found.
struct Meshes<'a> {
    read: &'a mut dyn FnMut(&str) -> Option<Vec<u8>>,
    missing: Vec<String>,
}

impl Meshes<'_> {
    /// A link's shapes: its collision ones, else its visual ones.
    fn shapes(&mut self, link: Node) -> Result<Vec<(Geo, At)>, String> {
        let of = |tag: &str| -> Vec<_> {
            (link.children().filter(|c| c.has_tag_name(tag)))
                .filter_map(|c| Some((c, child(c, "geometry")?)))
                .collect()
        };
        let mut found = of("collision");
        if found.is_empty() {
            found = of("visual");
        }
        let mut out = vec![];
        for (n, g) in found {
            let s = (g.children().find(Node::is_element)).ok_or("<geometry> is empty")?;
            let geo = match s.tag_name().name() {
                "box" => {
                    let [x, y, z] = nums(s, "size", None)?;
                    Geo::Prim(Shape::Box([x as f32, z as f32, y as f32]))
                }
                "cylinder" => Geo::Prim(Shape::Cylinder {
                    radius: num(s, "radius", None)? as f32,
                    height: num(s, "length", None)? as f32,
                    axis: Axis::Y,
                }),
                "sphere" => Geo::Prim(Shape::Ball {
                    radius: num(s, "radius", None)? as f32,
                }),
                "mesh" => {
                    let file = s.attribute("filename").ok_or("<mesh> has no `filename`")?;
                    if !file.to_ascii_lowercase().ends_with(".stl") {
                        return Err(format!("{file}: only STL meshes are read; convert it"));
                    }
                    let scale = DVec3::from(nums(s, "scale", Some([1.0; 3]))?);
                    let Some(bytes) = (self.read)(file) else {
                        self.missing.push(file.into());
                        continue;
                    };
                    let (p, mut t) = stl(&bytes).map_err(|e| format!("{file}: {e}"))?;
                    // A mirroring scale turns the triangles inside out.
                    if scale.x * scale.y * scale.z < 0.0 {
                        t.chunks_mut(3).for_each(|t| t.swap(1, 2));
                    }
                    let p = p.iter().map(|p| DVec3::from(p.map(f64::from)) * scale);
                    Geo::Tris((p.collect(), t))
                }
                other => return Err(format!("<{other}> geometry is not supported")),
            };
            out.push((geo, origin(n)?));
        }
        Ok(out)
    }
}

/// One shape for a link and where it sits in the link: a lone primitive as is, anything else
/// as one mesh around its bounding box's centre.
fn one_shape(mut shapes: Vec<(Geo, At)>) -> (Shape, At) {
    if let [(Geo::Prim(_), at)] = shapes[..]
        && let Some((Geo::Prim(s), _)) = shapes.pop()
    {
        return (s, at);
    }
    let (mut points, mut indices) = (vec![], vec![]);
    for (g, at) in shapes {
        let (p, t) = match g {
            Geo::Prim(s) => triangles(&s),
            Geo::Tris(t) => t,
        };
        let base = points.len() as u32;
        points.extend(p.iter().map(|&p| at.p + at.q * p));
        indices.extend(t.iter().map(|i| i + base));
    }
    let lo = points.iter().copied().fold(DVec3::MAX, DVec3::min);
    let hi = points.iter().copied().fold(DVec3::MIN, DVec3::max);
    let mid = (lo + hi) / 2.0;
    let shape = Shape::Mesh {
        positions: points.iter().flat_map(|&p| bench(p - mid)).collect(),
        indices,
    };
    let at = At {
        p: mid,
        q: DQuat::IDENTITY,
    };
    (shape, at)
}

/// A link's mass and, when its tensor is a physical one, its inertia for a body placed `at` in
/// the link.
fn inertial(link: Node, at: At) -> Result<Option<(f32, Option<Inertia>)>, String> {
    let Some(n) = child(link, "inertial") else {
        return Ok(None);
    };
    let mass = child(n, "mass").map_or(Ok(0.0), |m| num(m, "value", None))?;
    if mass <= 0.0 {
        return Ok(None);
    }
    let o = origin(n)?;
    let tensor = child(n, "inertia").map(|i| {
        let a = |k| num(i, k, Some(0.0));
        let (xx, xy, xz) = (a("ixx")?, a("ixy")?, a("ixz")?);
        let (yy, yz, zz) = (a("iyy")?, a("iyz")?, a("izz")?);
        let i = DMat3::from_cols_array(&[xx, xy, xz, xy, yy, yz, xz, yz, zz]);
        // Into the body's axes, then the bench's.
        let axes = DMat3::from_cols(DVec3::X, DVec3::NEG_Z, DVec3::Y);
        let r = axes * DMat3::from_quat(at.q.inverse() * o.q);
        let m = (r * i * r.transpose()).to_cols_array();
        Ok::<_, String>([m[0], m[1], m[2], m[4], m[5], m[8]].map(|x| x as f32))
    });
    let inertia = tensor.transpose()?.map(|kg_m2| Inertia {
        com: bench(at.q.inverse() * (o.p - at.p)),
        kg_m2,
    });
    Ok(Some((mass as f32, inertia.filter(Inertia::is_physical))))
}

/// Imports a URDF; `read` gives the bytes of a mesh named as in the file (`package://…`).
pub fn import(text: &str, read: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> Result<Import, String> {
    let doc = Document::parse(text).map_err(|e| format!("not a URDF: {e}"))?;
    let robot = doc.root_element();
    if !robot.has_tag_name("robot") {
        return Err("not a URDF: its root is not <robot>".into());
    }
    let xacro = |n: Node| (n.tag_name().namespace()).is_some_and(|s| s.contains("xacro"));
    if text.contains("${") || doc.descendants().any(xacro) {
        return Err("this is a xacro template: expand it to a plain URDF first".into());
    }
    let mut links: BTreeMap<&str, Node> = BTreeMap::new();
    let mut root = None;
    for l in robot.children().filter(|n| n.has_tag_name("link")) {
        if links.insert(name(l)?, l).is_some() {
            return Err(format!("two links are named `{}`", name(l)?));
        }
    }
    struct Edge<'a, 'b> {
        id: &'a str,
        node: Node<'a, 'b>,
        parent: &'a str,
        child: &'a str,
    }
    let mut edges: Vec<Edge> = vec![];
    for j in robot.children().filter(|n| n.has_tag_name("joint")) {
        let id = name(j)?;
        let end = |tag: &str| {
            child(j, tag)
                .and_then(|n| n.attribute("link"))
                .filter(|l| links.contains_key(l))
                .ok_or_else(|| format!("joint `{id}`: its {tag} is no link of the robot"))
        };
        let e = Edge {
            id,
            node: j,
            parent: end("parent")?,
            child: end("child")?,
        };
        if edges.iter().any(|o| o.id == id) {
            return Err(format!("two joints are named `{id}`"));
        }
        if edges.iter().any(|o| o.child == e.child) {
            return Err(format!("link `{}` has two parents", e.child));
        }
        edges.push(e);
    }
    for &l in links.keys() {
        if !edges.iter().any(|e| e.child == l)
            && let Some(other) = root.replace(l)
        {
            return Err(format!(
                "links `{other}` and `{l}` both have no parent joint"
            ));
        }
    }
    let root = root.ok_or("the robot has no root link")?;

    let mut mech = Mech {
        gravity: crate::default_gravity(),
        bodies: vec![],
        joints: vec![],
        mounts: vec![],
        gears: vec![],
        drone: None,
    };
    let mut notes = vec![];
    let mut meshes = Meshes {
        read,
        missing: vec![],
    };
    let ball = |id: &str, at: At, fixed: bool| BodyDef {
        id: id.into(),
        shape: Shape::Ball { radius: STAND_IN },
        pos: bench(at.p),
        rot_deg: [0.0; 3],
        mass_kg: crate::default_mass(),
        fixed,
        friction: crate::default_friction(),
        reflectance: crate::default_reflectance(),
        inertia: None,
    };
    // Per link reached: where it is, and the body it rides on (none: the bench itself).
    let zero = At {
        p: DVec3::ZERO,
        q: DQuat::IDENTITY,
    };
    let mut reached: Vec<(&str, At, Option<usize>)> = vec![];
    let mut queue: Vec<(&str, Option<&Edge>, usize)> = vec![(root, None, 0)];
    let mut k = 0;
    while k < queue.len() {
        let (link, via, up) = queue[k];
        k += 1;
        let kind = via.map_or("fixed", |e| e.node.attribute("type").unwrap_or(""));
        let within = |e: String| format!("link `{link}`: {e}");
        let mut at = zero;
        let mut joint = None;
        if let Some(e) = via {
            let on = |m: String| format!("joint `{}`: {m}", e.id);
            at = reached[up].1.then(origin(e.node).map_err(on)?);
            let axis: DVec3 = child(e.node, "axis")
                .map_or(Ok([1.0, 0.0, 0.0]), |a| nums(a, "xyz", None))
                .map_err(on)?
                .into();
            let limits = || -> Result<[f64; 2], String> {
                let l = child(e.node, "limit").ok_or("has no <limit>")?;
                let lim = [num(l, "lower", Some(0.0))?, num(l, "upper", Some(0.0))?];
                (lim[0] <= lim[1])
                    .then_some(lim)
                    .ok_or_else(|| "its lower limit is above the upper".into())
            };
            let (mut limits_deg, mut limits_mm) = (None, None);
            // Bench joints start at 0: where that is out of range, the robot starts at the
            // nearest limit and the travel counts from there.
            let mut start = |[lo, hi]: [f64; 2], unit: &str, scale: f64| {
                let q = 0.0f64.clamp(lo, hi);
                if q != 0.0 {
                    let q = tidy(q * scale);
                    notes.push(format!(
                        "joint `{}` cannot be at 0: it starts at {q} {unit}, its 0 on the bench",
                        e.id
                    ));
                }
                (q, [lo - q, hi - q].map(|x| tidy(x * scale)))
            };
            let kind = match kind {
                "revolute" => {
                    let lim = limits().map_err(on)?;
                    if lim.iter().any(|x| x.abs() >= core::f64::consts::PI) {
                        notes.push(format!(
                            "joint `{}`: limits of ±180° or more are left out, it turns freely",
                            e.id
                        ));
                    } else {
                        let (q, lim) = start(lim, "deg", 1f64.to_degrees());
                        if axis.length() > 0.0 {
                            at.q *= DQuat::from_axis_angle(axis.normalize(), q);
                        }
                        limits_deg = Some(lim);
                    }
                    Some(JointKind::Revolute)
                }
                "continuous" => Some(JointKind::Revolute),
                "prismatic" => {
                    let (q, lim) = start(limits().map_err(on)?, "mm", 1e3);
                    at.p += at.q * axis.normalize_or_zero() * q;
                    limits_mm = Some(lim);
                    Some(JointKind::Prismatic)
                }
                "fixed" => Some(JointKind::Fixed),
                "floating" => None,
                other => return Err(on(format!("type `{other}` is not supported"))),
            };
            joint = kind.map(|kind| JointDef {
                id: e.id.into(),
                kind,
                a: String::new(),
                b: link.into(),
                anchor: bench(at.p),
                axis: if kind == JointKind::Fixed {
                    [0.0; 3]
                } else {
                    bench(at.q * axis)
                },
                limits_deg,
                limits_mm,
                servo: None,
                motor: None,
                zero_deg: crate::default_zero(),
                damping: 0.0,
            });
        }
        let glued = kind == "fixed";
        // A moving joint needs a body to hang from.
        if !glued && joint.is_some() && reached[up].2.is_none() {
            mech.bodies.push(ball(reached[up].0, reached[up].1, true));
            reached[up].2 = Some(mech.bodies.len() - 1);
        }
        let parent = via.and_then(|_| reached[up].2);
        // The root and what is glued to it stand on the bench: their masses do not matter.
        let stands = glued && parent.is_none_or(|p| mech.bodies[p].fixed);
        let node = links[link];
        let missing = meshes.missing.len();
        let shapes = meshes.shapes(node).map_err(within)?;
        let mut body = if !shapes.is_empty() {
            let (shape, local) = one_shape(shapes);
            let mut b = ball(link, at, false);
            let placed = at.then(local);
            (b.shape, b.pos, b.rot_deg) = (shape, bench(placed.p), bench_rot(placed.q));
            match inertial(node, local).map_err(within)? {
                Some((m, i)) => {
                    if i.is_none() && !stands {
                        notes.push(format!(
                            "link `{link}`: no physical inertia tensor, its shape's is used"
                        ));
                    }
                    (b.mass_kg, b.inertia) = (m, i);
                }
                None if stands => {}
                None => notes.push(format!("link `{link}`: no mass, {} kg assumed", b.mass_kg)),
            }
            b
        } else if glued {
            // A frame, not a part: what hangs from it hangs from its parent.
            if missing == meshes.missing.len()
                && let Some((m, _)) = inertial(node, zero).map_err(within)?
            {
                notes.push(format!(
                    "link `{link}`: no geometry, its {m} kg are left out"
                ));
            }
            reached.push((link, at, parent));
            let next = edges.iter().filter(|e| e.parent == link);
            queue.extend(next.map(|e| (e.child, Some(e), k - 1)));
            continue;
        } else {
            let mut b = ball(link, at, false);
            if missing == meshes.missing.len() {
                notes.push(format!(
                    "link `{link}`: no geometry, a {} mm ball stands in",
                    STAND_IN * 1e3
                ));
            }
            if let Some((m, i)) = inertial(
                node,
                At {
                    p: DVec3::ZERO,
                    q: at.q.inverse(),
                },
            )
            .map_err(within)?
            {
                (b.mass_kg, b.inertia) = (m, i);
            }
            b
        };
        body.fixed = stands;
        if let (Some(p), Some(mut j)) = (parent, joint) {
            j.a = mech.bodies[p].id.clone();
            mech.joints.push(j);
        }
        mech.bodies.push(body);
        reached.push((link, at, Some(mech.bodies.len() - 1)));
        let next = edges.iter().filter(|e| e.parent == link);
        queue.extend(next.map(|e| (e.child, Some(e), k - 1)));
    }
    if !meshes.missing.is_empty() {
        meshes.missing.sort();
        meshes.missing.dedup();
        return Err(format!("missing mesh files: {}", meshes.missing.join(", ")));
    }
    if reached.len() < links.len() {
        return Err("the joints make a loop: a URDF is a tree".into());
    }
    if mech.bodies.is_empty() {
        return Err("the robot has no geometry".into());
    }
    if edges
        .iter()
        .any(|e| e.node.attribute("type") == Some("continuous"))
    {
        notes.push(format!(
            "`{}` stands fixed on the bench: for a wheeled robot, set its `fixed` to false",
            mech.bodies[0].id
        ));
    }
    for e in &edges {
        let Some(m) = child(e.node, "mimic") else {
            continue;
        };
        let a = m.attribute("joint").unwrap_or("");
        let ratio =
            num(m, "multiplier", Some(1.0)).map_err(|m| format!("joint `{}`: {m}", e.id))?;
        let hinge =
            |id: &str| (mech.joints.iter()).any(|j| j.id == id && j.kind == JointKind::Revolute);
        if hinge(a) && hinge(e.id) && ratio != 0.0 {
            mech.gears.push(GearDef {
                a: a.into(),
                b: e.id.into(),
                ratio: ratio as f32,
            });
        } else {
            notes.push(format!(
                "joint `{}`: its mimic of `{a}` is left out, only hinges follow each other",
                e.id
            ));
        }
    }
    World::new(&mech)?;
    Ok(Import { mech, notes })
}

/// Imports the one `.urdf` among `files` (path → bytes, a picked set or an unpacked zip). A mesh
/// is the file whose path ends most like its URI, as packages may be unpacked anywhere.
pub fn import_files(files: &BTreeMap<String, Vec<u8>>) -> Result<Import, String> {
    let urdfs: Vec<_> = (files.iter())
        .filter(|(n, _)| n.to_ascii_lowercase().ends_with(".urdf"))
        .collect();
    let [(_, text)] = urdfs[..] else {
        let names: Vec<_> = urdfs.iter().map(|(n, _)| n.as_str()).collect();
        return Err(match names[..] {
            [] => "open a .urdf file with its STL meshes, or a zip of them".into(),
            _ => format!("several robots, open one: {}", names.join(", ")),
        });
    };
    let text = std::str::from_utf8(text).map_err(|_| "the URDF is not UTF-8 text")?;
    import(text, &mut |uri| {
        let shared = |n: &str| {
            (n.rsplit('/').zip(uri.rsplit('/')))
                .take_while(|(a, b)| a == b)
                .count()
        };
        files
            .iter()
            .map(|(n, b)| (shared(n), b))
            .filter(|(s, _)| *s > 0)
            .max_by_key(|(s, _)| *s)
            .map(|(_, b)| b.clone())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn robot(xml: &str) -> Result<Import, String> {
        import(&format!("<robot name=\"r\">{xml}</robot>"), &mut |_| None)
    }

    const LINK: &str = r#"<inertial><mass value="1"/>
        <inertia ixx="1e-3" iyy="1e-3" izz="1e-3"/></inertial>
        <visual><geometry><box size="0.1 0.2 0.3"/></geometry></visual>"#;

    fn pair(joint: &str) -> Result<Import, String> {
        robot(&format!(
            r#"<link name="a">{LINK}</link><link name="b">{LINK}</link>
            <joint name="j" {joint}<parent link="a"/><child link="b"/></joint>"#
        ))
    }

    #[test]
    fn frames_axes_and_mass_go_to_the_bench() {
        let r = robot(
            r#"<link name="a"/><link name="b">
              <inertial><origin xyz="0 0.1 0.2"/><mass value="2"/>
                <inertia ixx="1e-3" iyy="2e-3" izz="2.5e-3" ixy="1e-4"/></inertial>
              <collision><origin xyz="0 0 0.2" rpy="1.5707963267948966 0 0"/>
                <geometry><cylinder radius="0.01" length="0.3"/></geometry></collision></link>
            <joint name="j" type="revolute"><origin xyz="1 2 3" rpy="0 0 1.5707963267948966"/>
              <parent link="a"/><child link="b"/><axis xyz="1 0 0"/>
              <limit lower="-1" upper="0.5" effort="1" velocity="1"/></joint>"#,
        )
        .unwrap();
        // The root has no body: a fixed ball holds the joint.
        let (a, b) = (&r.mech.bodies[0], &r.mech.bodies[1]);
        assert!(a.fixed && !b.fixed && a.id == "a");
        let j = &r.mech.joints[0];
        // (1, 2, 3) z up is (1, 3, −2) y up; the child's x, turned 90° about z, points along +y.
        assert_eq!((j.anchor, j.axis), ([1.0, 3.0, -2.0], [0.0, 0.0, -1.0]));
        let deg = j.limits_deg.unwrap();
        assert!((deg[0] + 57.29578).abs() < 1e-4 && (deg[1] - 28.64789).abs() < 1e-4);
        assert_eq!(b.pos, [1.0, 3.2, -2.0]);
        assert!(matches!(b.shape, Shape::Cylinder { axis: Axis::Y, .. }));
        // The cylinder runs along the child's −y, which is the world's x.
        let along = crate::rotation(b) * crate::Vector::Y;
        assert!(along.x.abs() > 0.9999, "{along}");
        // The mass is 0.1 along the child's y: the world's −x.
        let i = b.inertia.unwrap();
        let com = crate::rotation(b) * crate::v(i.com);
        assert!(
            (com - crate::Vector::new(-0.1, 0.0, 0.0)).length() < 1e-6,
            "{com}"
        );
        // The moment about the joint: ixx plus the mass's 0.1² + 0.2² off the axis.
        let about = crate::inertia_about(b, crate::v(j.anchor), crate::v(j.axis));
        assert!((about - (1e-3 + 2.0 * 0.05)).abs() < 1e-6, "{about}");
    }

    #[test]
    fn a_joint_that_cannot_be_at_zero_starts_at_its_limit() {
        let r = pair(
            r#"type="revolute"><axis xyz="0 -1 0"/>
              <limit lower="0.5" upper="1.5" effort="1" velocity="1"/>"#,
        )
        .unwrap();
        let lim = r.mech.joints[0].limits_deg.unwrap();
        assert!(lim[0] == 0.0 && (lim[1] - 57.29578).abs() < 1e-4, "{lim:?}");
        // Turned 0.5 rad about the bench's z.
        let [x, y, z] = r.mech.bodies[1].rot_deg;
        assert!(x == 0.0 && y == 0.0 && (z - 28.64789).abs() < 1e-4);
        assert!(r.notes[0].contains("starts at 28.6"), "{:?}", r.notes);
        let r = pair(r#"type="prismatic"><limit lower="0.01" upper="0.03"/>"#).unwrap();
        let j = &r.mech.joints[0];
        assert_eq!(j.limits_mm, Some([0.0, 20.0]));
        assert_eq!(r.mech.bodies[1].pos, [0.01, 0.0, 0.0]);
    }

    #[test]
    fn mimic_becomes_a_gear_and_broken_robots_are_refused() {
        let hinge = |id: &str, to: &str, more: &str| {
            format!(
                r#"<link name="{to}">{LINK}</link><joint name="{id}" type="continuous">
                <parent link="a"/><child link="{to}"/>{more}</joint>"#
            )
        };
        let r = robot(&format!(
            r#"<link name="a">{LINK}</link>{}{}"#,
            hinge("l", "b", ""),
            hinge("r", "c", r#"<mimic joint="l" multiplier="-1"/>"#)
        ))
        .unwrap();
        assert_eq!(r.mech.gears[0].ratio, -1.0);
        assert!(
            r.notes.iter().any(|n| n.contains("wheeled")),
            "{:?}",
            r.notes
        );
        for (got, want) in [
            (import("<sdf/>", &mut |_| None), "not a URDF"),
            (pair(r#"type="revolute">"#), "joint `j`: has no <limit>"),
            (pair(r#"type="planar">"#), "`planar` is not supported"),
            (
                pair(r#"type="fixed"><origin xyz="1 2"/>"#),
                "expected 3 number(s)",
            ),
            (pair(r#"type="fixed"><origin xyz="${x} 0 0"/>"#), "xacro"),
            (
                robot(r#"<link name="a"/><link name="b"/>"#),
                "no parent joint",
            ),
            (robot(r#"<link name="a"/>"#), "no geometry"),
            (
                robot(
                    r#"<link name="a"/><link name="b"/><link name="c"/>
                    <joint name="j" type="fixed"><parent link="b"/><child link="c"/></joint>
                    <joint name="k" type="fixed"><parent link="c"/><child link="b"/></joint>"#,
                ),
                "loop",
            ),
            (
                robot(
                    r#"<link name="a"><visual><geometry>
                    <mesh filename="package://p/m.stl"/></geometry></visual></link>"#,
                ),
                "missing mesh files: package://p/m.stl",
            ),
        ] {
            let e = got.unwrap_err();
            assert!(e.contains(want), "{e} / {want}");
        }
    }

    #[test]
    fn stl_reads_text_and_refuses_a_cut_file() {
        let t = "solid s\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\n\
                 vertex 0 1e0 0\nendloop\nendfacet\nendsolid";
        assert_eq!(stl(t.as_bytes()).unwrap().1, [0, 1, 2]);
        let whole = include_bytes!("../../../tests/urdf/demo_arm/meshes/upper.stl");
        assert_eq!(stl(whole).unwrap().0.len(), 8);
        assert!(stl(&whole[..200]).is_err());
        assert!(stl(b"").is_err());
    }

    #[test]
    fn primitives_become_closed_outward_meshes() {
        let r = 0.01;
        for (s, want) in [
            (Shape::Box([0.1, 0.2, 0.3]), 0.006),
            (
                Shape::Cylinder {
                    radius: r,
                    height: 0.1,
                    axis: Axis::Y,
                },
                3.1058e-5,
            ),
            (Shape::Ball { radius: r }, 4.0668e-6),
        ] {
            let (p, t) = triangles(&s);
            let v: f64 = t
                .chunks(3)
                .map(|t| p[t[0] as usize].dot(p[t[1] as usize].cross(p[t[2] as usize])) / 6.0)
                .sum();
            assert!((v / want - 1.0).abs() < 0.01, "{s:?}: {v}");
        }
    }
}
