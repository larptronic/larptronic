//! An assembly (tests/cad-assembly/bracket.json): one plate and one post timeline used three
//! times, moved and turned. Each placed body keeps its volume and lands where the hand-worked
//! placement puts it.

use occt_bridge::{Executor, available, regen_view};
use serde_json::Value;

/// Regenerates a tests/cad-assembly file, its timeline files read in.
fn regen_file(name: &str) -> Value {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/cad-assembly");
    let read = |f: &str| std::fs::read_to_string(format!("{dir}/{f}")).unwrap();
    let mut doc: Value = serde_json::from_str(&read(name)).unwrap();
    for p in doc["parts"].as_array_mut().unwrap() {
        let file = p["timeline"].as_str().unwrap().to_owned();
        p["timeline"] = serde_json::from_str(&read(&file)).unwrap();
    }
    regen_view(&mut Executor::new(), &doc.to_string(), "".as_ref()).unwrap()
}

#[test]
fn bracket_places_each_part() {
    if !available() {
        return;
    }
    let view = regen_file("bracket.json");
    assert_eq!(view["errors"], serde_json::json!([]));
    // name → (volume, min corner, max corner), in mm.
    let want = [
        ("base/pad", 12000.0, [0.0, 0.0, 0.0], [60.0, 40.0, 5.0]),
        ("post-a/pad", 3000.0, [5.0, 5.0, 5.0], [15.0, 15.0, 35.0]),
        // Turned 90° about z: the post's x runs along y, its y along -x.
        ("post-b/pad", 3000.0, [45.0, 25.0, 5.0], [55.0, 35.0, 35.0]),
        // Turned 90° about y: its z runs along x, its x along -z (lying on the plate).
        ("beam/pad", 3000.0, [15.0, 15.0, 5.0], [45.0, 25.0, 15.0]),
    ];
    let bodies = view["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), want.len());
    for (name, volume, lo, hi) in want {
        let b = bodies
            .iter()
            .find(|b| b["name"] == name)
            .unwrap_or_else(|| panic!("{name}"));
        assert!(
            (b["volume"].as_f64().unwrap() - volume).abs() < 1e-6,
            "{name} volume"
        );
        let p: Vec<f64> = b["positions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        for k in 0..3 {
            let axis = p.iter().skip(k).step_by(3);
            let (min, max) = axis.fold((f64::MAX, f64::MIN), |(a, b), &v| (a.min(v), b.max(v)));
            assert!(
                (min - lo[k]).abs() < 1e-4 && (max - hi[k]).abs() < 1e-4,
                "{name} axis {k}: {min}..{max}"
            );
        }
    }
}

#[test]
fn assembly_errors_name_the_part() {
    if !available() {
        return;
    }
    let doc = r#"{"parts": [{"id": "a", "timeline": {"features": [{"kind": "extrude", "id": "x",
        "profile": "nope", "distance": "1 mm", "symmetric": false, "op": "new"}]}}]}"#;
    let v = regen_view(&mut Executor::new(), doc, "".as_ref()).unwrap();
    assert!(v["errors"][0].as_str().unwrap().starts_with("a: "), "{v}");
    let dup = r#"{"parts": [{"id": "a", "timeline": {"features": []}}, {"id": "a", "timeline": {"features": []}}]}"#;
    assert!(
        regen_view(&mut Executor::new(), dup, "".as_ref())
            .unwrap_err()
            .contains("duplicate")
    );
}

/// tests/cad-assembly/hinge.json: a fixed plate and a lid plate beside it on a hinge along x.
/// On the bench the lid weighs 12 cm³ of PLA and swings down about the hinge line.
#[test]
fn hinge_becomes_a_bench_whose_lid_swings() {
    if !available() {
        return;
    }
    let view = regen_file("hinge.json");
    let mech: physics::Mech = serde_json::from_value(view["mech"].clone()).unwrap();
    let lid = &mech.bodies[1];
    assert!(
        (lid.mass_kg - 12000e-9 * 1240.0).abs() < 1e-6,
        "{}",
        lid.mass_kg
    );
    assert!(mech.bodies[0].fixed && !lid.fixed);
    // CAD (x, y, z) mm → bench (x, z, −y) m: the lid's centre (30, 61, 2.5) and the hinge.
    let close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6);
    assert!(close(lid.pos, [0.03, 0.0025, -0.061]), "{:?}", lid.pos);
    let anchor = [0.03, 0.0025, -0.0405];
    assert!(close(mech.joints[0].anchor, anchor) && close(mech.joints[0].axis, [1.0, 0.0, 0.0]));
    let mut w = physics::World::new(&mech).unwrap();
    let mut lowest = f32::MAX;
    for _ in 0..1000 {
        w.step();
        let p = w.pose(1).pos;
        lowest = lowest.min(p[1]);
        // The lid's centre stays 20.5 mm from the hinge line.
        let r = ((p[1] - anchor[1]).powi(2) + (p[2] - anchor[2]).powi(2)).sqrt();
        assert!(
            (r - 0.0205).abs() < 5e-4 && (p[0] - 0.03).abs() < 5e-4,
            "{p:?}"
        );
    }
    assert!(lowest < 0.0025 - 0.015, "{lowest}");
}
