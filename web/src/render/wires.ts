// Wire drawing helpers for the circuit canvas: nets for colouring and highlighting,
// orthogonal routes through bend points, and thick ribbons (WebGL lines are 1 px).
import * as THREE from 'three';
import type { Wire } from '../backend/types';

export type Pt = [number, number];
export type NetKind = 'ground' | 'supply' | 'signal';

const GROUND = /^(GND|VSS|-$)/i;
const SUPPLY = /^(5V|3V3|3\.3V|VIN|VCC|VDD|VBAT|V\+|\+$)/i;

/**
 * Groups pins joined by wires into nets, numbered by first appearance in `wires`.
 * shortcut: only wires join pins, so pins a part ties together internally (a board's
 * two GNDs, breadboard rails) are separate nets here; ask the core when that matters.
 */
export function netsOf(wires: Wire[]): { net: Map<string, number>; kind: NetKind[] } {
  const parent = new Map<string, string>();
  const find = (p: string): string => {
    let r = p;
    while (parent.has(r) && parent.get(r) !== r) r = parent.get(r)!;
    parent.set(p, r);
    return r;
  };
  for (const w of wires) {
    for (const p of [w.a, w.b]) if (!parent.has(p)) parent.set(p, p);
    const [ra, rb] = [find(w.a), find(w.b)];
    if (ra !== rb) parent.set(rb, ra);
  }
  const index = new Map<string, number>();
  const net = new Map<string, number>();
  const kind: NetKind[] = [];
  for (const w of wires) {
    for (const p of [w.a, w.b]) {
      const r = find(p);
      if (!index.has(r)) {
        index.set(r, kind.length);
        kind.push('signal');
      }
      const n = index.get(r)!;
      net.set(p, n);
      const pin = p.slice(p.indexOf('.') + 1);
      // A ground pin wins: a net that is both ground and supply is a short, shown as ground.
      if (GROUND.test(pin)) kind[n] = 'ground';
      else if (SUPPLY.test(pin) && kind[n] === 'signal') kind[n] = 'supply';
    }
  }
  return { net, kind };
}

/**
 * Control points a → bend points → b, joined by elbows. The first leg leaves `a` the
 * way its pin faces (`vertical` for pins on a top or bottom header), so wires from one
 * header fan out instead of running on top of each other; later legs go across first.
 */
export function route(ctrl: Pt[], vertical = false): Pt[] {
  const out: Pt[] = [ctrl[0]];
  for (let i = 1; i < ctrl.length; i++) {
    const [p, q] = [ctrl[i - 1], ctrl[i]];
    if (p[0] !== q[0] && p[1] !== q[1]) out.push(i === 1 && vertical ? [p[0], q[1]] : [q[0], p[1]]);
    out.push(q);
  }
  return out;
}

/** Distance from `p` to the polyline `pts`. */
export function distToPath(pts: Pt[], p: Pt): number {
  let best = Infinity;
  for (let i = 1; i < pts.length; i++) {
    const [a, b] = [pts[i - 1], pts[i]];
    const [dx, dy] = [b[0] - a[0], b[1] - a[1]];
    const len2 = dx * dx + dy * dy;
    const t = len2 ? Math.max(0, Math.min(1, ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2)) : 0;
    best = Math.min(best, Math.hypot(p[0] - a[0] - t * dx, p[1] - a[1] - t * dy));
  }
  return best;
}

/** Triangles for a polyline `w` wide with round joints and caps, at depth `z`. */
export function ribbon(pts: Pt[], w: number, z: number): THREE.BufferGeometry {
  const v: number[] = [];
  const h = w / 2;
  for (let i = 1; i < pts.length; i++) {
    const [[x0, y0], [x1, y1]] = [pts[i - 1], pts[i]];
    const len = Math.hypot(x1 - x0, y1 - y0);
    if (!len) continue;
    const [nx, ny] = [(-(y1 - y0) / len) * h, ((x1 - x0) / len) * h];
    v.push(x0 + nx, y0 + ny, z, x0 - nx, y0 - ny, z, x1 + nx, y1 + ny, z, x1 + nx, y1 + ny, z, x0 - nx, y0 - ny, z, x1 - nx, y1 - ny, z);
  }
  for (const [x, y] of pts) v.push(...disc(x, y, h, z));
  return new THREE.BufferGeometry().setAttribute('position', new THREE.Float32BufferAttribute(v, 3));
}

export function disc(x: number, y: number, r: number, z: number, n = 12): number[] {
  const v: number[] = [];
  for (let k = 0; k < n; k++) {
    const [a0, a1] = [(k / n) * Math.PI * 2, ((k + 1) / n) * Math.PI * 2];
    v.push(x, y, z, x + r * Math.cos(a0), y + r * Math.sin(a0), z, x + r * Math.cos(a1), y + r * Math.sin(a1), z);
  }
  return v;
}

export function discGeometry(x: number, y: number, r: number, z: number): THREE.BufferGeometry {
  return new THREE.BufferGeometry().setAttribute('position', new THREE.Float32BufferAttribute(disc(x, y, r, z), 3));
}
