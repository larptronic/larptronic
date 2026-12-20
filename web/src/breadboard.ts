// Breadboard insertion: a part pin that lands on a hole is seated there, as a hidden
// `contact` wire the core treats like any other. Geometry lives only here, on the canvas side.
import type { Command, Part, Project, Wire } from './backend/types';
import { modelOf, partDef } from './library';
import { layoutOf, placement, placePt } from './parts';

/** How far (project units) a dropped pin is pulled into the nearest hole. */
const SNAP = 8;

export const isBreadboard = (p: Pick<Part, 'kind'>) => modelOf(p.kind) === 'breadboard';

/** Each part's bus as wires, for net highlighting (the core joins buses itself). */
export const busWires = (parts: Part[]): Wire[] =>
  parts.flatMap((p) => (partDef(p.kind)?.buses ?? []).flatMap((bus) => bus.slice(1).map((pin, i) => ({ id: '', a: `${p.id}.${bus[i]}`, b: `${p.id}.${pin}` }))));

const pinsOf = (p: Part): [string, [number, number]][] => {
  const pl = placement(p);
  return Object.entries(layoutOf(p.kind)?.pins ?? {}).map(([pin, at]) => [pin, placePt(p, at, pl)]);
};

/** `ids` plus every part seated in a breadboard among them: they move together. */
export function carried(project: Project, ids: string[]): Set<string> {
  const out = new Set(ids);
  for (const w of project.wires) if (w.contact && out.has(w.b.split('.')[0])) out.add(w.a.split('.')[0]);
  return out;
}

/**
 * Places `parts` (new, or changed versions of existing ones): unless a breadboard is among them,
 * they shift together so the pin nearest a hole sits in it. Returns the placed parts and the
 * commands that bring the project's contact wires in line with the new geometry.
 */
export function seat(project: Project, parts: Part[]): { parts: Part[]; wires: Command[] } {
  const ids = new Set(parts.map((p) => p.id));
  const others = project.parts.filter((p) => !ids.has(p.id));
  if (!parts.some(isBreadboard)) {
    const holes = others.filter(isBreadboard).flatMap(pinsOf);
    let best: [number, number] | null = null;
    let bd = SNAP;
    for (const p of parts) {
      for (const [, [x, y]] of pinsOf(p)) {
        for (const [, [hx, hy]] of holes) {
          const d = Math.hypot(hx - x, hy - y);
          if (d < bd) [best, bd] = [[hx - x, hy - y], d];
        }
      }
    }
    if (best) parts = parts.map((p) => ({ ...p, x: p.x + best![0], y: p.y + best![1] }));
  }
  const all = [...others, ...parts];
  const hole = new Map<string, string>();
  for (const b of all.filter(isBreadboard)) for (const [pin, [x, y]] of pinsOf(b)) hole.set(`${x},${y}`, `${b.id}.${pin}`);
  const want = new Map<string, string>();
  for (const p of all.filter((q) => !isBreadboard(q))) {
    for (const [pin, [x, y]] of pinsOf(p)) {
      const h = hole.get(`${x},${y}`);
      if (h) want.set(`${p.id}.${pin}`, h);
    }
  }
  const wires: Command[] = [];
  const have = new Set<string>();
  for (const w of project.wires.filter((w) => w.contact)) {
    if (want.get(w.a) === w.b) have.add(w.a);
    else wires.push({ cmd: 'removeWire', id: w.id });
  }
  const stamp = Date.now().toString(36);
  let n = 0;
  for (const [a, b] of want) if (!have.has(a)) wires.push({ cmd: 'addWire', wire: { id: `c${stamp}_${n++}`, a, b, contact: true } });
  return { parts, wires };
}
