//! The CAD reference corpus (tests/cad-corpus, from scripts/gen-cad-corpus.py): every
//! part regenerates to its hand-computed volume, and after an edit of an early
//! feature (a parameter driving the first sketch or extrude) it regenerates with no
//! lost reference to the edited volume, the same with the shape cache as without.

use std::collections::BTreeMap;

use cad_kernel::Timeline;
use occt_bridge::{Executor, available};
use serde::Deserialize;

#[derive(Deserialize)]
struct Expected {
    volume: f64,
    edit: BTreeMap<String, String>,
    edited_volume: f64,
}

fn total(ex: &mut Executor, t: &Timeline) -> Result<f64, String> {
    let program = t.regen_plan(0).map_err(|e| format!("plan: {e:?}"))?;
    ex.run(&program).map_err(|e| format!("{e:?}"))?;
    Ok(ex.bodies().map(|b| ex.volume(b).unwrap()).sum())
}

#[test]
fn corpus_regenerates_and_survives_early_edits() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/cad-corpus");
    let expected: BTreeMap<String, Expected> =
        serde_json::from_str(&std::fs::read_to_string(format!("{dir}/expected.json")).unwrap())
            .unwrap();
    assert_eq!(expected.len(), 30);
    let mut failures = Vec::new();
    for (file, want) in &expected {
        let text = std::fs::read_to_string(format!("{dir}/{file}")).unwrap();
        let mut t: Timeline = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{file}: {e}"));
        let mut ex = Executor::new();
        let first = total(&mut ex, &t);
        if !available() {
            assert!(first.unwrap_err().contains("OpenCascade"), "{file}");
            continue;
        }
        let close = |v: f64, w: f64| (v - w).abs() <= 1e-6 * w;
        match first {
            Ok(v) if close(v, want.volume) => {}
            r => failures.push(format!("{file}: {r:?}, expected {}", want.volume)),
        }
        for (k, v) in &want.edit {
            t.params.set(k, v);
        }
        let cached = total(&mut ex, &t);
        let fresh = total(&mut Executor::new(), &t);
        match (&cached, &fresh) {
            (Ok(c), Ok(f)) if close(*c, want.edited_volume) && close(*f, *c) => {}
            _ => failures.push(format!(
                "{file} after {:?}: cached {cached:?}, fresh {fresh:?}, expected {}",
                want.edit, want.edited_volume
            )),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
