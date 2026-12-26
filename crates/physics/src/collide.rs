//! Collision check of a bench (§6.5), without running it: which bodies overlap where they
//! start, and which meet while each joint alone goes through its travel.
//! shortcut: one joint at a time from the start pose; sample poses of several joints together
//! when arms that only hit themselves folded matter. Meshes count as their convex hulls, as
//! in the simulation; decompose them when concave CAD parts report false hits.

use crate::{JointDef, JointKind, Mech, World, rotation, v};
use rapier3d::math::{Pose as Frame, Rotation};
use rapier3d::parry::query;
use rapier3d::prelude::{Collider, Shape};
use serde::Serialize;

/// Overlap (m) that counts: parts drawn flush stay clear of it.
const TOUCH: f32 = 1e-4;
/// Fewest steps a pair in constant touch takes over a sweep.
const STEPS: f32 = 5000.0;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Check {
    /// Bodies inside each other in the start pose.
    pub overlaps: Vec<Overlap>,
    /// Bodies that meet as a joint moves.
    pub hits: Vec<Hit>,
    /// Joints that could not be swept, and why.
    pub skipped: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Overlap {
    pub a: String,
    pub b: String,
    pub depth_mm: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Hit {
    pub joint: String,
    pub a: String,
    pub b: String,
    /// The joint's position where they meet, nearest the start: ° for a hinge, mm for a slide.
    pub at: f32,
    pub slide: bool,
}

/// A body's way back to the bench (or to the body its robot is counted from).
#[derive(Clone, Copy)]
struct Up {
    parent: usize,
    joint: usize,
    /// The body is the joint's `a`: seen from its parent, it moves the other way.
    reversed: bool,
}

struct Bench<'m> {
    mech: &'m Mech,
    colliders: Vec<&'m Collider>,
    start: Vec<Frame>,
    /// Bodies in an order that puts parents first.
    order: Vec<usize>,
    up: Vec<Option<Up>>,
}

impl Bench<'_> {
    /// Joints from body `b` up to the bench.
    fn path(&self, b: usize) -> impl Iterator<Item = Up> + '_ {
        std::iter::successors(self.up[b], |u| self.up[u.parent])
    }

    /// Every body's pose with joints at `q` (rad or m from the start).
    fn poses(&self, q: &[f32]) -> Vec<Frame> {
        let mut moved = vec![Frame::IDENTITY; self.start.len()];
        for &b in &self.order {
            let Some(u) = self.up[b] else { continue };
            let j = &self.mech.joints[u.joint];
            let x = if u.reversed { -q[u.joint] } else { q[u.joint] };
            let step = if x == 0.0 {
                Frame::IDENTITY
            } else if j.kind == JointKind::Prismatic {
                Frame::from_parts(v(j.axis).normalize() * x, Rotation::IDENTITY)
            } else {
                let turn = Rotation::from_axis_angle(v(j.axis).normalize(), x);
                Frame::from_parts(v(j.anchor) - turn * v(j.anchor), turn)
            };
            moved[b] = moved[u.parent] * step;
        }
        (moved.iter().zip(&self.start))
            .map(|(m, s)| *m * *s)
            .collect()
    }

    /// Distance between two bodies, negative when they overlap.
    fn gap(&self, poses: &[Frame], a: usize, b: usize) -> Result<f32, String> {
        let (ca, cb) = (self.colliders[a], self.colliders[b]);
        let at = |i: usize, c: &Collider| {
            poses[i] * *c.position_wrt_parent().expect("a body's collider")
        };
        gap(&at(a, ca), ca.shape(), &at(b, cb), cb.shape())
    }

    /// Upper bound on how fast any point of `b` moves (m per unit of the swept joint) when
    /// joints move at `rates`: each turns it at most by the length of the chain in between.
    fn speed(&self, b: usize, rates: &[f32]) -> f32 {
        let ball = self.colliders[b].shape().compute_local_bounding_sphere();
        let place = self.start[b] * *self.colliders[b].position_wrt_parent().expect("collider");
        let (mut from, mut reach, mut sum) = (place * ball.center, ball.radius, 0.0);
        for u in self.path(b) {
            let j = &self.mech.joints[u.joint];
            reach += (v(j.anchor) - from).length();
            from = v(j.anchor);
            sum += rates[u.joint].abs()
                * if j.kind == JointKind::Prismatic {
                    1.0
                } else {
                    reach
                };
        }
        sum
    }
}

/// Distance between two shapes, negative when they overlap.
pub(crate) fn gap(pa: &Frame, a: &dyn Shape, pb: &Frame, b: &dyn Shape) -> Result<f32, String> {
    match query::contact(pa, a, pb, b, f32::MAX / 4.0).map_err(|e| e.to_string())? {
        Some(c) => Ok(c.dist),
        None => query::distance(pa, a, pb, b)
            .map(|d| d.distance)
            .map_err(|e| e.to_string()),
    }
}

