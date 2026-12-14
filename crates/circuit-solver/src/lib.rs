//! Steady-state DC nodal solver (Newton–Raphson over nodal analysis).
//!
//! Node 0 is ground. Every source has a series resistance, so it is stamped as a
//! Norton equivalent and plain nodal analysis suffices (no MNA branch rows).
//! shortcut: dense Gaussian elimination, O(n³); fine up to a few hundred nodes,
//! switch to sparse LU (faer) and island partitioning when circuits grow (ADR-005).

use libm::{exp, log, sqrt};

pub type Node = usize;

/// Thermal voltage at 300 K.
pub const VT: f64 = 0.025_852;
/// Conductance from every node to ground; keeps floating nodes solvable.
pub const GMIN: f64 = 1e-12;

#[derive(Debug, Clone, PartialEq)]
pub enum Element {
    Resistor {
        a: Node,
        b: Node,
        r: f64,
    },
    /// Voltage source `v` (pos relative to neg) with series resistance `r` > 0.
    Source {
        pos: Node,
        neg: Node,
        v: f64,
        r: f64,
    },
    /// Shockley diode, anode `a`, cathode `k`. Series resistance is modeled by the caller.
    Diode {
        a: Node,
        k: Node,
        is: f64,
        n: f64,
    },
}

#[derive(Debug, Clone, Default)]
pub struct Circuit {
    /// Number of nodes including ground.
    pub nodes: usize,
    pub elements: Vec<Element>,
}

#[derive(Debug, Clone)]
pub struct Solution {
    /// Node voltages, index 0 = ground = 0 V.
    pub v: Vec<f64>,
    pub converged: bool,
    pub iterations: u32,
}

impl Circuit {
    pub fn add_node(&mut self) -> Node {
        self.nodes = self.nodes.max(1) + 1;
        self.nodes - 1
    }

    pub fn solve(&self) -> Solution {
        let n = self.nodes.max(1);
        let mut v = vec![0.0; n];
        // Junction voltages used for linearization; limited between iterations (SPICE pnjlim).
        let mut vd: Vec<f64> = self.elements.iter().map(|_| 0.0).collect();
        let mut converged = false;
        let mut iterations = 0;
        for it in 1..=200 {
            iterations = it;
            let x = self.newton_step(&vd);
            let mut max_dv: f64 = 0.0;
            for i in 1..n {
                max_dv = max_dv.max((x[i - 1] - v[i]).abs());
                v[i] = x[i - 1];
            }
            let mut junction_moved = false;
            for (e, d) in self.elements.iter().zip(vd.iter_mut()) {
                if let Element::Diode { a, k, is, n } = *e {
                    let new = v[a] - v[k];
                    let limited = pnjlim(new, *d, n * VT, is);
                    junction_moved |= (limited - *d).abs() > 1e-9;
                    *d = limited;
                }
            }
            if !junction_moved && max_dv < 1e-9 && it > 1 {
                converged = true;
                break;
            }
        }
        Solution {
            v,
            converged,
            iterations,
        }
    }

    fn newton_step(&self, vd: &[f64]) -> Vec<f64> {
        let m = self.nodes.max(1) - 1;
        let mut g = vec![0.0; m * m];
        let mut rhs = vec![0.0; m];
        let stamp_g = |a: Node, b: Node, cond: f64, g: &mut Vec<f64>| {
            if a > 0 {
                g[(a - 1) * m + (a - 1)] += cond;
            }
            if b > 0 {
                g[(b - 1) * m + (b - 1)] += cond;
            }
            if a > 0 && b > 0 {
                g[(a - 1) * m + (b - 1)] -= cond;
                g[(b - 1) * m + (a - 1)] -= cond;
            }
        };
        // Current `i` flowing from node a into node b through the element.
        let stamp_i = |a: Node, b: Node, i: f64, rhs: &mut Vec<f64>| {
            if a > 0 {
                rhs[a - 1] -= i;
            }
            if b > 0 {
                rhs[b - 1] += i;
            }
        };
        for i in 0..m {
            g[i * m + i] += GMIN;
        }
        for (e, &d) in self.elements.iter().zip(vd) {
            match *e {
                Element::Resistor { a, b, r } => stamp_g(a, b, 1.0 / r, &mut g),
                Element::Source { pos, neg, v, r } => {
                    stamp_g(pos, neg, 1.0 / r, &mut g);
                    stamp_i(neg, pos, v / r, &mut rhs);
                }
                Element::Diode { a, k, is, n } => {
                    let (id, gd) = diode(d, is, n);
                    let gd = gd + GMIN;
                    stamp_g(a, k, gd, &mut g);
                    stamp_i(a, k, id - gd * d, &mut rhs);
                }
            }
        }
        gauss(&mut g, &mut rhs, m);
        rhs
    }
}

impl Solution {
    /// Current through `e`: from `a`→`b` (resistor), out of `pos` into the circuit (source),
    /// anode→cathode (diode).
    pub fn current(&self, e: &Element) -> f64 {
        match *e {
            Element::Resistor { a, b, r } => (self.v[a] - self.v[b]) / r,
            Element::Source { pos, neg, v, r } => (v - (self.v[pos] - self.v[neg])) / r,
            Element::Diode { a, k, is, n } => diode(self.v[a] - self.v[k], is, n).0,
        }
    }
}

/// Diode current and small-signal conductance at junction voltage `v`.
fn diode(v: f64, is: f64, n: f64) -> (f64, f64) {
    let nvt = n * VT;
    let arg = (v / nvt).min(80.0);
    let e = exp(arg);
    (is * (e - 1.0), is * e / nvt)
}

