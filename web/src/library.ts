// Part library: the same pack files (packs/core) the Rust core embeds, bundled at build time.
// Validation happens in Rust (`lt pack validate`, CI); here the data is trusted.

export interface PartDef {
  id: string;
  name: string;
  category: string[];
  aliases?: string[];
  pins: { id: string; name?: string }[];
  model: { kind: 'builtin'; id: string; params: Record<string, number> };
  visual: { layout: string; color?: string };
  board?: { firmware: 'arduino' | 'micropython' };
  mpn?: string[];
}

const files = import.meta.glob<PartDef[]>('../../packs/core/parts/*.json', { eager: true, import: 'default' });
export const PARTS = Object.values(files).flat();
const byKind = new Map(PARTS.flatMap((d) => [d.id, ...(d.aliases ?? [])].map((k) => [k, d] as const)));

/** Resolves a project `kind`: a part id or a legacy alias (`led`, `uno`, ...). */
export const partDef = (kind: string) => byKind.get(kind);
export const modelOf = (kind: string) => partDef(kind)?.model.id ?? '';
export const isBoard = (kind: string) => !!partDef(kind)?.board;
export const isPython = (kind: string) => partDef(kind)?.board?.firmware === 'micropython';
export const sketchFile = (kind: string) => (isPython(kind) ? 'main.py' : 'sketch.ino');
