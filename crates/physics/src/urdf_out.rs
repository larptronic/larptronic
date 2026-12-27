//! URDF export (§6.5), the way back from [`crate::urdf`]: bodies are links, joints are joints and
//! a gear pair is a `mimic`. A link's frame sits at the joint that carries it, along the world's
//! axes in the start pose, so every joint starts at 0. (x, y, z) y up → (x, −z, y) z up.

use crate::urdf::import_files;
use crate::{Axis, BodyDef, JointDef, JointKind, Mech, Shape, Vector, World, rotation, v};
use core::fmt::Write;
use rapier3d::glamx::{DQuat, DVec3, EulerRot};
use rapier3d::math::Rotation;
use serde::Serialize;
use std::collections::BTreeMap;

/// A robot's files (path → text) and what a URDF could not hold.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Export {
    pub files: BTreeMap<String, String>,
    pub notes: Vec<String>,
}

/// Travel (m, each way) written for a slide without limits: a URDF wants some.
const OPEN_SLIDE: f64 = 1.0;

fn round(x: f64) -> f64 {
    let x = (x * 1e9).round() / 1e9;
    // No "-0".
    if x == 0.0 { 0.0 } else { x }
}

fn list(v: [f64; 3]) -> String {
    let [x, y, z] = v.map(round);
    format!("{x} {y} {z}")
}

/// Bench axes → URDF axes.
fn out(p: Vector) -> String {
    let [x, y, z] = [p.x, p.y, p.z].map(f64::from);
    list([x, -z, y])
}

fn origin(p: Vector, q: Rotation) -> String {
    let [x, y, z, w] = [q.x, q.y, q.z, q.w].map(f64::from);
    let turn = DQuat::from_xyzw(x, -z, y, w).normalize();
    let (yaw, pitch, roll) = turn.to_euler(EulerRot::ZYX);
    let rpy = list([roll, pitch, yaw]);
    format!("<origin xyz=\"{}\" rpy=\"{rpy}\"/>", out(p))
}

fn escape(s: &str) -> String {
    let s = s.replace('&', "&amp;").replace('<', "&lt;");
    s.replace('>', "&gt;").replace('"', "&quot;")
}

/// A name that is safe in a path.
fn safe(s: &str) -> String {
    let ok = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    s.chars().map(|c| if ok(c) { c } else { '_' }).collect()
}

/// An ASCII STL in URDF axes.
fn stl(positions: &[f32], indices: &[u32]) -> String {
    let point = |i: u32| {
        let p = &positions[3 * i as usize..][..3];
        // `+ 0.0` writes −0 as 0.
        [p[0] + 0.0, 0.0 - p[2], p[1] + 0.0]
    };
    let mut s = String::from("solid link\n");
    for t in indices.chunks_exact(3) {
        let [a, b, c] = [t[0], t[1], t[2]].map(point);
        let at = |p: [f32; 3]| DVec3::from(p.map(f64::from));
        let n = (at(b) - at(a)).cross(at(c) - at(a)).normalize_or_zero();
        let _ = writeln!(s, "facet normal {} {} {}\nouter loop", n.x, n.y, n.z);
        for [x, y, z] in [a, b, c] {
            let _ = writeln!(s, "vertex {x} {y} {z}");
        }
        s.push_str("endloop\nendfacet\n");
    }
    s.push_str("endsolid link\n");
    s
}

/// A joint of the tree: the body it hangs from, the one it carries, and whether that turns it
/// round (`a` carried by `b`).
struct Edge<'a> {
    joint: &'a JointDef,
    parent: usize,
    child: usize,
    turned: bool,
}

/// The bodies joined to `from`, as a tree.
fn tree<'a>(
    m: &'a Mech,
    index: &dyn Fn(&str) -> usize,
    from: usize,
) -> Result<Vec<Edge<'a>>, String> {
    let mut edges: Vec<Edge> = vec![];
    let mut reached = vec![from];
    let mut k = 0;
    while k < reached.len() {
        let parent = reached[k];
        k += 1;
        for joint in &m.joints {
            let (a, b) = (index(&joint.a), index(&joint.b));
            let turned = b == parent;
            if (a != parent && !turned) || edges.iter().any(|e| std::ptr::eq(e.joint, joint)) {
                continue;
            }
            let child = if turned { a } else { b };
            if reached.contains(&child) {
                let id = &joint.id;
                return Err(format!("joint `{id}` closes a loop: a URDF is a tree"));
            }
            reached.push(child);
            edges.push(Edge {
                joint,
                parent,
                child,
                turned,
            });
        }
    }
    Ok(edges)
}

