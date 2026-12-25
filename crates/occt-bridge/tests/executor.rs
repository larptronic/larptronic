//! Executor against hand-computed volumes. Without OpenCascade (see build.rs)
//! these only check that every op reports the missing kernel.

use std::f64::consts::PI;

use cad_kernel::Timeline;
use occt_bridge::{Executor, available};
use serde_json::{Value, json};

/// A sketch on XY: rectangles (x0, y0, x1, y1), circles (cx, cy, r) and an
/// optional construction line on the y axis (curve index returned by `axis`).
fn sketch(rects: &[[f64; 4]], circles: &[[f64; 3]], axis: bool) -> Value {
    let (mut points, mut curves, mut fixes, mut construction) = (vec![], vec![], vec![], vec![]);
    let mut point = |p: [f64; 2], points: &mut Vec<[f64; 2]>| {
        fixes.push(json!({"kind": "fix", "p": points.len(), "x": p[0], "y": p[1]}));
        points.push(p);
        points.len() - 1
    };
    for &[x0, y0, x1, y1] in rects {
        let c = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]].map(|p| point(p, &mut points));
        for i in 0..4 {
            curves.push(json!({"kind": "line", "a": c[i], "b": c[(i + 1) % 4]}));
        }
    }
    for &[x, y, r] in circles {
        let c = point([x, y], &mut points);
        curves.push(json!({"kind": "circle", "center": c, "r": r}));
    }
    if axis {
        let (a, b) = (
            point([0.0, -50.0], &mut points),
            point([0.0, 50.0], &mut points),
        );
        construction.push(curves.len());
        curves.push(json!({"kind": "line", "a": a, "b": b}));
    }
    json!({"kind": "sketch", "plane": "xy",
           "sketch": {"points": points, "curves": curves, "constraints": fixes, "construction": construction}})
}

fn plan(features: Vec<(&str, Value)>) -> cad_kernel::timeline::OpProgram {
    let features: Vec<Value> = features
        .into_iter()
        .map(|(id, mut f)| {
            f["id"] = json!(id);
            f
        })
        .collect();
    let t: Timeline = serde_json::from_value(json!({"features": features})).unwrap();
    t.regen_plan(0).expect("plan")
}

fn run_on(ex: &mut Executor, features: Vec<(&str, Value)>) -> Result<(), Vec<String>> {
    ex.run(&plan(features)).map_err(|e| {
        e.into_iter()
            .map(|e| format!("{}: {}", e.feature, e.message))
            .collect()
    })
}

fn run(features: Vec<(&str, Value)>) -> (Executor, Result<(), Vec<String>>) {
    let mut ex = Executor::new();
    let r = run_on(&mut ex, features);
    (ex, r)
}

fn extrude(profile: &str, distance: &str, symmetric: bool, op: &str) -> Value {
    json!({"kind": "extrude", "profile": profile, "distance": distance, "symmetric": symmetric, "op": op})
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-6 * b.abs().max(1.0)
}

#[test]
fn plate_with_hole_and_island() {
    let (ex, r) = run(vec![
        (
            "s1",
            sketch(
                &[[0.0, 0.0, 40.0, 20.0]],
                &[[20.0, 10.0, 8.0], [20.0, 10.0, 3.0]],
                false,
            ),
        ),
        ("pad", extrude("s1", "10 mm", false, "new")),
    ]);
    if !available() {
        assert!(r.unwrap_err()[0].contains("without OpenCascade"));
        return;
    }
    r.unwrap();
    let v = ex.volume("pad").unwrap();
    assert!(close(v, 10.0 * (800.0 - 64.0 * PI + 9.0 * PI)), "{v}");

    // The mesh is closed and outward: its signed volume matches the B-rep's.
    let m = ex.mesh("pad", 0.05).unwrap().unwrap();
    assert!(
        m.indices
            .iter()
            .all(|&i| (i as usize) < m.positions.len() / 3)
    );
    let p = |i: u32| {
        let i = 3 * i as usize;
        [
            m.positions[i] as f64,
            m.positions[i + 1] as f64,
            m.positions[i + 2] as f64,
        ]
    };
    let signed: f64 = m
        .indices
        .chunks(3)
        .map(|t| {
            let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
            (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
                + a[2] * (b[0] * c[1] - b[1] * c[0]))
                / 6.0
        })
        .sum();
    assert!((signed - v).abs() < 0.01 * v, "mesh {signed} vs {v}");
}