/// Representative of `i` in a union-find forest.
fn root(of: &[usize], mut i: usize) -> usize {
    while of[i] != i {
        i = of[i];
    }
    i
}

/// Checks a bench. Bodies glued together count as one part; parts a joint connects overlap at
/// their pivot by design, so they are only checked against each other if they start apart.
pub fn check(m: &Mech) -> Result<Check, String> {
    let world = World::new(m)?;
    let n = m.bodies.len();
    let index = |id: &str| m.bodies.iter().position(|b| b.id == id).expect("checked");
    let ends: Vec<(usize, usize)> = (m.joints.iter())
        .map(|j| (index(&j.a), index(&j.b)))
        .collect();
    let mut bench = Bench {
        mech: m,
        colliders: (world.bodies.iter())
            .map(|&h| &world.w.colliders[world.w.bodies[h].colliders()[0]])
            .collect(),
        start: (m.bodies.iter())
            .map(|b| Frame::from_parts(v(b.pos), rotation(b)))
            .collect(),
        order: (0..n).filter(|&i| m.bodies[i].fixed).collect(),
        up: vec![None; n],
    };
    // A tree over the joints: from the fixed bodies, then from one body of each loose robot.
    // A joint left over closes a loop, and so do those between its ends.
    let mut used = vec![false; m.joints.len()];
    let mut seen: Vec<bool> = m.bodies.iter().map(|b| b.fixed).collect();
    let mut k = 0;
    for first in 0..=n {
        while k < bench.order.len() {
            let p = bench.order[k];
            k += 1;
            for (joint, &(a, b)) in ends.iter().enumerate() {
                for (parent, child, reversed) in [(a, b, false), (b, a, true)] {
                    if parent == p && !seen[child] {
                        (seen[child], used[joint]) = (true, true);
                        bench.up[child] = Some(Up {
                            parent,
                            joint,
                            reversed,
                        });
                        bench.order.push(child);
                    }
                }
            }
        }
        if first < n && !seen[first] {
            seen[first] = true;
            bench.order.push(first);
        }
    }
    let mut looped = vec![false; m.joints.len()];
    for (j, &(a, b)) in ends.iter().enumerate().filter(|(j, _)| !used[*j]) {
        let of = |x| bench.path(x).map(|u| u.joint).collect::<Vec<_>>();
        let (pa, pb) = (of(a), of(b));
        looped[j] = !(m.bodies[a].fixed && m.bodies[b].fixed);
        for (p, other) in [(&pa, &pb), (&pb, &pa)] {
            p.iter()
                .filter(|x| !other.contains(x))
                .for_each(|&x| looped[x] = true);
        }
    }

    let mut part: Vec<usize> = (0..n).collect();
    for (j, &(a, b)) in m.joints.iter().zip(&ends) {
        if j.kind == JointKind::Fixed {
            let (a, b) = (root(&part, a), root(&part, b));
            part[a] = b;
        }
    }
    let part: Vec<usize> = (0..n).map(|i| root(&part, i)).collect();
    let joined = |a: usize, b: usize| {
        (ends.iter()).any(|&(x, y)| {
            (part[x], part[y]) == (part[a], part[b]) || (part[y], part[x]) == (part[a], part[b])
        })
    };

    let mut out = Check::default();
    // Pairs a sweep watches: apart, or just touching, at the start.
    let mut pairs = vec![];
    let id = |i: usize| m.bodies[i].id.clone();
    for a in 0..n {
        for b in a + 1..n {
            if part[a] == part[b] {
                continue;
            }
            let gap = bench.gap(&bench.start, a, b)?;
            if joined(a, b) {
                if gap > TOUCH {
                    pairs.push((a, b));
                }
            } else if gap < -TOUCH {
                out.overlaps.push(Overlap {
                    a: id(a),
                    b: id(b),
                    depth_mm: -gap * 1e3,
                });
            } else {
                pairs.push((a, b));
            }
        }
    }

    for (j, def) in m.joints.iter().enumerate() {
        // A joint a gear mesh drives moves with its driver.
        if def.kind == JointKind::Fixed || m.gears.iter().any(|g| g.b == def.id) {
            continue;
        }
        if def.kind == JointKind::Ball {
            out.skipped.push(format!("{}: a ball joint", def.id));
            continue;
        }
        // What moves per unit of this joint: itself and the gear train behind it.
        let mut rates = vec![0.0f32; m.joints.len()];
        rates[j] = 1.0;
        let mut train = vec![j];
        let mut k = 0;
        while k < train.len() {
            let driver = train[k];
            for g in m.gears.iter().filter(|g| g.a == m.joints[driver].id) {
                let b = m.joints.iter().position(|o| o.id == g.b).expect("checked");
                // A ring of gears would go round forever.
                if !train.contains(&b) {
                    rates[b] = rates[driver] * g.ratio;
                    train.push(b);
                }
            }
            k += 1;
        }
        if train.iter().any(|&t| looped[t]) {
            out.skipped
                .push(format!("{}: part of a closed loop", def.id));
            continue;
        }
        // The travel every joint of the train allows; free, a full turn of the slowest.
        let slowest = train.iter().fold(1.0f32, |s, &t| s.min(rates[t].abs()));
        let turn = core::f32::consts::PI / slowest;
        let travel = |d: &JointDef| match d.kind {
            JointKind::Prismatic => d.limits_mm.map(|l| l.map(|x| x / 1e3)),
            _ => d.limits_deg.map(|l| l.map(f32::to_radians)),
        };
        if def.kind == JointKind::Prismatic && def.limits_mm.is_none() {
            out.skipped
                .push(format!("{}: a slide without limits", def.id));
            continue;
        }
        let (mut lo, mut hi) = if def.kind == JointKind::Prismatic {
            (f32::MIN, f32::MAX)
        } else {
            (-turn, turn)
        };
        for &t in &train {
            if let Some(l) = travel(&m.joints[t]) {
                let [a, b] = l.map(|x| x / rates[t]);
                (lo, hi) = (lo.max(a.min(b)), hi.min(a.max(b)));
            }
        }
        let slide = def.kind == JointKind::Prismatic;
        for &(a, b) in &pairs {
            // Joints the two share move them as one.
            let own = |x: usize, y: usize| {
                let mut r = rates.clone();
                (bench.path(x))
                    .filter(|u| bench.path(y).any(|w| w.joint == u.joint))
                    .for_each(|u| r[u.joint] = 0.0);
                bench.speed(x, &r)
            };
            let speed = own(a, b) + own(b, a);
            if speed == 0.0 {
                continue;
            }
            for end in [lo.min(0.0), hi.max(0.0)] {
                // Conservative advancement: until the pair has moved by its gap it cannot meet.
                let mut x = 0.0f32;
                loop {
                    let q: Vec<f32> = rates.iter().map(|r| r * x * end.signum()).collect();
                    let gap = bench.gap(&bench.poses(&q), a, b)?;
                    if gap < -TOUCH {
                        let at = x * end.signum();
                        out.hits.push(Hit {
                            joint: def.id.clone(),
                            a: id(a),
                            b: id(b),
                            at: if slide { at * 1e3 } else { at.to_degrees() },
                            slide,
                        });
                        break;
                    }
                    if x >= end.abs() {
                        break;
                    }
                    let step = ((gap + TOUCH) / speed).max(end.abs() / STEPS);
                    x = (x + step).min(end.abs());
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(json: &str) -> Check {
        check(&serde_json::from_str(json).unwrap()).unwrap()
    }

    /// A 0.2 m bar on a post, turning about y, and what stands around it.
    fn arm(joint: &str, more: &str) -> Check {
        run(&format!(
            r#"{{"bodies":[
              {{"id":"post","shape":{{"box":[0.02,0.1,0.02]}},"pos":[0,0.05,0],"fixed":true}},
              {{"id":"bar","shape":{{"box":[0.2,0.01,0.01]}},"pos":[0.1,0.105,0]}}{more}],
             "joints":[{{"id":"yaw","a":"post","b":"bar","anchor":[0,0.1,0],"axis":[0,1,0]{joint}}}]}}"#
        ))
    }

    #[test]
    fn overlaps_are_found_and_flush_or_joined_parts_are_not() {
        let r = arm(
            "",
            r#",{"id":"in","shape":{"box":[0.02,0.02,0.02]},"pos":[0.015,0.05,0],"fixed":true},
               {"id":"flush","shape":{"box":[0.02,0.02,0.02]},"pos":[-0.02,0.05,0],"fixed":true}"#,
        );
        assert_eq!(r.overlaps.len(), 1, "{r:?}");
        let o = &r.overlaps[0];
        assert_eq!((o.a.as_str(), o.b.as_str()), ("post", "in"));
        assert!((o.depth_mm - 5.0).abs() < 0.01, "{o:?}");
        assert!(r.hits.is_empty() && r.skipped.is_empty(), "{r:?}");
    }

    #[test]
    fn a_sweep_finds_even_a_thin_wall_both_ways_and_minds_the_limits() {
        // A 0.2 mm sheet across the bar's circle at x = −0.1, its face towards the bar.
        let wall =
            r#",{"id":"wall","shape":{"box":[0.0002,0.05,0.4]},"pos":[-0.1,0.105,0],"fixed":true}"#;
        let r = arm("", wall);
        // The bar's leading corner (0.2, 0.005) reaches x = −0.0999 at 120° − asin(…) ≈ 118.5°.
        let want =
            (-0.0999f32 / 0.2000625).acos().to_degrees() - (0.005f32 / 0.2).atan().to_degrees();
        let at: Vec<f32> = r.hits.iter().map(|h| h.at).collect();
        assert_eq!(at.len(), 2, "{r:?}");
        assert!(
            (at[0] + want).abs() < 0.3 && (at[1] - want).abs() < 0.3,
            "{at:?} {want}"
        );
        assert_eq!(
            (r.hits[0].a.as_str(), r.hits[0].b.as_str()),
            ("bar", "wall")
        );
        // Limits short of the wall on one side.
        let r = arm(r#","limits_deg":[-90,130]"#, wall);
        assert!(r.hits.len() == 1 && r.hits[0].at > 0.0, "{r:?}");
        assert!(arm(r#","limits_deg":[-90,90]"#, wall).hits.is_empty());
    }

    #[test]
    fn joined_parts_that_start_apart_are_swept_against_each_other() {
        // A lid beside its base, 1 mm off, hinged between them.
        let r = run(
            r#"{"bodies":[{"id":"base","shape":{"box":[0.04,0.01,0.04]},"pos":[0,0,0],"fixed":true},
                 {"id":"lid","shape":{"box":[0.04,0.01,0.04]},"pos":[0.041,0,0]}],
                "joints":[{"id":"h","a":"lid","b":"base","anchor":[0.0205,0.004,0],"axis":[0,0,1]}]}"#,
        );
        // The hinge is 1 mm under the top and 0.5 mm from either edge: the top edges meet at
        // 2·atan(0.5/1) = 53°, the bottom ones at 2·atan(0.5/9) = 6.4°, each a little later for
        // the overlap that counts. Counted from `a` (the lid), folding up is negative.
        let at: Vec<f32> = r.hits.iter().map(|h| h.at).collect();
        assert_eq!(at.len(), 2, "{r:?}");
        assert!(
            (-60.0..-53.0).contains(&at[0]) && (6.3..7.5).contains(&at[1]),
            "{at:?}"
        );
        assert!(r.overlaps.is_empty(), "{r:?}");
    }

    #[test]
    fn slides_gears_and_loops() {
        let slide = |lim: &str| {
            run(&format!(
                r#"{{"bodies":[{{"id":"rail","shape":{{"box":[0.1,0.01,0.01]}},"pos":[0,0,0],"fixed":true}},
                 {{"id":"cart","shape":{{"box":[0.02,0.02,0.02]}},"pos":[0,0.015,0]}},
                 {{"id":"stop","shape":{{"ball":{{"radius":0.01}}}},"pos":[0.05,0.02,0],"fixed":true}}],
                "joints":[{{"id":"s","kind":"prismatic","a":"rail","b":"cart","anchor":[0,0,0],"axis":[2,0,0]{lim}}}]}}"#
            ))
        };
        let r = slide(r#","limits_mm":[-40,40]"#);
        assert!(r.hits.len() == 1 && r.hits[0].slide, "{r:?}");
        assert!((r.hits[0].at - 30.0).abs() < 0.2, "{r:?}");
        assert!(slide("").skipped[0].contains("without limits"));
        // Turned at −1, the second bar meets a pin at +90° of the first; joined to the bench at
        // both ends, a bar is in a loop.
        let bars = |more: &str| {
            run(&format!(
                r#"{{"bodies":[{{"id":"g","shape":{{"box":[0.5,0.01,0.5]}},"pos":[0,-0.1,0],"fixed":true}},
                 {{"id":"p","shape":{{"box":[0.05,0.01,0.01]}},"pos":[-0.1,0,0]}},
                 {{"id":"q","shape":{{"box":[0.05,0.01,0.01]}},"pos":[0.125,0,0]}},
                 {{"id":"pin","shape":{{"cylinder":{{"radius":0.002,"height":0.02}}}},"pos":[0.1,0,0.04],"fixed":true}}],
                "joints":[{{"id":"a","a":"g","b":"p","anchor":[-0.1,0,0],"axis":[0,1,0],"limits_deg":[-120,120]}},
                 {{"id":"b","a":"g","b":"q","anchor":[0.1,0,0],"axis":[0,1,0]}}{more}],
                "gears":[{{"a":"a","b":"b","ratio":-1}}]}}"#
            ))
        };
        let r = bars("");
        assert!(r.hits.len() == 1 && r.hits[0].joint == "a", "{r:?}");
        assert!((r.hits[0].at - 82.0).abs() < 3.0, "{r:?}");
        let r = bars(r#",{"id":"c","a":"g","b":"p","anchor":[-0.12,0,0],"axis":[0,1,0]}"#);
        assert_eq!(r.skipped.len(), 2, "{r:?}");
        assert!(r.hits.is_empty());
    }
}
