// CAD worker: the OpenCascade executor built with Emscripten (crates/cad-wasm,
// scripts/build-cad-wasm.sh), loaded from <base>/cad/ on the first regeneration. One
// module instance lives in the worker, so an edit reuses its shape cache.
import type { CadResult } from './types';

export type ToCad = { id: number; timeline: string };
export type FromCad = { id: number; result: CadResult } | { id: number; error: string };

type CadModule = {
  stringToNewUTF8(s: string): number;
  UTF8ToString(p: number): string;
  _lt_cad_regen(p: number): number;
  _lt_cad_release(p: number): void;
  _free(p: number): void;
};
let module: Promise<CadModule> | null = null;

onmessage = async (ev: MessageEvent<ToCad>) => {
  const { id, timeline } = ev.data;
  try {
    const url = new URL(`${import.meta.env.BASE_URL}cad/cad.mjs`, self.location.origin).href;
    module ??= import(/* @vite-ignore */ url).then((m) => m.default());
    const cad = await module.catch(() => {
      module = null;
      throw new Error('This web build has no CAD module (scripts/build-cad-wasm.sh); the desktop app runs OpenCascade.');
    });
    const p = cad.stringToNewUTF8(timeline);
    const out = cad._lt_cad_regen(p);
    cad._free(p);
    const result = JSON.parse(cad.UTF8ToString(out)) as CadResult;
    cad._lt_cad_release(out);
    postMessage({ id, result } satisfies FromCad);
  } catch (e) {
    postMessage({ id, error: e instanceof Error ? e.message : String(e) } satisfies FromCad);
  }
};