#[test]
fn cut_and_fuse_into_the_current_body() {
    let (ex, r) = run(vec![
        ("s1", sketch(&[[0.0, 0.0, 40.0, 20.0]], &[], false)),
        ("pad", extrude("s1", "-10 mm", false, "new")),
        ("s2", sketch(&[], &[[10.0, 10.0, 3.0]], false)),
        ("hole", extrude("s2", "30 mm", true, "cut")),
        ("s3", sketch(&[[30.0, 5.0, 35.0, 15.0]], &[], false)),
        ("boss", extrude("s3", "5 mm", false, "fuse")),
    ]);
    if !available() {
        return;
    }
    r.unwrap();
    assert_eq!(ex.bodies().collect::<Vec<_>>(), ["pad"]);
    let v = ex.volume("pad").unwrap();
    assert!(close(v, 8000.0 - 90.0 * PI + 250.0), "{v}");
}

#[test]
fn revolve_about_a_construction_line() {
    let ring = |angle: &str| {
        run(vec![
            ("s1", sketch(&[[5.0, 0.0, 10.0, 10.0]], &[], true)),
            (
                "rev",
                json!({"kind": "revolve", "profile": "s1", "axis": 4, "angle": angle, "op": "new"}),
            ),
        ])
    };
    if !available() {
        return;
    }
    let (ex, r) = ring("360 deg");
    r.unwrap();
    assert!(close(ex.volume("rev").unwrap(), 750.0 * PI));
    let (ex, r) = ring("90 deg");
    r.unwrap();
    assert!(close(ex.volume("rev").unwrap(), 750.0 * PI / 4.0));
}

#[test]
fn booleans_and_unsupported_ops_report_per_feature() {
    let (ex, r) = run(vec![
        ("s1", sketch(&[[0.0, 0.0, 10.0, 10.0]], &[], false)),
        ("a", extrude("s1", "10 mm", false, "new")),
        ("s2", sketch(&[[5.0, 5.0, 15.0, 15.0]], &[], false)),
        ("b", extrude("s2", "10 mm", false, "new")),
        (
            "join",
            json!({"kind": "boolean", "target": "a", "tools": ["b"], "op": "fuse"}),
        ),
        (
            "round",
            json!({"kind": "fillet", "radius": "1 mm",
                         "edges": [{"feature": "a", "generator": {"kind": "lateral", "curve": 0}}]}),
        ),
    ]);
    if !available() {
        return;
    }
    // Each line's lateral edges are its two ends: without a position it fails.
    let e = r.unwrap_err();
    assert!(e.len() == 1 && e[0].contains("2 edges match"), "{e:?}");
    assert_eq!(ex.bodies().collect::<Vec<_>>(), ["a"]);
    assert!(close(ex.volume("a").unwrap(), 1750.0));
}

