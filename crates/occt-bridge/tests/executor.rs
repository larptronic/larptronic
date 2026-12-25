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

fn run(features: Vec<(&str, Value)>) -> (Executor, Result<(), Vec<String>>) {
    let features: Vec<Value> = features
        .into_iter()
        .map(|(id, mut f)| {
            f["id"] = json!(id);
            f
        })
        .collect();
    let t: Timeline = serde_json::from_value(json!({"features": features})).unwrap();
    let program = t.regen_plan(0).expect("plan");
    let mut ex = Executor::new();
    let r = ex.run(&program).map_err(|e| {
        e.into_iter()
            .map(|e| format!("{}: {}", e.feature, e.message))
            .collect()
    });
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
    assert_eq!(r.unwrap_err(), ["round: not supported by the executor yet"]);
    assert_eq!(ex.bodies().collect::<Vec<_>>(), ["a"]);
    assert!(close(ex.volume("a").unwrap(), 1750.0));
}

#[test]
fn kernel_is_linked_where_required() {
    // CI sets LT_REQUIRE_OCCT, so the volume tests above cannot pass on the stub.
    if std::env::var_os("LT_REQUIRE_OCCT").is_some() {
        assert!(available());
    }
}