/// Writes the bench's robot, `name`, as a URDF with its meshes. On a bench with several things
/// on it that is the one with the most joints.
pub fn export(m: &Mech, name: &str) -> Result<Export, String> {
    let world = World::new(m)?;
    let index = |id: &str| m.bodies.iter().position(|b| b.id == id).expect("checked");
    let mut notes = vec![];

    // Each group of joined bodies hangs from its fixed body, else from one nothing carries.
    let carried = |b: &BodyDef| m.joints.iter().any(|j| j.b == b.id);
    let mut order: Vec<usize> = (0..m.bodies.len()).collect();
    order.sort_by_key(|&b| (!m.bodies[b].fixed, carried(&m.bodies[b])));
    let mut seen: Vec<usize> = vec![];
    let mut best: Option<(usize, Vec<Edge>)> = None;
    for b in order {
        if seen.contains(&b) {
            continue;
        }
        let edges = tree(m, &index, b)?;
        seen.push(b);
        seen.extend(edges.iter().map(|e| e.child));
        if best.as_ref().is_none_or(|(_, e)| e.len() < edges.len()) {
            best = Some((b, edges));
        }
    }
    let (root, edges) = best.ok_or("the bench has no bodies")?;
    let links: Vec<usize> = [root]
        .into_iter()
        .chain(edges.iter().map(|e| e.child))
        .collect();
    let left: Vec<&str> = (m.bodies.iter().enumerate())
        .filter(|(i, _)| !links.contains(i))
        .map(|(_, b)| b.id.as_str())
        .collect();
    if !left.is_empty() {
        notes.push(format!(
            "not joined to the robot, left out: {}",
            left.join(", ")
        ));
    }

    let mut files = BTreeMap::new();
    let mut xml = format!(
        "<?xml version=\"1.0\"?>\n<robot name=\"{}\">\n",
        escape(name)
    );
    let stands = m.bodies[root].fixed;
    // The usual way to say that a robot's base is bolted down.
    if stands && !m.bodies.iter().any(|b| b.id == "world") {
        let base = escape(&m.bodies[root].id);
        let _ = writeln!(
            xml,
            "  <link name=\"world\"/>\n  <joint name=\"world_{base}\" type=\"fixed\">\n    \
             <parent link=\"world\"/>\n    <child link=\"{base}\"/>\n  </joint>"
        );
    }
    let mut frames = vec![Vector::ZERO; m.bodies.len()];
    for e in &edges {
        frames[e.child] = v(e.joint.anchor);
    }
    for &i in &links {
        let b = &m.bodies[i];
        let (at, q) = (v(b.pos) - frames[i], rotation(b));
        // The mass the bench simulates, in the body's axes, without what gears add to it.
        let c = &world.w.colliders[world.w.bodies[world.bodies[i]].colliders()[0]];
        let place = c.position_wrt_parent().expect("a body's collider");
        let p = c.mass_properties().transform_by(place);
        let i = p.reconstruct_inertia_matrix().to_cols_array();
        let (xx, xy, xz, yy, yz, zz) = (i[0], i[1], i[2], i[4], i[5], i[8]);
        let _ = writeln!(
            xml,
            "  <link name=\"{}\">\n    <inertial>\n      {}\n      <mass value=\"{}\"/>\n      \
             <inertia ixx=\"{xx}\" ixy=\"{}\" ixz=\"{xy}\" iyy=\"{zz}\" iyz=\"{}\" izz=\"{yy}\"/>\n    \
             </inertial>",
            escape(&b.id),
            origin(at + q * p.local_com, q),
            b.mass_kg,
            0.0 - xz,
            0.0 - yz,
        );
        let mut turn = Rotation::IDENTITY;
        let shape = match &b.shape {
            Shape::Box([x, y, z]) => format!("<box size=\"{x} {z} {y}\"/>"),
            Shape::Cylinder {
                radius,
                height,
                axis,
            } => {
                let along = match axis {
                    Axis::X => Vector::X,
                    Axis::Y => Vector::Y,
                    Axis::Z => Vector::Z,
                };
                turn = Rotation::from_rotation_arc(Vector::Y, along);
                format!("<cylinder radius=\"{radius}\" length=\"{height}\"/>")
            }
            Shape::Ball { radius } => format!("<sphere radius=\"{radius}\"/>"),
            Shape::Mesh { positions, indices } => {
                let mut file = format!("meshes/{}.stl", safe(&b.id));
                if files.contains_key(&file) {
                    file = format!("meshes/{}_{}.stl", safe(&b.id), files.len());
                }
                files.insert(file.clone(), stl(positions, indices));
                format!("<mesh filename=\"{file}\"/>")
            }
        };
        let place = origin(at, q * turn);
        for tag in ["visual", "collision"] {
            let _ = writeln!(
                xml,
                "    <{tag}>\n      {place}\n      <geometry>{shape}</geometry>\n    </{tag}>"
            );
        }
        xml.push_str("  </link>\n");
    }

    let mut guessed = false;
    for e in &edges {
        let (j, id) = (e.joint, escape(&e.joint.id));
        let limits = match j.kind {
            JointKind::Revolute => j.limits_deg.map(|l| l.map(|x| f64::from(x).to_radians())),
            JointKind::Prismatic => Some(j.limits_mm.map_or_else(
                || {
                    notes.push(format!(
                        "joint `{}`: a slide without limits, ±{OPEN_SLIDE} m written",
                        j.id
                    ));
                    [-OPEN_SLIDE, OPEN_SLIDE]
                },
                |l| l.map(|x| f64::from(x) / 1e3),
            )),
            JointKind::Fixed => None,
            JointKind::Ball => {
                return Err(format!("joint `{}`: a URDF has no ball joints", j.id));
            }
        };
        if m.bodies[e.child].fixed && (j.kind != JointKind::Fixed || !stands) {
            return Err(format!(
                "`{}` is fixed to the bench too: a URDF robot stands on one base",
                m.bodies[e.child].id
            ));
        }
        let kind = match j.kind {
            JointKind::Fixed => "fixed",
            JointKind::Prismatic => "prismatic",
            _ if limits.is_some() => "revolute",
            _ => "continuous",
        };
        let _ = writeln!(
            xml,
            "  <joint name=\"{id}\" type=\"{kind}\">\n    <origin xyz=\"{}\"/>\n    \
             <parent link=\"{}\"/>\n    <child link=\"{}\"/>",
            out(frames[e.child] - frames[e.parent]),
            escape(&m.bodies[e.parent].id),
            escape(&m.bodies[e.child].id),
        );
        if j.kind != JointKind::Fixed {
            // Seen from `b`, `a` turns the other way.
            let sign = if e.turned { -1.0 } else { 1.0 };
            let _ = writeln!(
                xml,
                "    <axis xyz=\"{}\"/>",
                out(v(j.axis).normalize() * sign)
            );
        }
        if let Some([lo, hi]) = limits.map(|l| l.map(round)) {
            guessed = true;
            let _ = writeln!(
                xml,
                "    <limit lower=\"{lo}\" upper=\"{hi}\" effort=\"10\" velocity=\"10\"/>"
            );
        }
        if j.damping > 0.0 {
            let _ = writeln!(xml, "    <dynamics damping=\"{}\"/>", j.damping);
        }
        for g in m.gears.iter().filter(|g| g.b == j.id) {
            if edges.iter().any(|o| o.joint.id == g.a) {
                let _ = writeln!(
                    xml,
                    "    <mimic joint=\"{}\" multiplier=\"{}\"/>",
                    escape(&g.a),
                    g.ratio
                );
            }
        }
        xml.push_str("  </joint>\n");
    }
    xml.push_str("</robot>\n");
    if guessed {
        notes
            .push("limits: effort 10 and velocity 10 are placeholders, set your actuators'".into());
    }
    let own = safe(name);
    let own = if own.is_empty() { "robot" } else { &own };
    files.insert(format!("{own}.urdf"), xml);
    // What another tool would refuse, such as two links of one name, shows here.
    let bytes = |(k, s): (&String, &String)| (k.clone(), s.clone().into_bytes());
    import_files(&files.iter().map(bytes).collect()).map_err(|e| format!("cannot export: {e}"))?;
    Ok(Export { files, notes })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn mech(v: &Value) -> Mech {
        serde_json::from_value(v.clone()).unwrap()
    }

    fn back(e: &Export) -> Mech {
        let bytes = e
            .files
            .iter()
            .map(|(k, s)| (k.clone(), s.clone().into_bytes()));
        import_files(&bytes.collect()).unwrap().mech
    }

    /// A base, a turned mesh arm, a slide whose `a` is the far end, and a geared wheel.
    fn arm() -> Value {
        // A wedge off its centre.
        let p = [0, 0, 0, 4, 0, 0, 0, 2, 0, 0, 0, 6].map(|x| f64::from(x) / 100.0);
        json!({"bodies": [
            {"id": "ground", "shape": {"box": [1, 0.02, 1]}, "pos": [0, -0.5, 0], "fixed": true},
            {"id": "base & <1>", "shape": {"box": [0.1, 0.2, 0.3]}, "pos": [0.1, 0.1, 0.2], "fixed": true},
            {"id": "wedge", "shape": {"mesh": {"positions": p, "indices": [0, 2, 1, 0, 1, 3, 0, 3, 2, 1, 2, 3]}},
             "pos": [0.3, 0.4, 0.5], "rot_deg": [20, 30, 40], "mass_kg": 0.3},
            {"id": "wheel", "shape": {"cylinder": {"radius": 0.03, "height": 0.01, "axis": "z"}},
             "pos": [0.1, 0.5, 0.1], "rot_deg": [0, 25, 0], "mass_kg": 0.2},
            {"id": "slider", "shape": {"ball": {"radius": 0.02}}, "pos": [0.6, 0.4, 0.5], "mass_kg": 0.1,
             "inertia": {"com": [0.001, 0.002, 0.003], "kg_m2": [2e-5, 1e-6, 2e-6, 3e-5, 3e-6, 4e-5]}}],
          "joints": [
            {"id": "lift", "a": "base & <1>", "b": "wedge", "anchor": [0.1, 0.3, 0.2], "axis": [1, 2, 3], "limits_deg": [-60, 45]},
            {"id": "spin", "a": "base & <1>", "b": "wheel", "anchor": [0.1, 0.5, 0.1], "axis": [0, 0, 1]},
            {"id": "slide", "kind": "prismatic", "a": "slider", "b": "wedge", "anchor": [0.4, 0.4, 0.5], "axis": [1, 0, 0], "limits_mm": [-5, 30]}],
          "gears": [{"a": "lift", "b": "spin", "ratio": -2}]})
    }

    #[test]
    fn a_robot_moves_the_same_after_a_round_trip() {
        let m = mech(&arm());
        let e = export(&m, "my arm").unwrap();
        assert!(e.files.contains_key("my_arm.urdf") && e.files.contains_key("meshes/wedge.stl"));
        assert!(e.notes[0].ends_with("left out: ground"), "{:?}", e.notes);
        let r = back(&e);
        assert_eq!(r.gears, m.gears);
        let find = |m: &Mech, id: &str| m.bodies.iter().position(|b| b.id == id).unwrap();
        let joint = |m: &Mech, id: &str| m.joints.iter().position(|j| j.id == id).unwrap();
        for j in &m.joints {
            let k = &r.joints[joint(&r, &j.id)];
            let near = |a: Option<[f32; 2]>, b: Option<[f32; 2]>| match (a, b) {
                (Some(a), Some(b)) => (0..2).all(|k| (a[k] - b[k]).abs() < 1e-4),
                (a, b) => a == b,
            };
            assert!(
                near(j.limits_deg, k.limits_deg) && near(j.limits_mm, k.limits_mm),
                "{k:?}"
            );
        }
        // Both fall for 0.3 s: the same angles, travels and centres of mass at the end.
        let (mut w, mut x) = (World::new(&m).unwrap(), World::new(&r).unwrap());
        for _ in 0..300 {
            w.step();
            x.step();
        }
        for j in &m.joints {
            let (p, q) = (w.angle(joint(&m, &j.id)), x.angle(joint(&r, &j.id)));
            assert!((p - q).abs() < 2e-3, "{}: {p} {q}", j.id);
        }
        assert!(w.angle(joint(&m, "lift")).abs() > 0.1);
        for id in ["wedge", "wheel", "slider"] {
            let com = |w: &World, b: usize| w.w.bodies[w.bodies[b]].center_of_mass();
            let (p, q) = (com(&w, find(&m, id)), com(&x, find(&r, id)));
            assert!((p - q).length() < 1e-3, "{id}: {p} {q}");
        }
    }

    #[test]
    fn what_a_urdf_cannot_hold_is_refused() {
        let refused = |edit: &dyn Fn(&mut Value), want: &str| {
            let mut m = arm();
            edit(&mut m);
            let e = export(&mech(&m), "r").unwrap_err();
            assert!(e.contains(want), "{e}");
        };
        refused(
            &|m| m["joints"][2]["kind"] = json!("ball"),
            "no ball joints",
        );
        refused(
            &|m| m["bodies"][2]["fixed"] = json!(true),
            "stands on one base",
        );
        let ring = |m: &mut Value| {
            m["joints"].as_array_mut().unwrap().push(
                json!({"id": "tie", "kind": "fixed", "a": "slider", "b": "wheel", "anchor": [0, 0, 0]}),
            );
        };
        refused(&ring, "closes a loop");
        refused(
            &|m| m["joints"][2]["id"] = json!("spin"),
            "two joints are named",
        );
    }
}
