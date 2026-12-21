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
/// Conductance to ground from every node with a path to it; keeps floating nodes solvable.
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
    /// Bench supply, CV/CC: `v` behind `r` (pos relative to neg), its output current out of
    /// `pos` capped at `i_max` (A); past the cap it is a constant-current source. It only
    /// sources: pushed above `v` from outside, it draws nothing.
    Supply {
        pos: Node,
        neg: Node,
        v: f64,
        r: f64,
        i_max: f64,
    },
    /// Shockley diode, anode `a`, cathode `k`. Series resistance is modeled by the caller.
    Diode {
        a: Node,
        k: Node,
        is: f64,
        n: f64,
    },
    /// Bipolar transistor, Ebers–Moll transport model (emission coefficient 1, no Early effect).
    /// `pnp` flips every polarity.
    Bjt {
        c: Node,
        b: Node,
        e: Node,
        pnp: bool,
        is: f64,
        bf: f64,
        br: f64,
    },
    /// MOSFET, level-1 square law; drain and source are symmetric, no body diode.
    /// `pmos` flips every polarity; `vth` and `k` are magnitudes.
    Mosfet {
        d: Node,
        g: Node,
        s: Node,
        pmos: bool,
        vth: f64,
        k: f64,
        lambda: f64,
    },
    /// Permanent-magnet DC motor at mechanical steady state: armature resistance `r` (Ω),
    /// torque/back-EMF constant `k` (N·m/A = V·s/rad), viscous friction `b` (N·m·s/rad) and a
    /// load torque `tau` (N·m) opposing the rotation. Current flows `a` → `b`.
    Motor {
        a: Node,
        b: Node,
        r: f64,
        k: f64,
        friction: f64,
        tau: f64,
    },
    /// A load drawing a constant current `i` (A) from `a` to `b`, as a board's regulator and
    /// MCU do; below `LOAD_KNEE` volts it falls off linearly, so an unpowered load draws
    /// nothing and a floating one does not run away.
    Load {
        a: Node,
        b: Node,
        i: f64,
    },
}

/// Voltage under which a [`Element::Load`] stops drawing its full current (V).
pub const LOAD_KNEE: f64 = 0.1;

/// Output current of a CV/CC supply at terminal voltage `vt` and its conductance dI/dVt there.
fn supply(vt: f64, v: f64, r: f64, i_max: f64) -> (f64, f64) {
    let cv = (v - vt) / r;
    if cv > i_max {
        (i_max, 0.0)
    } else if cv < 0.0 {
        (0.0, 0.0)
    } else {
        (cv, -1.0 / r)
    }
}