#[test]
fn patterns_and_mirror_repeat_a_feature() {
    // A 100×20×10 bar; a Ø4 hole at x = 10, repeated 4× every 20 mm along x.
    let (ex, r) = run(vec![
        ("s1", sketch(&[[0.0, 0.0, 100.0, 20.0]], &[], false)),
        ("bar", extrude("s1", "10 mm", false, "new")),
        ("s2", sketch(&[], &[[10.0, 10.0, 2.0]], false)),
        ("hole", extrude("s2", "30 mm", true, "cut")),
        (
            "row",
            json!({"kind": "linear_pattern", "features": ["hole"], "dir": [1, 0, 0], "count": 4, "spacing": "20 mm"}),
        ),
        // A 5×5×5 boss at x 90..95, mirrored in the YZ plane through x = 0: a copy at −95..−90.
        ("s3", sketch(&[[90.0, 5.0, 95.0, 10.0]], &[], false)),
        ("boss", extrude("s3", "-5 mm", false, "fuse")),
        (
            "flip",
            json!({"kind": "mirror", "features": ["boss"], "plane": "yz"}),
        ),
    ]);
    if !available() {
        return;
    }
    r.unwrap();
    let v = ex.volume("bar").unwrap();
    assert!(close(v, 20000.0 - 4.0 * 40.0 * PI + 2.0 * 125.0), "{v}");

    // Four Ø2 pins on a Ø40 disc, every 90°, about the disc's axis.
    let (ex, r) = run(vec![
        ("s1", sketch(&[], &[[0.0, 0.0, 20.0]], false)),
        ("disc", extrude("s1", "5 mm", false, "new")),
        ("s2", sketch(&[], &[[15.0, 0.0, 1.0]], false)),
        ("pin", extrude("s2", "-3 mm", false, "fuse")),
        (
            "ring",
            json!({"kind": "circular_pattern", "features": ["pin"], "origin": [0, 0, 0], "axis": [0, 0, 1], "count": 4, "angle": "360 deg"}),
        ),
    ]);
    r.unwrap();
    let v = ex.volume("disc").unwrap();
    assert!(close(v, 2000.0 * PI + 4.0 * 3.0 * PI), "{v}");
}

