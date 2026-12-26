//! Assemblies: CAD parts (timelines) placed in one space, and the joints between them. Each
//! instance carries its timeline inline; `lt cad` and the app fill in timelines named by file
//! before parsing.

use crate::timeline::{Timeline, Vec3};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Assembly {
    #[serde(default)]
    pub name: String,
    pub parts: Vec<Instance>,
    /// 3D bench joints (`physics::JointDef`) between parts, with `anchor` (mm) and `axis` in
    /// assembly space; the bench export moves them into its frame.
    #[serde(default)]
    pub joints: Vec<serde_json::Map<String, serde_json::Value>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Instance {
    pub id: String,
    pub timeline: Timeline,
    /// Where the part's origin goes, in mm.
    #[serde(default)]
    pub pos: Vec3,
    /// Rotation: Euler angles (°) about x, then y, then z of the turned part (intrinsic, the
    /// 3D bench's `rot_deg` convention).
    #[serde(default)]
    pub rot_deg: Vec3,
    /// Held by the bench (does not move).
    #[serde(default)]
    pub fixed: bool,
    /// For the bench's mass: volume × density (default PLA).
    #[serde(default = "pla")]
    pub density_kg_m3: f64,
}

fn pla() -> f64 {
    1240.0
}

impl Assembly {
    /// Ids name bodies as `<id>/<body>`, so they must be unique, non-empty and slash-free.
    pub fn check(&self) -> Result<(), String> {
        if self.parts.is_empty() {
            return Err("an assembly needs at least one part".into());
        }
        for (i, p) in self.parts.iter().enumerate() {
            if p.id.is_empty() || p.id.contains('/') {
                return Err(format!("part {i}: id must be non-empty and without '/'"));
            }
            if self.parts[..i].iter().any(|q| q.id == p.id) {
                return Err(format!("{}: duplicate part id", p.id));
            }
            if p.pos.iter().chain(&p.rot_deg).any(|v| !v.is_finite()) {
                return Err(format!("{}: pos and rot_deg must be finite", p.id));
            }
            if !(p.density_kg_m3.is_finite() && p.density_kg_m3 > 0.0) {
                return Err(format!("{}: density_kg_m3 must be > 0", p.id));
            }
        }
        for (i, j) in self.joints.iter().enumerate() {
            for end in ["a", "b"] {
                let part = j.get(end).and_then(|v| v.as_str());
                if !part.is_some_and(|id| self.parts.iter().any(|p| p.id == id)) {
                    return Err(format!("joint {i}: `{end}` must name a part"));
                }
            }
        }
        Ok(())
    }
}

impl Instance {
    /// Rotation matrix (rows): intrinsic x-y-z is `Rx·Ry·Rz`.
    pub fn rotation(&self) -> [[f64; 3]; 3] {
        let [a, b, c] = self.rot_deg.map(f64::to_radians);
        let (sa, ca, sb, cb, sc, cc) = (a.sin(), a.cos(), b.sin(), b.cos(), c.sin(), c.cos());
        [
            [cb * cc, -cb * sc, sb],
            [ca * sc + sa * sb * cc, ca * cc - sa * sb * sc, -sa * cb],
            [sa * sc - ca * sb * cc, sa * cc + ca * sb * sc, ca * cb],
        ]
    }

    /// A point of the part, in assembly space.
    pub fn place(&self, p: Vec3) -> Vec3 {
        let r = self.rotation();
        std::array::from_fn(|i| r[i][0] * p[0] + r[i][1] * p[1] + r[i][2] * p[2] + self.pos[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inst(pos: Vec3, rot_deg: Vec3) -> Instance {
        let timeline = serde_json::from_str(r#"{"features":[]}"#).unwrap();
        Instance {
            id: "a".into(),
            timeline,
            pos,
            rot_deg,
            fixed: false,
            density_kg_m3: pla(),
        }
    }

    fn close(a: Vec3, b: Vec3) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-12)
    }

    #[test]
    fn places_points_with_intrinsic_xyz_rotation_then_offset() {
        assert!(close(
            inst([1.0, 2.0, 3.0], [0.0; 3]).place([1.0, 0.0, 0.0]),
            [2.0, 2.0, 3.0]
        ));
        assert!(close(
            inst([0.0; 3], [0.0, 0.0, 90.0]).place([1.0, 0.0, 0.0]),
            [0.0, 1.0, 0.0]
        ));
        // About x, then about the turned y: Rx·Ry·(1,0,0) = Rx·(0,0,-1) = (0,1,0).
        assert!(close(
            inst([0.0; 3], [90.0, 90.0, 0.0]).place([1.0, 0.0, 0.0]),
            [0.0, 1.0, 0.0]
        ));
    }

    #[test]
    fn check_rejects_bad_ids() {
        let mut a = Assembly {
            name: String::new(),
            parts: vec![inst([0.0; 3], [0.0; 3])],
            joints: vec![],
        };
        assert!(a.check().is_ok());
        a.joints
            .push(serde_json::from_str(r#"{"a": "a", "b": "nope"}"#).unwrap());
        assert!(a.check().unwrap_err().contains("`b` must name a part"));
        a.joints.clear();
        a.parts.push(a.parts[0].clone());
        assert!(a.check().unwrap_err().contains("duplicate"));
        a.parts[1].id = "b/c".into();
        assert!(a.check().unwrap_err().contains("'/'"));
        a.parts.clear();
        assert!(a.check().is_err());
    }
}
