// Part library: the same pack files (packs/core) the Rust core embeds, bundled at build time.
// Validation happens in Rust (`lt pack validate`, CI); here the data is trusted.

export interface PartDef {
  schema: number;
  id: string;
  version: string;
  name: string;
  category: string[];
  aliases?: string[];
  pins: { id: string; name?: string; electrical: { kind: 'passive' | 'io' | 'power' | 'ground' } }[];
  model: { kind: 'builtin' | 'script'; id: string; params: Record<string, number>; source?: string };
  visual: { layout: string; color?: string };
  board?: { firmware: 'arduino' | 'micropython'; mcu: string; defines?: string[] };
  mpn?: string[];
}

const files = import.meta.glob<PartDef[]>('../../packs/core/parts/*.json', { eager: true, import: 'default' });
export const PARTS = Object.values(files).flat();
const byKind = new Map(PARTS.flatMap((d) => [d.id, ...(d.aliases ?? [])].map((k) => [k, d] as const)));

// The open project's own components (`user/...` kinds, Rhai behavior); set whenever the project changes.
let userDefs = new Map<string, PartDef>();
export const setProjectComponents = (defs: PartDef[] = []) => (userDefs = new Map(defs.map((d) => [d.id, d])));

/** Resolves a project `kind`: a part id, a legacy alias (`led`, `uno`, ...) or a project component. */
export const partDef = (kind: string) => userDefs.get(kind) ?? byKind.get(kind);
export const modelOf = (kind: string) => partDef(kind)?.model.id ?? '';
export const isBoard = (kind: string) => !!partDef(kind)?.board;
export const isPython = (kind: string) => partDef(kind)?.board?.firmware === 'micropython';
export const sketchFile = (kind: string) => (isPython(kind) ? 'main.py' : 'sketch.ino');