#[test]
fn exports_step_and_stl() {
    let (ex, r) = run(vec![
        ("s1", sketch(&[[0.0, 0.0, 10.0, 20.0]], &[], false)),
        ("box", extrude("s1", "30 mm", false, "new")),
    ]);
    if !available() {
        return;
    }
    r.unwrap();
    let dir = std::env::temp_dir().join(format!("lt-export-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let step = dir.join("box.step");
    ex.write_step(&["box"], step.to_str().unwrap()).unwrap();
    let text = std::fs::read_to_string(&step).unwrap();
    assert!(text.starts_with("ISO-10303-21;"));
    assert!(text.contains("MANIFOLD_SOLID_BREP"));
    assert!(ex.write_step(&["nope"], step.to_str().unwrap()).is_err());

    // Binary STL: header, count, 50 bytes per triangle; its signed volume is the box's.
    let m = ex.mesh("box", 0.1).unwrap().unwrap();
    let stl = occt_bridge::Mesh::stl([&m]);
    let n = u32::from_le_bytes(stl[80..84].try_into().unwrap()) as usize;
    assert_eq!((n, stl.len()), (m.indices.len() / 3, 84 + 50 * n));
    let f = |o: usize| f32::from_le_bytes(stl[o..o + 4].try_into().unwrap()) as f64;
    let signed: f64 = (0..n)
        .map(|t| {
            let v = |k: usize| [0, 1, 2].map(|i| f(84 + 50 * t + 12 + 12 * k + 4 * i));
            let (a, b, c) = (v(0), v(1), v(2));
            (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
                + a[2] * (b[0] * c[1] - b[1] * c[0]))
                / 6.0
        })
        .sum();
    assert!((signed - 6000.0).abs() < 1e-3, "{signed}");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn step_round_trip_keeps_the_volume() {
    // A plate with two holes and a revolved ring fused on: planes, cylinders and a torus-free revolve.
    let (ex, r) = run(vec![
        (
            "s1",
            sketch(
                &[[0.0, 0.0, 60.0, 30.0]],
                &[[15.0, 15.0, 4.0], [45.0, 15.0, 4.0]],
                false,
            ),
        ),
        ("plate", extrude("s1", "8 mm", false, "new")),
        ("s2", sketch(&[[5.0, 0.0, 10.0, 10.0]], &[], true)),
        (
            "ring",
            json!({"kind": "revolve", "profile": "s2", "axis": 4, "angle": "360 deg", "op": "fuse"}),
        ),
    ]);
    if !available() {
        return;
    }
    r.unwrap();
    let v = ex.volume("plate").unwrap();
    let dir = std::env::temp_dir().join(format!("lt-roundtrip-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let step = dir.join("plate.step");
    let path = step.to_str().unwrap();
    ex.write_step(&["plate"], path).unwrap();

    // Imported, it is a body like any other: a boss fuses onto it.
    let (back, r) = run(vec![
        ("imp", json!({"kind": "import", "path": path})),
        ("s3", sketch(&[[50.0, 20.0, 55.0, 25.0]], &[], false)),
        ("boss", extrude("s3", "-5 mm", false, "fuse")),
    ]);
    r.unwrap();
    let w = back.volume("imp").unwrap();
    assert!(
        ((w - 125.0) - v).abs() <= 1e-6 * v,
        "imported {} vs exported {v}",
        w - 125.0
    );

    let (_, r) = run(vec![(
        "imp",
        json!({"kind": "import", "path": dir.join("missing.step").to_str().unwrap()}),
    )]);
    let e = r.unwrap_err();
    assert!(
        e[0].starts_with("imp: ") && e[0].contains("missing.step"),
        "{e:?}"
    );
    std::fs::remove_dir_all(dir).ok();
}

/// An edge reference: `gen` is the generator JSON, `at` an optional position.
fn edge(feature: &str, generator: Value, at: Option<[f64; 3]>) -> Value {
    let mut r = json!({"feature": feature, "generator": generator});
    if let Some(c) = at {
        r["centroid"] = json!(c);
    }
    r
}

/// A w×20×10 block with a ⌀6 hole cut through it, then a fillet on the vertical
/// edge at (w, 0) and a chamfer on the top edge along y = 20 (not tangent to the
/// fillet, which a chamfer would follow). The rectangle's curves are 0 bottom,
/// 1 right, 2 top, 3 left.
fn rounded_block(w: f64, fillet_at: Option<[f64; 3]>) -> (Executor, Result<(), Vec<String>>) {
    run(vec![
        ("s1", sketch(&[[0.0, 0.0, w, 20.0]], &[], false)),
        ("pad", extrude("s1", "10 mm", false, "new")),
        ("s2", sketch(&[], &[[10.0, 10.0, 3.0]], false)),
        ("hole", extrude("s2", "10 mm", false, "cut")),
        (
            "round",
            json!({"kind": "fillet", "radius": "2 mm",
                   "edges": [edge("pad", json!({"kind": "lateral", "curve": 1}), fillet_at)]}),
        ),
        (
            "bevel",
            json!({"kind": "chamfer", "distance": "1 mm",
                   "edges": [edge("pad", json!({"kind": "cap_edge", "curve": 2, "end": true}), None)]}),
        ),
    ])
}

#[test]
fn fillet_and_chamfer_follow_named_edges_through_edits() {
    // Fillet r on an edge of length L removes (r² − πr²/4)·L; a chamfer d on
    // length L removes d²/2·L.
    let expect = |w: f64| w * 200.0 - PI * 90.0 - (4.0 - PI) * 10.0 - 0.5 * w;
    let (ex, r) = rounded_block(40.0, Some([40.0, 0.0, 5.0]));
    if !available() {
        assert!(r.unwrap_err()[0].contains("OpenCascade"));
        return;
    }
    r.unwrap();
    let v = ex.volume("pad").unwrap();
    assert!(close(v, expect(40.0)), "{v} vs {}", expect(40.0));

    // The sketch grows: the same references pick the same edges on the new shape.
    // The stored position still sits nearer the (50, 0) edge than the (50, 20) one.
    let (ex, r) = rounded_block(50.0, Some([40.0, 0.0, 5.0]));
    r.unwrap();
    let v = ex.volume("pad").unwrap();
    assert!(close(v, expect(50.0)), "{v} vs {}", expect(50.0));

    // A lateral edge of a line has two candidates: without a position it fails.
    let (_, r) = rounded_block(40.0, None);
    let e = r.unwrap_err();
    assert!(
        e[0].starts_with("round: ") && e[0].contains("2 edges match"),
        "{e:?}"
    );

    // A curve the sketch does not have, and a face where an edge is needed.
    let (_, r) = run(vec![
        ("s1", sketch(&[[0.0, 0.0, 40.0, 20.0]], &[], false)),
        ("pad", extrude("s1", "10 mm", false, "new")),
        (
            "round",
            json!({"kind": "fillet", "radius": "2 mm",
                   "edges": [edge("pad", json!({"kind": "lateral", "curve": 9}), None)]}),
        ),
        (
            "bevel",
            json!({"kind": "chamfer", "distance": "1 mm",
                   "edges": [edge("pad", json!({"kind": "cap", "end": true}), None)]}),
        ),
    ]);
    let e = r.unwrap_err();
    assert!(e[0].contains("reference lost; reselect"), "{e:?}");
    assert!(e[1].contains("a cap is a face"), "{e:?}");
}

#[test]
fn a_rerun_starts_from_the_first_changed_op() {
    let model = |w: f64, d: &str, broken: bool| {
        let mut f = vec![
            ("s1", sketch(&[[0.0, 0.0, w, 20.0]], &[], false)),
            ("pad", extrude("s1", "10 mm", false, "new")),
            ("s2", sketch(&[], &[[10.0, 10.0, 3.0]], false)),
            ("hole", extrude("s2", d, false, "cut")),
        ];
        if broken {
            f.push((
                "round",
                json!({"kind": "fillet", "radius": "1 mm",
                       "edges": [edge("pad", json!({"kind": "lateral", "curve": 9}), None)]}),
            ));
        }
        f
    };
    let mut ex = Executor::new();
    run_on(&mut ex, model(40.0, "10 mm", false)).ok();
    if !available() {
        return;
    }
    let n = plan(model(40.0, "10 mm", false)).ops.len();
    assert_eq!(ex.reused(), 0);

    // Only the last op changed (a blind hole): everything before it is reused.
    run_on(&mut ex, model(40.0, "4 mm", false)).unwrap();
    assert_eq!(ex.reused(), n - 1);
    let fresh = run(model(40.0, "4 mm", false)).0.volume("pad").unwrap();
    assert!(close(ex.volume("pad").unwrap(), fresh));
    assert!(close(fresh, 8000.0 - PI * 9.0 * 4.0));

    // The first sketch changed: nothing is reused.
    run_on(&mut ex, model(50.0, "4 mm", false)).unwrap();
    assert_eq!(ex.reused(), 0);
    assert!(close(ex.volume("pad").unwrap(), 10000.0 - PI * 36.0));

    // A failed op's error comes back on a rerun that reuses it.
    let e = run_on(&mut ex, model(50.0, "4 mm", true)).unwrap_err();
    assert_eq!(ex.reused(), n);
    let again = run_on(&mut ex, model(50.0, "4 mm", true)).unwrap_err();
    assert_eq!((ex.reused(), &again), (n + 1, &e));

    // An imported file that changes on disk is read again.
    let dir = std::env::temp_dir().join(format!("lt-cache-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let step = dir.join("part.step");
    let p = step.to_str().unwrap();
    ex.write_step(&["pad"], p).unwrap();
    let import = || vec![("imp", json!({"kind": "import", "path": p}))];
    let mut ex2 = Executor::new();
    run_on(&mut ex2, import()).unwrap();
    run_on(&mut ex2, import()).unwrap();
    assert_eq!(ex2.reused(), 1);
    std::thread::sleep(std::time::Duration::from_millis(20));
    run(model(40.0, "10 mm", false))
        .0
        .write_step(&["pad"], p)
        .unwrap();
    run_on(&mut ex2, import()).unwrap();
    assert_eq!(ex2.reused(), 0);
    assert!(close(ex2.volume("imp").unwrap(), 8000.0 - PI * 90.0));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn kernel_is_linked_where_required() {
    // CI sets LT_REQUIRE_OCCT, so the volume tests above cannot pass on the stub.
    if std::env::var_os("LT_REQUIRE_OCCT").is_some() {
        assert!(available());
    }
}