/// Junction voltage limiting (as in SPICE `pnjlim`) to keep Newton from overflowing.
fn pnjlim(vnew: f64, vold: f64, nvt: f64, is: f64) -> f64 {
    let vcrit = nvt * log(nvt / (sqrt(2.0) * is));
    if vnew > vcrit && (vnew - vold).abs() > 2.0 * nvt {
        if vold > 0.0 {
            let arg = 1.0 + (vnew - vold) / nvt;
            if arg > 0.0 {
                vold + nvt * log(arg)
            } else {
                vcrit
            }
        } else {
            nvt * log(vnew / nvt)
        }
    } else {
        vnew
    }
}

/// Solves `a x = b` in place (b becomes x), partial pivoting. Matrix is non-singular thanks to GMIN.
fn gauss(a: &mut [f64], b: &mut [f64], n: usize) {
    for col in 0..n {
        let piv = (col..n)
            .max_by(|&i, &j| a[i * n + col].abs().total_cmp(&a[j * n + col].abs()))
            .unwrap();
        if piv != col {
            for k in 0..n {
                a.swap(col * n + k, piv * n + k);
            }
            b.swap(col, piv);
        }
        let d = a[col * n + col];
        for row in col + 1..n {
            let f = a[row * n + col] / d;
            if f != 0.0 {
                for k in col..n {
                    a[row * n + k] -= f * a[col * n + k];
                }
                b[row] -= f * b[col];
            }
        }
    }
    for row in (0..n).rev() {
        let mut s = b[row];
        for k in row + 1..n {
            s -= a[row * n + k] * b[k];
        }
        b[row] = s / a[row * n + row];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn led_is(vf: f64, i: f64, n: f64) -> f64 {
        i / exp(vf / (n * VT))
    }

    #[test]
    fn divider() {
        let mut c = Circuit {
            nodes: 3,
            elements: vec![],
        };
        c.elements.push(Element::Source {
            pos: 1,
            neg: 0,
            v: 5.0,
            r: 1e-3,
        });
        c.elements.push(Element::Resistor {
            a: 1,
            b: 2,
            r: 1000.0,
        });
        c.elements.push(Element::Resistor {
            a: 2,
            b: 0,
            r: 1000.0,
        });
        let s = c.solve();
        assert!(s.converged);
        assert!((s.v[2] - 2.5).abs() < 1e-3, "{}", s.v[2]);
    }

    #[test]
    fn led_with_220_ohm() {
        let is = led_is(2.0, 0.02, 2.0);
        let mut c = Circuit {
            nodes: 3,
            elements: vec![],
        };
        c.elements.push(Element::Source {
            pos: 1,
            neg: 0,
            v: 5.0,
            r: 25.0,
        });
        c.elements.push(Element::Resistor {
            a: 1,
            b: 2,
            r: 220.0,
        });
        c.elements.push(Element::Diode {
            a: 2,
            k: 0,
            is,
            n: 2.0,
        });
        let s = c.solve();
        assert!(s.converged);
        let i = s.current(&c.elements[2]);
        // (5 - ~1.95) / 245 ≈ 12.4 mA
        assert!((0.011..0.014).contains(&i), "{i}");
        // KCL: source current equals diode current.
        assert!((s.current(&c.elements[0]) - i).abs() < 1e-6);
    }

    #[test]
    fn led_without_resistor_converges_to_high_current() {
        let is = led_is(2.0, 0.02, 2.0);
        let mut c = Circuit {
            nodes: 2,
            elements: vec![],
        };
        c.elements.push(Element::Source {
            pos: 1,
            neg: 0,
            v: 5.0,
            r: 25.0,
        });
        c.elements.push(Element::Diode {
            a: 1,
            k: 0,
            is,
            n: 2.0,
        });
        let s = c.solve();
        assert!(s.converged);
        assert!(s.current(&c.elements[1]) > 0.08);
    }

    #[test]
    fn kcl_on_random_ladders() {
        // Property check without extra deps: deterministic pseudo-random resistor ladders.
        let mut seed = 0x1234_5678_u64;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % 10_000) as f64 + 10.0
        };
        for _ in 0..50 {
            let mut c = Circuit {
                nodes: 1,
                elements: vec![],
            };
            let top = c.add_node();
            c.elements.push(Element::Source {
                pos: top,
                neg: 0,
                v: 5.0,
                r: 1.0,
            });
            let mut prev = top;
            for _ in 0..10 {
                let n = c.add_node();
                c.elements.push(Element::Resistor {
                    a: prev,
                    b: n,
                    r: rnd(),
                });
                c.elements.push(Element::Resistor {
                    a: n,
                    b: 0,
                    r: rnd(),
                });
                prev = n;
            }
            let s = c.solve();
            assert!(s.converged);
            for node in 1..c.nodes {
                let mut sum = -s.v[node] * GMIN;
                for e in &c.elements {
                    let i = s.current(e);
                    match *e {
                        Element::Resistor { a, b, .. } | Element::Diode { a, k: b, .. } => {
                            if a == node {
                                sum -= i
                            }
                            if b == node {
                                sum += i
                            }
                        }
                        Element::Source { pos, neg, .. } => {
                            if pos == node {
                                sum += i
                            }
                            if neg == node {
                                sum -= i
                            }
                        }
                    }
                }
                assert!(sum.abs() < 1e-9, "KCL residual {sum} at node {node}");
            }
        }
    }
}