/// Current of a load at `v` across it and its conductance there.
fn load(v: f64, i: f64) -> (f64, f64) {
    if v < LOAD_KNEE {
        (i * v / LOAD_KNEE, i / LOAD_KNEE)
    } else {
        (i, 0.0)
    }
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
        // Controlling voltages used for linearization, limited between iterations (SPICE pnjlim).
        let mut vd: Vec<[f64; 2]> = self.elements.iter().map(|_| [0.0; 2]).collect();
        let mut converged = false;
        let mut iterations = 0;
        let reference = self.references();
        for it in 1..=200 {
            iterations = it;
            let x = self.newton_step(&vd, &reference);
            // Settled when every node and junction moves less than 1 nV plus 0.1 ppm of the
            // largest voltage in the circuit: nodes held only by GΩ leakage carry rounding noise
            // of ~1e-8 V at the circuit's scale, whatever their own voltage.
            let tol = 1e-9 + 1e-7 * x.iter().fold(0.0, |m: f64, x| m.max(x.abs()));
            let mut settled = true;
            for i in 1..n {
                settled &= (x[i - 1] - v[i]).abs() < tol;
                v[i] = x[i - 1];
            }
            let mut junction_moved = false;
            for (e, d) in self.elements.iter().zip(vd.iter_mut()) {
                let limited = match *e {
                    Element::Diode { a, k, is, n } => [pnjlim(v[a] - v[k], d[0], n * VT, is), 0.0],
                    Element::Bjt {
                        c, b, e, pnp, is, ..
                    } => {
                        let p = polarity(pnp);
                        [
                            pnjlim(p * (v[b] - v[e]), d[0], VT, is),
                            pnjlim(p * (v[b] - v[c]), d[1], VT, is),
                        ]
                    }
                    Element::Mosfet {
                        d: dn, g, s, pmos, ..
                    } => {
                        let p = polarity(pmos);
                        // Gate steps of at most 1 V keep the square law from overshooting.
                        let vgs = p * (v[g] - v[s]);
                        [d[0] + (vgs - d[0]).clamp(-1.0, 1.0), p * (v[dn] - v[s])]
                    }
                    Element::Motor { a, b, .. } | Element::Load { a, b, .. } => [v[a] - v[b], 0.0],
                    // Crossing the off/on knee at `v` stops on it, else CC ↔ off can oscillate.
                    Element::Supply {
                        pos, neg, v: vs, ..
                    } => {
                        let vt = v[pos] - v[neg];
                        [
                            if (vt - vs) * (d[0] - vs) < 0.0 {
                                vs
                            } else {
                                vt
                            },
                            0.0,
                        ]
                    }
                    _ => continue,
                };
                junction_moved |=
                    (limited[0] - d[0]).abs() > tol || (limited[1] - d[1]).abs() > tol;
                *d = limited;
            }
            if !junction_moved && settled && it > 1 {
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

    /// Per node, the node it is referenced to: ground for nodes with a path to it (through any
    /// element terminal), else one anchor per isolated island (a source's `neg` if it has one).
    /// GMIN from an island to an unrelated ground would forward-bias dangling junctions with
    /// picoamps that Newton cannot settle; the island gets a 1 S tie at its anchor instead,
    /// which carries no current, so voltages within it are unchanged.
    fn references(&self) -> Vec<Node> {
        let n = self.nodes.max(1);
        let mut parent: Vec<Node> = (0..n).collect();
        fn find(p: &mut [Node], mut x: Node) -> Node {
            while p[x] != x {
                p[x] = p[p[x]];
                x = p[x];
            }
            x
        }
        for e in &self.elements {
            let t: &[Node] = match e {
                Element::Resistor { a, b, .. }
                | Element::Motor { a, b, .. }
                | Element::Load { a, b, .. } => &[*a, *b],
                Element::Source { pos, neg, .. } | Element::Supply { pos, neg, .. } => {
                    &[*pos, *neg]
                }
                Element::Diode { a, k, .. } => &[*a, *k],
                Element::Bjt { c, b, e, .. } => &[*c, *b, *e],
                // The gate stamps nothing: a net driven only by it is its own island.
                Element::Mosfet { d, s, .. } => &[*d, *s],
            };
            for w in t.windows(2) {
                let (ra, rb) = (find(&mut parent, w[0]), find(&mut parent, w[1]));
                // The smaller root wins, so ground stays its own root.
                parent[ra.max(rb)] = ra.min(rb);
            }
        }
        let mut anchor: Vec<Node> = (0..n).collect();
        for e in self.elements.iter().rev() {
            if let Element::Source { neg, .. } | Element::Supply { neg, .. } = *e {
                let r = find(&mut parent, neg);
                anchor[r] = if r == 0 { 0 } else { neg };
            }
        }
        (0..n).map(|i| anchor[find(&mut parent, i)]).collect()
    }

    fn newton_step(&self, vd: &[[f64; 2]], reference: &[Node]) -> Vec<f64> {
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
            g[i * m + i] += match reference[i + 1] {
                0 => GMIN,
                r if r == i + 1 => 1.0,
                _ => 0.0,
            };
        }
        // Linearized current i0 + Σ g·(v[p] − v[q]) flowing `from` → `to` through the device.
        let stamp_vccs = |from: Node,
                          to: Node,
                          i0: f64,
                          terms: &[(Node, Node, f64)],
                          g: &mut Vec<f64>,
                          rhs: &mut Vec<f64>| {
            for &(p, q, gk) in terms {
                for (row, sign) in [(from, 1.0), (to, -1.0)] {
                    if row == 0 {
                        continue;
                    }
                    if p > 0 {
                        g[(row - 1) * m + (p - 1)] += sign * gk;
                    }
                    if q > 0 {
                        g[(row - 1) * m + (q - 1)] -= sign * gk;
                    }
                }
            }
            stamp_i(from, to, i0, rhs);
        };
        for (e, &[d, d2]) in self.elements.iter().zip(vd) {
            match *e {
                Element::Resistor { a, b, r } => stamp_g(a, b, 1.0 / r, &mut g),
                Element::Source { pos, neg, v, r } => {
                    stamp_g(pos, neg, 1.0 / r, &mut g);
                    stamp_i(neg, pos, v / r, &mut rhs);
                }
                Element::Supply {
                    pos,
                    neg,
                    v,
                    r,
                    i_max,
                } => {
                    // Current neg → pos inside the supply, linearized at vt = d.
                    let (i, gi) = supply(d, v, r, i_max);
                    stamp_g(pos, neg, GMIN - gi, &mut g);
                    stamp_i(neg, pos, i - gi * d, &mut rhs);
                }
                Element::Diode { a, k, is, n } => {
                    let (id, gd) = diode(d, is, n);
                    let gd = gd + GMIN;
                    stamp_g(a, k, gd, &mut g);
                    stamp_i(a, k, id - gd * d, &mut rhs);
                }
                Element::Bjt {
                    c,
                    b,
                    e,
                    pnp,
                    is,
                    bf,
                    br,
                } => {
                    let p = polarity(pnp);
                    let (ic, ib, [cbe, cbc, bbe, bbc]) = bjt(d, d2, is, bf, br);
                    stamp_g(b, e, GMIN, &mut g);
                    stamp_g(b, c, GMIN, &mut g);
                    let i0 = p * (ic - cbe * d - cbc * d2);
                    stamp_vccs(c, e, i0, &[(b, e, cbe), (b, c, cbc)], &mut g, &mut rhs);
                    let i0 = p * (ib - bbe * d - bbc * d2);
                    stamp_vccs(b, e, i0, &[(b, e, bbe), (b, c, bbc)], &mut g, &mut rhs);
                }
                Element::Mosfet {
                    d: dn,
                    g: gate,
                    s,
                    pmos,
                    vth,
                    k,
                    lambda,
                } => {
                    let p = polarity(pmos);
                    // Conduction runs from the higher (for NMOS) terminal: swap so vds ≥ 0.
                    let (dn, s, vgs, vds) = if d2 >= 0.0 {
                        (dn, s, d, d2)
                    } else {
                        (s, dn, d - d2, -d2)
                    };
                    let (id, gm, gds) = mosfet(vgs, vds, vth, k, lambda);
                    stamp_g(dn, s, GMIN, &mut g);
                    let i0 = p * (id - gm * vgs - gds * vds);
                    stamp_vccs(dn, s, i0, &[(gate, s, gm), (dn, s, gds)], &mut g, &mut rhs);
                }
                Element::Motor {
                    a,
                    b,
                    r,
                    k,
                    friction,
                    tau,
                } => {
                    let (i, gm) = motor(d, r, k, friction, tau);
                    stamp_g(a, b, gm, &mut g);
                    stamp_i(a, b, i - gm * d, &mut rhs);
                }
                Element::Load { a, b, i } => {
                    let (il, gl) = load(d, i);
                    stamp_g(a, b, gl + GMIN, &mut g);
                    stamp_i(a, b, il - gl * d, &mut rhs);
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
            Element::Supply {
                pos,
                neg,
                v,
                r,
                i_max,
            } => supply(self.v[pos] - self.v[neg], v, r, i_max).0,
            Element::Diode { a, k, is, n } => diode(self.v[a] - self.v[k], is, n).0,
            Element::Bjt { .. } => self.bjt(e).0,
            Element::Mosfet { .. } => self.mosfet(e),
            Element::Motor {
                a,
                b,
                r,
                k,
                friction,
                tau,
            } => motor(self.v[a] - self.v[b], r, k, friction, tau).0,
            Element::Load { a, b, i } => load(self.v[a] - self.v[b], i).0,
        }
    }

    /// Shaft speed of a motor (rad/s, positive when current flows `a` → `b`): the back-EMF
    /// over `k`. Zero for any other element, and for a stalled motor.
    pub fn speed(&self, e: &Element) -> f64 {
        match *e {
            Element::Motor { a, b, r, k, .. } => {
                let v = self.v[a] - self.v[b];
                (v - self.current(e) * r) / k
            }
            _ => 0.0,
        }
    }

    /// Power dissipated in `e` (W); for a source, in its series resistance.
    pub fn power(&self, e: &Element) -> f64 {
        let v = &self.v;
        let i = self.current(e);
        match *e {
            Element::Resistor { r, .. } | Element::Source { r, .. } => i * i * r,
            // Dissipated in the supply's pass stage: what it delivers minus what reaches the load.
            Element::Supply {
                pos, neg, v: vs, ..
            } => i * (vs - (v[pos] - v[neg])),
            Element::Diode { a, k, .. } => i * (v[a] - v[k]),
            Element::Bjt { c, b, e: em, .. } => {
                let (ic, ib) = self.bjt(e);
                ic * (v[c] - v[em]) + ib * (v[b] - v[em])
            }
            Element::Mosfet { d, s, .. } => i * (v[d] - v[s]),
            Element::Motor { r, .. } => i * i * r, // copper loss; the rest becomes shaft work
            Element::Load { a, b, .. } => i * (v[a] - v[b]),
        }
    }

    /// Collector and base current flowing into the BJT (negative for a conducting PNP).
    fn bjt(&self, e: &Element) -> (f64, f64) {
        let Element::Bjt {
            c,
            b,
            e: em,
            pnp,
            is,
            bf,
            br,
        } = *e
        else {
            return (0.0, 0.0);
        };
        let p = polarity(pnp);
        let v = &self.v;
        let (ic, ib, _) = bjt(p * (v[b] - v[em]), p * (v[b] - v[c]), is, bf, br);
        (p * ic, p * ib)
    }

    /// Current flowing into the MOSFET drain (negative for a conducting PMOS).
    fn mosfet(&self, e: &Element) -> f64 {
        let Element::Mosfet {
            d,
            g,
            s,
            pmos,
            vth,
            k,
            lambda,
        } = *e
        else {
            return 0.0;
        };
        let p = polarity(pmos);
        let v = &self.v;
        let (vgs, vds) = (p * (v[g] - v[s]), p * (v[d] - v[s]));
        if vds >= 0.0 {
            p * mosfet(vgs, vds, vth, k, lambda).0
        } else {
            -p * mosfet(vgs - vds, -vds, vth, k, lambda).0
        }
    }
}

/// Motor current and its slope at terminal voltage `v`. Below the stall voltage `r·tau/k` the
/// load holds the shaft (current `v/r`); above it, `k·i = friction·ω + tau` with `v = i·r + k·ω`.
/// Piecewise linear and continuous at the stall voltage.
fn motor(v: f64, r: f64, k: f64, friction: f64, tau: f64) -> (f64, f64) {
    if v.abs() <= r * tau / k {
        return (v / r, 1.0 / r);
    }
    let den = r * friction + k * k;
    ((v * friction + v.signum() * k * tau) / den, friction / den)
}

fn polarity(flipped: bool) -> f64 {
    if flipped { -1.0 } else { 1.0 }
}

/// NPN-form Ebers–Moll: collector and base currents and their partial derivatives
/// `[∂ic/∂vbe, ∂ic/∂vbc, ∂ib/∂vbe, ∂ib/∂vbc]`.
fn bjt(vbe: f64, vbc: f64, is: f64, bf: f64, br: f64) -> (f64, f64, [f64; 4]) {
    let (ef, er) = (exp((vbe / VT).min(80.0)), exp((vbc / VT).min(80.0)));
    let (gf, gr) = (is * ef / VT, is * er / VT);
    let ibr = is / br * (er - 1.0);
    let ic = is * (ef - er) - ibr;
    let ib = is / bf * (ef - 1.0) + ibr;
    (ic, ib, [gf, -gr - gr / br, gf / bf, gr / br])
}

/// NMOS-form level-1 drain current for `vds` ≥ 0, with transconductance and output conductance.
fn mosfet(vgs: f64, vds: f64, vth: f64, k: f64, lambda: f64) -> (f64, f64, f64) {
    let vov = vgs - vth;
    let clm = 1.0 + lambda * vds;
    if vov <= 0.0 {
        (0.0, 0.0, 0.0)
    } else if vds < vov {
        let core = vov * vds - vds * vds / 2.0;
        (
            k * core * clm,
            k * vds * clm,
            k * (vov - vds) * clm + k * core * lambda,
        )
    } else {
        let core = vov * vov / 2.0;
        (k * core * clm, k * vov * clm, k * core * lambda)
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

/// Solves `a x = b` in place (b becomes x), partial pivoting. Matrix is non-singular thanks to GMIN and island anchors.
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
    fn a_supply_holds_its_voltage_then_limits_its_current() {
        // 12 V, 1 A limit: 100 Ω draws 120 mA at 12 V; 5 Ω would draw 2.4 A, so 1 A at 5 V.
        for (load, v_out, i_out) in [(100.0, 12.0, 0.12), (5.0, 5.0, 1.0)] {
            let mut c = Circuit::default();
            let p = c.add_node();
            let sup = Element::Supply {
                pos: p,
                neg: 0,
                v: 12.0,
                r: 1e-3,
                i_max: 1.0,
            };
            c.elements.push(sup.clone());
            c.elements.push(Element::Resistor {
                a: p,
                b: 0,
                r: load,
            });
            let s = c.solve();
            assert!(s.converged, "{load}");
            assert!((s.v[p] - v_out).abs() < 2e-3, "{load}: {:?}", s.v);
            assert!((s.current(&sup) - i_out).abs() < 1e-4, "{load}");
            assert_kcl(&c, &s);
        }
        // An LED (nonlinear) in CC settles at the limit.
        let mut c = Circuit::default();
        let p = c.add_node();
        let sup = Element::Supply {
            pos: p,
            neg: 0,
            v: 5.0,
            r: 1e-3,
            i_max: 0.02,
        };
        c.elements.push(sup.clone());
        c.elements.push(Element::Diode {
            a: p,
            k: 0,
            is: led_is(2.0, 0.02, 2.0),
            n: 2.0,
        });
        let s = c.solve();
        assert!(
            s.converged && (s.current(&sup) - 0.02).abs() < 1e-6,
            "{:?}",
            s.v
        );
        assert!((s.v[p] - 2.0).abs() < 1e-3, "{:?}", s.v);

        // A 12 V battery across a 5 V supply: the supply does not sink, the node stays at 12 V.
        let mut c = Circuit::default();
        let p = c.add_node();
        let sup = Element::Supply {
            pos: p,
            neg: 0,
            v: 5.0,
            r: 1e-3,
            i_max: 1.0,
        };
        c.elements.push(sup.clone());
        c.elements.push(Element::Source {
            pos: p,
            neg: 0,
            v: 12.0,
            r: 0.1,
        });
        let s = c.solve();
        assert!(s.converged && (s.v[p] - 12.0).abs() < 1e-6, "{:?}", s.v);
        assert_eq!(s.current(&sup), 0.0);
        assert_kcl(&c, &s);
    }

    #[test]
    fn a_load_draws_its_current_and_nothing_unpowered() {
        // 5 V behind 10 Ω into a 50 mA load: 4.5 V across it.
        let mut c = Circuit::default();
        let (p, n) = (c.add_node(), c.add_node());
        c.elements.push(Element::Source {
            pos: p,
            neg: 0,
            v: 5.0,
            r: 10.0,
        });
        c.elements.push(Element::Load {
            a: p,
            b: 0,
            i: 0.05,
        });
        let s = c.solve();
        assert!(s.converged && (s.v[p] - 4.5).abs() < 1e-6, "{:?}", s.v);
        assert_kcl(&c, &s);
        // On its own it sits at 0 V and draws nothing.
        c.elements.push(Element::Load {
            a: n,
            b: 0,
            i: 0.05,
        });
        let s = c.solve();
        assert!(s.converged && s.v[n].abs() < 1e-6, "{:?}", s.v);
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
            assert_kcl(&c, &s);
        }
    }

    /// Current leaving each terminal node into the element.
    fn terminals(e: &Element, s: &Solution) -> Vec<(Node, f64)> {
        let i = s.current(e);
        match *e {
            Element::Resistor { a, b, .. }
            | Element::Diode { a, k: b, .. }
            | Element::Motor { a, b, .. }
            | Element::Load { a, b, .. } => {
                vec![(a, i), (b, -i)]
            }
            Element::Source { pos, neg, .. } | Element::Supply { pos, neg, .. } => {
                vec![(pos, -i), (neg, i)]
            }
            Element::Bjt { c, b, e: em, .. } => {
                let (ic, ib) = s.bjt(e);
                vec![(c, ic), (b, ib), (em, -ic - ib)]
            }
            Element::Mosfet { d, s: src, .. } => vec![(d, i), (src, -i)],
        }
    }

    fn assert_kcl(c: &Circuit, s: &Solution) {
        for node in 1..c.nodes {
            let mut sum = s.v[node] * GMIN;
            for e in &c.elements {
                sum += terminals(e, s)
                    .iter()
                    .filter(|t| t.0 == node)
                    .map(|t| t.1)
                    .sum::<f64>();
            }
            // Junction GMIN shunts are not in `terminals`; they carry ≤ 1e-12 S × a few volts.
            assert!(sum.abs() < 1e-9, "KCL residual {sum} at node {node}");
        }
    }

    fn circuit(nodes: usize) -> Circuit {
        Circuit {
            nodes,
            elements: vec![],
        }
    }

    const NPN: (f64, f64, f64) = (1e-14, 150.0, 4.0);

    #[test]
    fn npn_low_side_switch_saturates() {
        // 5 V → 1 kΩ load → C; base from 5 V via 4.7 kΩ; emitter to ground.
        let mut c = circuit(4);
        let (is, bf, br) = NPN;
        c.elements.push(Element::Source {
            pos: 1,
            neg: 0,
            v: 5.0,
            r: 0.01,
        });
        c.elements.push(Element::Resistor {
            a: 1,
            b: 2,
            r: 1000.0,
        });
        c.elements.push(Element::Resistor {
            a: 1,
            b: 3,
            r: 4700.0,
        });
        c.elements.push(Element::Bjt {
            c: 2,
            b: 3,
            e: 0,
            pnp: false,
            is,
            bf,
            br,
        });
        let s = c.solve();
        assert!(s.converged, "{} iterations", s.iterations);
        assert!(s.v[2] < 0.2, "Vce(sat) {}", s.v[2]);
        assert!((0.6..0.85).contains(&s.v[3]), "Vbe {}", s.v[3]);
        let ic = s.current(&c.elements[3]);
        assert!((0.0048..0.0051).contains(&ic), "{ic}");
        assert_kcl(&c, &s);
    }

    #[test]
    fn npn_active_region_gains_bf() {
        // 10 µA into the base, collector held at 5 V: ic ≈ bf · ib.
        let mut c = circuit(3);
        let (is, bf, br) = NPN;
        c.elements.push(Element::Source {
            pos: 1,
            neg: 0,
            v: 5.0,
            r: 0.01,
        });
        c.elements.push(Element::Source {
            pos: 2,
            neg: 0,
            v: 100.0,
            r: 1e7,
        });
        c.elements.push(Element::Bjt {
            c: 1,
            b: 2,
            e: 0,
            pnp: false,
            is,
            bf,
            br,
        });
        let s = c.solve();
        assert!(s.converged);
        let ic = s.current(&c.elements[2]);
        assert!((ic / 1e-5 - bf).abs() < 2.0, "gain {}", ic / 1e-5);
    }

    #[test]
    fn pnp_high_side_switch() {
        // Emitter at 5 V, base pulled to ground through 10 kΩ, load 470 Ω from C to ground.
        let mut c = circuit(4);
        let (is, bf, br) = NPN;
        c.elements.push(Element::Source {
            pos: 1,
            neg: 0,
            v: 5.0,
            r: 0.01,
        });
        c.elements.push(Element::Resistor {
            a: 3,
            b: 0,
            r: 10_000.0,
        });
        c.elements.push(Element::Resistor {
            a: 2,
            b: 0,
            r: 470.0,
        });
        c.elements.push(Element::Bjt {
            c: 2,
            b: 3,
            e: 1,
            pnp: true,
            is,
            bf,
            br,
        });
        let s = c.solve();
        assert!(s.converged);
        assert!(s.v[2] > 4.8, "load voltage {}", s.v[2]);
        assert!(
            s.current(&c.elements[3]) < -0.01,
            "collector current flows out"
        );
        assert_kcl(&c, &s);
    }

    #[test]
    fn island_without_ground_path_converges() {
        // A grounded 5 V rail, and apart from it a 9 V battery whose + dangles: its - feeds an
        // LED (junction plus series R) back to a resistor that goes nowhere. Only GMIN links
        // the island to ground.
        let mut c = circuit(7);
        c.elements = vec![
            Element::Source {
                pos: 1,
                neg: 0,
                v: 5.0,
                r: 0.1,
            },
            Element::Source {
                pos: 2,
                neg: 3,
                v: 9.0,
                r: 1.5,
            },
            Element::Resistor {
                a: 4,
                b: 5,
                r: 330.0,
            },
            Element::Resistor {
                a: 5,
                b: 6,
                r: 15.0,
            },
            Element::Diode {
                a: 6,
                k: 3,
                is: led_is(3.0, 0.02, 2.0),
                n: 2.0,
            },
        ];
        let s = c.solve();
        assert!(s.converged, "{} iterations", s.iterations);
        assert!((s.v[2] - s.v[3] - 9.0).abs() < 1e-6, "{:?}", s.v);
        // The dangling chain sits at the battery's -: no forward bias from leakage to ground.
        assert!((s.v[6] - s.v[3]).abs() < 1e-6, "{:?}", s.v);
        assert!(c.elements.iter().all(|e| s.current(e).abs() < 1e-9));
        assert_kcl(&c, &s);
    }

    #[test]
    fn idle_h_bridge_outputs_held_by_leakage_converge() {
        // An L298N with every output open: each output hangs between VS and GND on a junction
        // plus 1 GΩ, two motors across the output pairs. Those nodes carry rounding noise well
        // above 1 nV, so only a relative tolerance lets Newton stop.
        let mut c = Circuit {
            nodes: 2,
            elements: vec![Element::Source {
                pos: 1,
                neg: 0,
                v: 6.0,
                r: 0.6,
            }],
        };
        let is = led_is(0.9, 1.0, 2.0);
        let outs: Vec<Node> = (0..4).map(|_| c.add_node()).collect();
        for &out in &outs {
            for (top, bottom) in [(1, out), (out, 0)] {
                let mid = c.add_node();
                c.elements.push(Element::Diode {
                    a: top,
                    k: mid,
                    is,
                    n: 2.0,
                });
                c.elements.push(Element::Resistor {
                    a: mid,
                    b: bottom,
                    r: 1e9,
                });
            }
        }
        for pair in outs.chunks(2) {
            c.elements.push(Element::Motor {
                a: pair[0],
                b: pair[1],
                r: 4.0,
                k: 0.00537,
                friction: 8e-7,
                tau: 0.0,
            });
        }
        let s = c.solve();
        assert!(s.converged, "{} iterations", s.iterations);
        assert!((s.v[outs[0]] - 3.0).abs() < 0.1, "{:?}", s.v);
    }

    #[test]
    fn a_bridge_overrun_by_back_emf_converges() {
        // A bench motor spun faster than the supply can drive it (back-EMF 6.4 V from 6 V): the
        // bridge's conducting switches are reverse-biased, so the motor loop floats on leakage
        // and its rounding noise is ~1e-8 V even where the node itself sits near 0 V.
        let mut c = Circuit {
            nodes: 2,
            elements: vec![Element::Source {
                pos: 1,
                neg: 0,
                v: 6.0,
                r: 0.6,
            }],
        };
        let is = led_is(0.9, 1.0, 2.0);
        let (a, b) = (c.add_node(), c.add_node());
        // Reverse diagonal on: VS → b and a → GND conduct, the other two are open.
        for (top, bottom, r) in [(1, a, 1e9), (a, 0, 0.6), (1, b, 0.6), (b, 0, 1e9)] {
            let mid = c.add_node();
            c.elements.push(Element::Diode {
                a: top,
                k: mid,
                is,
                n: 2.0,
            });
            c.elements.push(Element::Resistor {
                a: mid,
                b: bottom,
                r,
            });
        }
        c.elements.push(Element::Source {
            pos: a,
            neg: b,
            v: -6.4,
            r: 4.0,
        });
        let s = c.solve();
        assert!(s.converged, "{} iterations", s.iterations);
        assert!(
            (s.v[a] - s.v[b] + 6.4).abs() < 1e-3,
            "no current: {:?}",
            s.v
        );
    }

    #[test]
    fn motor_runs_loads_and_stalls() {
        // Small 6 V hobby motor: 3 Ω, k = 5.67 mV·s/rad, 1.19 µN·m·s/rad friction.
        let run = |tau: f64, v: f64| {
            let m = Element::Motor {
                a: 1,
                b: 0,
                r: 3.0,
                k: 0.00567,
                friction: 1.19e-6,
                tau,
            };
            let c = Circuit {
                nodes: 2,
                elements: vec![
                    Element::Source {
                        pos: 1,
                        neg: 0,
                        v,
                        r: 0.01,
                    },
                    m.clone(),
                ],
            };
            let s = c.solve();
            assert!(s.converged);
            (s.current(&m), s.speed(&m))
        };
        let (i, w) = run(0.0, 6.0);
        assert!(
            (0.18..0.22).contains(&i) && (900.0..1000.0).contains(&w),
            "{i} A {w} rad/s"
        );
        // Half the stall torque (k·V/r = 11.3 mN·m): about half the stall current.
        let (i, w) = run(0.0057, 6.0);
        assert!((0.95..1.15).contains(&i) && w > 400.0, "{i} A {w} rad/s");
        let (i, w) = run(0.02, 6.0);
        assert!(
            (i - 6.0 / 3.01).abs() < 1e-3 && w.abs() < 1e-6,
            "stalled: {i} A {w} rad/s"
        );
        let (i, w) = run(0.0, -6.0);
        assert!(i < -0.18 && w < -900.0, "reverse: {i} A {w} rad/s");
    }

    #[test]
    fn mosfets_switch_and_respect_threshold() {
        for (vg, on) in [(5.0, true), (1.0, false)] {
            // NMOS low side: 12 V → 10 Ω → D; gate from an ideal-ish source.
            let mut c = circuit(4);
            c.elements.push(Element::Source {
                pos: 1,
                neg: 0,
                v: 12.0,
                r: 0.01,
            });
            c.elements.push(Element::Resistor {
                a: 1,
                b: 2,
                r: 10.0,
            });
            c.elements.push(Element::Source {
                pos: 3,
                neg: 0,
                v: vg,
                r: 100.0,
            });
            c.elements.push(Element::Mosfet {
                d: 2,
                g: 3,
                s: 0,
                pmos: false,
                vth: 1.5,
                k: 13.0,
                lambda: 0.01,
            });
            let s = c.solve();
            assert!(s.converged, "{} iterations", s.iterations);
            let id = s.current(&c.elements[3]);
            assert_eq!(id > 1.0, on, "vg {vg}: id {id}");
            assert_kcl(&c, &s);
        }
        // PMOS high side: source at 5 V, gate at 0 V → on; load 100 Ω to ground.
        let mut c = circuit(3);
        c.elements.push(Element::Source {
            pos: 1,
            neg: 0,
            v: 5.0,
            r: 0.01,
        });
        c.elements.push(Element::Resistor {
            a: 2,
            b: 0,
            r: 100.0,
        });
        c.elements.push(Element::Mosfet {
            d: 2,
            g: 0,
            s: 1,
            pmos: true,
            vth: 3.0,
            k: 0.7,
            lambda: 0.0,
        });
        let s = c.solve();
        assert!(s.converged);
        assert!(s.v[2] > 4.5, "load {}", s.v[2]);
        assert!(s.current(&c.elements[2]) < -0.04);
        assert_kcl(&c, &s);
    }
}
