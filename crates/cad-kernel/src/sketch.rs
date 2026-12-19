//! 2D sketch constraint solver (§6.3): Levenberg–Marquardt on the constraint
//! residuals, then the Jacobian's rank for degrees of freedom, per-entity status
//! and redundant/conflicting constraints. Lengths in mm, angles in rad.

use libm::{atan2, sqrt};
use serde::{Deserialize, Serialize};

/// Curves refer to points by index; constraints refer to points and curves by index.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Curve {
    Line {
        a: usize,
        b: usize,
    },
    Circle {
        center: usize,
        r: f64,
    },
    /// Counter-clockwise from `a` to `b`; |a − center| = |b − center| is implied.
    Arc {
        center: usize,
        a: usize,
        b: usize,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Constraint {
    Coincident {
        p: usize,
        q: usize,
    },
    Horizontal {
        line: usize,
    },
    Vertical {
        line: usize,
    },
    Parallel {
        l1: usize,
        l2: usize,
    },
    Perpendicular {
        l1: usize,
        l2: usize,
    },
    /// Same length (lines) or radius (circles, arcs).
    Equal {
        c1: usize,
        c2: usize,
    },
    Distance {
        p: usize,
        q: usize,
        d: f64,
    },
    /// Angle from line `l1` to line `l2`, counter-clockwise, in rad.
    Angle {
        l1: usize,
        l2: usize,
        a: f64,
    },
    Radius {
        curve: usize,
        r: f64,
    },
    Fix {
        p: usize,
        x: f64,
        y: f64,
    },
    Midpoint {
        p: usize,
        line: usize,
    },
    PointOnCurve {
        p: usize,
        curve: usize,
    },
    /// A line tangent to a circle or arc.
    Tangent {
        line: usize,
        curve: usize,
    },
    /// `p` and `q` mirrored across `line`.
    Symmetric {
        p: usize,
        q: usize,
        line: usize,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sketch {
    pub points: Vec<[f64; 2]>,
    pub curves: Vec<Curve>,
    pub constraints: Vec<Constraint>,
    /// Curves that guide but are not part of the profile (e.g. a revolve axis).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub construction: Vec<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Under,
    Full,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SolveResult {
    /// Every residual within tolerance.
    pub converged: bool,
    pub iterations: usize,
    /// Remaining degrees of freedom of the whole sketch (rigid motion included).
    pub dof: usize,
    pub point_status: Vec<Status>,
    pub curve_status: Vec<Status>,
    /// Satisfied, but implied by earlier constraints.
    pub redundant: Vec<usize>,
    /// Not satisfied at the solution.
    pub conflicting: Vec<usize>,
}

const TOL: f64 = 1e-7;

impl Sketch {
    /// Solves in place, moving the geometry as little as it can, and reports DOF.
    /// shortcut: one dense system for the whole sketch (no cluster decomposition,
    /// numeric Jacobian); fine to a few hundred entities, decompose when drag misses 2 ms.
    pub fn solve(&mut self) -> SolveResult {
        let mut x = self.vars();
        let n = x.len();
        let mut lambda = 1e-3;
        let mut r = self.residuals(&x);
        let mut iterations = 0;
        while iterations < 200 && max_abs(&r) > TOL * 1e-2 {
            iterations += 1;
            let j = self.jacobian(&x);
            let m = r.len();
            // (JᵀJ + λI) δ = −Jᵀr: λI keeps free variables where they are.
            let mut a = vec![0.0; n * n];
            let mut g = vec![0.0; n];
            for row in 0..m {
                let jr = &j[row * n..row * n + n];
                for c in 0..n {
                    if jr[c] != 0.0 {
                        g[c] -= jr[c] * r[row];
                        for k in 0..n {
                            a[c * n + k] += jr[c] * jr[k];
                        }
                    }
                }
            }
            let mut stepped = false;
            for _ in 0..12 {
                let mut aa = a.clone();
                for c in 0..n {
                    aa[c * n + c] += lambda;
                }
                let mut d = g.clone();
                gauss(&mut aa, &mut d, n);
                let xn: Vec<f64> = x.iter().zip(&d).map(|(a, b)| a + b).collect();
                let rn = self.residuals(&xn);
                if norm2(&rn) < norm2(&r) {
                    let small = max_abs(&d) < 1e-14;
                    x = xn;
                    r = rn;
                    lambda = (lambda / 3.0).max(1e-12);
                    stepped = !small;
                    break;
                }
                lambda *= 4.0;
            }
            if !stepped {
                break;
            }
        }
        self.set_vars(&x);

        let j = self.jacobian(&x);
        let m = r.len();
        // Rank by row elimination in constraint order: a constraint whose rows add no
        // rank is implied by earlier ones (redundant), or conflicts if unsatisfied.
        let scale = j.iter().fold(0.0f64, |s, v| s.max(v.abs())).max(1.0);
        let mut basis: Vec<(usize, Vec<f64>)> = Vec::new();
        let mut dependent = vec![false; self.constraints.len()];
        for (row, &ci) in self.row_owner().iter().enumerate().take(m) {
            let mut v = j[row * n..row * n + n].to_vec();
            for (p, b) in &basis {
                let f = v[*p];
                if f != 0.0 {
                    v.iter_mut().zip(b).for_each(|(x, y)| *x -= f * y);
                }
            }
            let (p, big) = v.iter().enumerate().fold((0, 0.0f64), |acc, (i, x)| {
                if x.abs() > acc.1 { (i, x.abs()) } else { acc }
            });
            if big > 1e-9 * scale {
                let inv = 1.0 / v[p];
                v.iter_mut().for_each(|x| *x *= inv);
                basis.push((p, v));
            } else if let Some(ci) = ci {
                dependent[ci] = true;
            }
        }
        // Reduce to RREF so each free column gives a null-space vector directly.
        for k in (0..basis.len()).rev() {
            let (p, b) = basis[k].clone();
            for (_, other) in basis.iter_mut().take(k) {
                let f = other[p];
                if f != 0.0 {
                    other.iter_mut().zip(&b).for_each(|(x, y)| *x -= f * y);
                }
            }
        }
        let pivots: Vec<usize> = basis.iter().map(|(p, _)| *p).collect();
        let mut free = vec![false; n];
        for f in (0..n).filter(|f| !pivots.contains(f)) {
            free[f] = true;
            for (p, b) in &basis {
                if b[f].abs() > 1e-9 {
                    free[*p] = true;
                }
            }
        }
        let point_status: Vec<Status> = (0..self.points.len())
            .map(|p| status(free[2 * p] || free[2 * p + 1]))
            .collect();
        let curve_status = self
            .curves
            .iter()
            .enumerate()
            .map(|(ci, c)| {
                let pf = |p: usize| point_status[p] == Status::Under;
                status(match *c {
                    Curve::Line { a, b } => pf(a) || pf(b),
                    Curve::Circle { center, .. } => pf(center) || free[self.radius_var(ci)],
                    Curve::Arc { center, a, b } => pf(center) || pf(a) || pf(b),
                })
            })
            .collect();
        let mut conflicting = Vec::new();
        let mut redundant = Vec::new();
        for (ci, c) in self.constraints.iter().enumerate() {
            if max_abs(&self.constraint_residuals(c, &x)) > TOL {
                conflicting.push(ci);
            } else if dependent[ci] {
                redundant.push(ci);
            }
        }
        SolveResult {
            converged: max_abs(&r) <= TOL,
            iterations,
            dof: n - basis.len(),
            point_status,
            curve_status,
            redundant,
            conflicting,
        }
    }

    fn vars(&self) -> Vec<f64> {
        let mut x: Vec<f64> = self.points.iter().flatten().copied().collect();
        x.extend(self.curves.iter().filter_map(|c| {
            if let Curve::Circle { r, .. } = c {
                Some(*r)
            } else {
                None
            }
        }));
        x
    }

    fn set_vars(&mut self, x: &[f64]) {
        for (i, p) in self.points.iter_mut().enumerate() {
            *p = [x[2 * i], x[2 * i + 1]];
        }
        let mut k = 2 * self.points.len();
        for c in &mut self.curves {
            if let Curve::Circle { r, .. } = c {
                *r = x[k];
                k += 1;
            }
        }
    }

    fn radius_var(&self, curve: usize) -> usize {
        2 * self.points.len()
            + self.curves[..curve]
                .iter()
                .filter(|c| matches!(c, Curve::Circle { .. }))
                .count()
    }

    /// The constraint each residual row belongs to (`None` for implied arc rows).
    fn row_owner(&self) -> Vec<Option<usize>> {
        let x = self.vars();
        let mut owner = Vec::new();
        for c in &self.curves {
            if matches!(c, Curve::Arc { .. }) {
                owner.push(None);
            }
        }
        for (ci, c) in self.constraints.iter().enumerate() {
            owner.extend(std::iter::repeat_n(
                Some(ci),
                self.constraint_residuals(c, &x).len(),
            ));
        }
        owner
    }

    fn residuals(&self, x: &[f64]) -> Vec<f64> {
        let mut r = Vec::new();
        for c in &self.curves {
            if let Curve::Arc { center, a, b } = *c {
                r.push(dist(pt(x, a), pt(x, center)) - dist(pt(x, b), pt(x, center)));
            }
        }
        for c in &self.constraints {
            r.extend(self.constraint_residuals(c, x));
        }
        r
    }

    fn jacobian(&self, x: &[f64]) -> Vec<f64> {
        let n = x.len();
        let m = self.residuals(x).len();
        let mut j = vec![0.0; m * n];
        let mut xp = x.to_vec();
        for c in 0..n {
            let h = 1e-6 * x[c].abs().max(1.0);
            xp[c] = x[c] + h;
            let rp = self.residuals(&xp);
            xp[c] = x[c] - h;
            let rm = self.residuals(&xp);
            xp[c] = x[c];
            for row in 0..m {
                j[row * n + c] = (rp[row] - rm[row]) / (2.0 * h);
            }
        }
        j
    }

    fn line(&self, x: &[f64], l: usize) -> ([f64; 2], [f64; 2]) {
        match self.curves[l] {
            Curve::Line { a, b } => (pt(x, a), pt(x, b)),
            _ => panic!("curve {l} is not a line"),
        }
    }

    /// Center and radius of a circle or arc.
    fn round(&self, x: &[f64], c: usize) -> ([f64; 2], f64) {
        match self.curves[c] {
            Curve::Circle { center, .. } => (pt(x, center), x[self.radius_var(c)]),
            Curve::Arc { center, a, .. } => (pt(x, center), dist(pt(x, a), pt(x, center))),
            Curve::Line { .. } => panic!("curve {c} is a line"),
        }
    }

    fn size(&self, x: &[f64], c: usize) -> f64 {
        match self.curves[c] {
            Curve::Line { a, b } => dist(pt(x, a), pt(x, b)),
            _ => self.round(x, c).1,
        }
    }

    fn constraint_residuals(&self, c: &Constraint, x: &[f64]) -> Vec<f64> {
        use Constraint::*;
        match *c {
            Coincident { p, q } => {
                let (p, q) = (pt(x, p), pt(x, q));
                vec![p[0] - q[0], p[1] - q[1]]
            }
            Horizontal { line } => {
                let (a, b) = self.line(x, line);
                vec![b[1] - a[1]]
            }
            Vertical { line } => {
                let (a, b) = self.line(x, line);
                vec![b[0] - a[0]]
            }
            Parallel { l1, l2 } | Perpendicular { l1, l2 } => {
                let (d1, d2) = (dir(self.line(x, l1)), dir(self.line(x, l2)));
                let len2 = norm(d2).max(1e-12);
                let v = if matches!(c, Parallel { .. }) {
                    cross(d1, d2)
                } else {
                    dot(d1, d2)
                };
                vec![v / len2]
            }
            Equal { c1, c2 } => vec![self.size(x, c1) - self.size(x, c2)],
            Distance { p, q, d } => vec![dist(pt(x, p), pt(x, q)) - d],
            Angle { l1, l2, a } => {
                let (d1, d2) = (dir(self.line(x, l1)), dir(self.line(x, l2)));
                vec![wrap(atan2(cross(d1, d2), dot(d1, d2)) - a)]
            }
            Radius { curve, r } => vec![self.round(x, curve).1 - r],
            Fix { p, x: fx, y: fy } => {
                let p = pt(x, p);
                vec![p[0] - fx, p[1] - fy]
            }
            Midpoint { p, line } => {
                let ((a, b), p) = (self.line(x, line), pt(x, p));
                vec![p[0] - (a[0] + b[0]) / 2.0, p[1] - (a[1] + b[1]) / 2.0]
            }
            PointOnCurve { p, curve } => {
                let p = pt(x, p);
                match self.curves[curve] {
                    Curve::Line { .. } => vec![line_dist(self.line(x, curve), p)],
                    _ => {
                        let (c, r) = self.round(x, curve);
                        vec![dist(p, c) - r]
                    }
                }
            }
            Tangent { line, curve } => {
                let (c, r) = self.round(x, curve);
                vec![line_dist(self.line(x, line), c).abs() - r]
            }
            Symmetric { p, q, line } => {
                let ((a, b), p, q) = (self.line(x, line), pt(x, p), pt(x, q));
                let mid = [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0];
                let d = [b[0] - a[0], b[1] - a[1]];
                vec![
                    line_dist((a, b), mid),
                    dot([q[0] - p[0], q[1] - p[1]], d) / norm(d).max(1e-12),
                ]
            }
        }
    }
}

fn status(free: bool) -> Status {
    if free { Status::Under } else { Status::Full }
}
fn pt(x: &[f64], p: usize) -> [f64; 2] {
    [x[2 * p], x[2 * p + 1]]
}
fn dir((a, b): ([f64; 2], [f64; 2])) -> [f64; 2] {
    [b[0] - a[0], b[1] - a[1]]
}
fn dot(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn norm(a: [f64; 2]) -> f64 {
    sqrt(dot(a, a))
}
fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    norm([a[0] - b[0], a[1] - b[1]])
}
/// Signed distance from `p` to the line through `a`, `b` (left is positive).
fn line_dist((a, b): ([f64; 2], [f64; 2]), p: [f64; 2]) -> f64 {
    let d = [b[0] - a[0], b[1] - a[1]];
    cross(d, [p[0] - a[0], p[1] - a[1]]) / norm(d).max(1e-12)
}
fn wrap(a: f64) -> f64 {
    use std::f64::consts::PI;
    let mut a = a % (2.0 * PI);
    if a > PI {
        a -= 2.0 * PI
    } else if a <= -PI {
        a += 2.0 * PI
    }
    a
}
fn max_abs(v: &[f64]) -> f64 {
    v.iter().fold(0.0f64, |m, x| m.max(x.abs()))
}
fn norm2(v: &[f64]) -> f64 {
    v.iter().map(|x| x * x).sum()
}

/// Gaussian elimination with partial pivoting; `b` becomes the solution.
fn gauss(a: &mut [f64], b: &mut [f64], n: usize) {
    for k in 0..n {
        let p = (k..n).fold(k, |p, i| {
            if a[i * n + k].abs() > a[p * n + k].abs() {
                i
            } else {
                p
            }
        });
        if a[p * n + k] == 0.0 {
            continue;
        }
        if p != k {
            for c in 0..n {
                a.swap(k * n + c, p * n + c);
            }
            b.swap(k, p);
        }
        for i in k + 1..n {
            let f = a[i * n + k] / a[k * n + k];
            if f != 0.0 {
                for c in k..n {
                    a[i * n + c] -= f * a[k * n + c];
                }
                b[i] -= f * b[k];
            }
        }
    }
    for k in (0..n).rev() {
        let s: f64 = (k + 1..n).map(|c| a[k * n + c] * b[c]).sum();
        b[k] = if a[k * n + k] == 0.0 {
            0.0
        } else {
            (b[k] - s) / a[k * n + k]
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Constraint::*;

    /// A rough quadrilateral: points 0..4, lines 0..4 around it.
    fn quad() -> Sketch {
        Sketch {
            construction: vec![],
            points: vec![[0.3, -0.2], [9.0, 0.8], [11.0, 6.5], [-0.5, 4.0]],
            curves: (0..4)
                .map(|i| Curve::Line {
                    a: i,
                    b: (i + 1) % 4,
                })
                .collect(),
            constraints: vec![],
        }
    }

    fn close(a: [f64; 2], b: [f64; 2]) -> bool {
        dist(a, b) < 1e-6
    }

    #[test]
    fn rectangle_becomes_fully_constrained() {
        let mut s = quad();
        s.constraints = vec![
            Fix {
                p: 0,
                x: 0.0,
                y: 0.0,
            },
            Horizontal { line: 0 },
            Vertical { line: 1 },
            Horizontal { line: 2 },
            Vertical { line: 3 },
            Distance {
                p: 0,
                q: 1,
                d: 40.0,
            },
            Distance {
                p: 1,
                q: 2,
                d: 20.0,
            },
        ];
        let r = s.solve();
        assert!(r.converged, "{r:?}");
        assert_eq!(r.dof, 0);
        assert!(
            r.point_status
                .iter()
                .chain(&r.curve_status)
                .all(|s| *s == Status::Full)
        );
        assert!(r.redundant.is_empty() && r.conflicting.is_empty());
        assert!(close(s.points[2], [40.0, 20.0]), "{:?}", s.points);
        assert!(close(s.points[3], [0.0, 20.0]));
    }

    #[test]
    fn missing_dimension_leaves_dof_and_marks_entities() {
        let mut s = quad();
        s.constraints = vec![
            Fix {
                p: 0,
                x: 0.0,
                y: 0.0,
            },
            Horizontal { line: 0 },
            Vertical { line: 1 },
            Horizontal { line: 2 },
            Vertical { line: 3 },
            Distance {
                p: 0,
                q: 1,
                d: 40.0,
            },
        ];
        let r = s.solve();
        assert!(r.converged);
        assert_eq!(r.dof, 1); // the height
        assert_eq!(
            r.point_status,
            vec![Status::Full, Status::Full, Status::Under, Status::Under]
        );
        assert_eq!(r.curve_status[0], Status::Full);
        assert_eq!(r.curve_status[1], Status::Under);
    }

    #[test]
    fn redundant_and_conflicting_constraints_are_found() {
        let mut s = quad();
        let base = vec![
            Fix {
                p: 0,
                x: 0.0,
                y: 0.0,
            },
            Horizontal { line: 0 },
            Vertical { line: 1 },
            Horizontal { line: 2 },
            Vertical { line: 3 },
            Distance {
                p: 0,
                q: 1,
                d: 40.0,
            },
            Distance {
                p: 1,
                q: 2,
                d: 20.0,
            },
        ];
        s.constraints = base.clone();
        s.constraints.push(Parallel { l1: 0, l2: 2 }); // implied by the two horizontals
        let r = s.solve();
        assert!(r.converged);
        assert_eq!(r.redundant, vec![7]);
        assert!(r.conflicting.is_empty());

        let mut s = quad();
        s.constraints = base;
        s.constraints.push(Distance {
            p: 2,
            q: 3,
            d: 30.0,
        }); // the top is 40
        let r = s.solve();
        assert!(!r.converged);
        assert!(!r.conflicting.is_empty(), "{r:?}");
    }

    #[test]
    fn circles_arcs_tangents_and_symmetry() {
        // Line 0: y = 10 from x = -20, 40 long. Circle 1 centered at (0,4), tangent to
        // it (so r = 6). Arc 2 centered at (30,0) with the circle's radius. Line 3 goes
        // straight down from the circle center to a point on the circle; points 6 and
        // 7 mirror across line 3.
        let mut s = Sketch {
            construction: vec![],
            points: vec![
                [-20.0, 9.0],
                [21.0, 11.0],
                [0.5, 1.0],
                [30.0, 0.0],
                [38.0, 1.0],
                [31.0, 7.0],
                [3.0, -2.0],
                [-3.0, -2.5],
            ],
            curves: vec![
                Curve::Line { a: 0, b: 1 },
                Curve::Circle { center: 2, r: 3.0 },
                Curve::Arc {
                    center: 3,
                    a: 4,
                    b: 5,
                },
                Curve::Line { a: 2, b: 6 },
            ],
            constraints: vec![
                Fix {
                    p: 0,
                    x: -20.0,
                    y: 10.0,
                },
                Horizontal { line: 0 },
                Distance {
                    p: 0,
                    q: 1,
                    d: 40.0,
                },
                Fix {
                    p: 2,
                    x: 0.0,
                    y: 4.0,
                },
                Tangent { line: 0, curve: 1 },
                Fix {
                    p: 3,
                    x: 30.0,
                    y: 0.0,
                },
                Equal { c1: 1, c2: 2 },
                Vertical { line: 3 },
                PointOnCurve { p: 6, curve: 1 },
                Angle {
                    l1: 0,
                    l2: 3,
                    a: -std::f64::consts::FRAC_PI_2,
                },
                Symmetric {
                    p: 7,
                    q: 5,
                    line: 3,
                },
            ],
        };
        let r = s.solve();
        assert!(r.converged, "{r:?}");
        let Curve::Circle { r: radius, .. } = s.curves[1] else {
            panic!()
        };
        assert!((radius - 6.0).abs() < 1e-6);
        assert!((dist(s.points[4], s.points[3]) - 6.0).abs() < 1e-6); // the arc took the radius
        assert!((dist(s.points[5], s.points[3]) - 6.0).abs() < 1e-6);
        assert!(close(s.points[6], [0.0, -2.0]), "{:?}", s.points[6]);
        let (p5, p7) = (s.points[5], s.points[7]);
        assert!(close([-p7[0], p7[1]], p5), "{p5:?} {p7:?}"); // mirrored across x = 0
        assert_eq!(
            r.point_status[0..4],
            [Status::Full, Status::Full, Status::Full, Status::Full]
        );
        assert_eq!(r.point_status[4], Status::Under); // free to slide around the arc
    }

    #[test]
    fn random_rectangles_satisfy_their_constraints() {
        // Property check with a fixed seed: perturbed starts always reach the target.
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        for _ in 0..50 {
            let (w, h) = (1.0 + 99.0 * rnd(), 1.0 + 99.0 * rnd());
            let mut s = Sketch {
                construction: vec![],
                points: [[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]]
                    .iter()
                    .map(|p| [p[0] + 3.0 * (rnd() - 0.5), p[1] + 3.0 * (rnd() - 0.5)])
                    .collect(),
                curves: (0..4)
                    .map(|i| Curve::Line {
                        a: i,
                        b: (i + 1) % 4,
                    })
                    .collect(),
                constraints: vec![
                    Fix {
                        p: 0,
                        x: 0.0,
                        y: 0.0,
                    },
                    Horizontal { line: 0 },
                    Vertical { line: 1 },
                    Horizontal { line: 2 },
                    Vertical { line: 3 },
                    Distance { p: 0, q: 1, d: w },
                    Distance { p: 1, q: 2, d: h },
                ],
            };
            let r = s.solve();
            assert!(r.converged && r.dof == 0, "{w} {h} {r:?}");
            assert!(close(s.points[2], [w, h]), "{w} {h} {:?}", s.points);
        }
    }

    #[test]
    fn sketch_round_trips_through_json() {
        let mut s = quad();
        s.constraints = vec![Horizontal { line: 0 }, Radius { curve: 0, r: 1.0 }];
        let back: Sketch = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);
    }
}
