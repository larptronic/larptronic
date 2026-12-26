//! DXF export of a timeline's sketches: each sketch's solved profile, in its own plane's
//! (u, v) coordinates in mm, on a layer named after the sketch feature. ASCII DXF R12
//! (LINE, ARC, CIRCLE), which laser cutters and every CAD reader take.
//! shortcut: sketches only, no planar faces or projected views of bodies; add them from
//! OCCT (section or HLR) when a drawing of the solid is wanted.

use std::fmt::Write;

use crate::timeline::{Op, OpProgram, Seg};

pub fn sketches(program: &OpProgram) -> String {
    let mut out = String::from(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1009\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n",
    );
    for op in &program.ops {
        let Op::Profile { feature, loops, .. } = op else {
            continue;
        };
        for seg in loops.iter().flatten() {
            let e = &mut out;
            match *seg {
                Seg::Line { from, to, .. } => {
                    entity(e, "LINE", feature, from);
                    let _ = write!(e, "11\n{}\n21\n{}\n31\n0\n", to[0], to[1]);
                }
                Seg::Circle { center, r, .. } => {
                    entity(e, "CIRCLE", feature, center);
                    let _ = writeln!(e, "40\n{r}");
                }
                Seg::Arc {
                    center,
                    from,
                    to,
                    ccw,
                    ..
                } => {
                    // DXF arcs run counter-clockwise from the start angle to the end angle.
                    let (a, b) = if ccw { (from, to) } else { (to, from) };
                    let deg = |p: [f64; 2]| (p[1] - center[1]).atan2(p[0] - center[0]).to_degrees();
                    let r = (from[0] - center[0]).hypot(from[1] - center[1]);
                    entity(e, "ARC", feature, center);
                    let _ = write!(e, "40\n{r}\n50\n{}\n51\n{}\n", deg(a), deg(b));
                }
            }
        }
    }
    out + "0\nENDSEC\n0\nEOF\n"
}

fn entity(out: &mut String, kind: &str, layer: &str, at: [f64; 2]) {
    let _ = write!(
        out,
        "0\n{kind}\n8\n{layer}\n10\n{}\n20\n{}\n30\n0\n",
        at[0], at[1]
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::Frame;

    #[test]
    fn writes_each_segment_on_its_sketch_layer() {
        let loops = vec![
            vec![
                Seg::Line {
                    curve: 0,
                    from: [0.0, 0.0],
                    to: [10.0, 0.0],
                },
                // Clockwise quarter from (10, 0) to (0, -10) about the origin: as DXF, CCW
                // from -90° to 0°.
                Seg::Arc {
                    curve: 1,
                    center: [0.0, 0.0],
                    from: [10.0, 0.0],
                    to: [0.0, -10.0],
                    ccw: false,
                },
            ],
            vec![Seg::Circle {
                curve: 2,
                center: [3.0, 4.0],
                r: 1.5,
            }],
        ];
        let p = OpProgram {
            ops: vec![Op::Profile {
                feature: "s1".into(),
                frame: Frame {
                    origin: [0.0; 3],
                    x: [1.0, 0.0, 0.0],
                    y: [0.0, 1.0, 0.0],
                },
                loops,
            }],
        };
        let dxf = sketches(&p);
        let pairs: Vec<&str> = dxf.lines().collect();
        let after = |kind: &str, code: &str| {
            let at = pairs.iter().position(|l| *l == kind).unwrap();
            let k = (at..pairs.len())
                .step_by(2)
                .find(|&k| pairs[k - 1] == code)
                .unwrap();
            pairs[k].parse::<f64>().unwrap()
        };
        assert_eq!(after("LINE", "11"), 10.0);
        assert_eq!(
            (after("ARC", "50"), after("ARC", "51"), after("ARC", "40")),
            (-90.0, 0.0, 10.0)
        );
        assert_eq!((after("CIRCLE", "20"), after("CIRCLE", "40")), (4.0, 1.5));
        assert_eq!(dxf.matches("\n8\ns1\n").count(), 3);
        assert!(pairs.len().is_multiple_of(2) && dxf.ends_with("0\nEOF\n"));
    }
}
