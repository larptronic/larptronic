import type { FromCad, ToCad } from './cad.worker';
import type { CadResult } from './types';

let worker: Worker | null = null;
let nextId = 1;
const regens = new Map<number, { resolve: (r: CadResult) => void; reject: (e: Error) => void }>();

/** Regenerates a timeline on the OpenCascade module in <base>/cad/: the web build, and
 *  desktop builds without a native OpenCascade (the installers). */
export function cadModule(timeline: string): Promise<CadResult> {
  if (!worker) {
    worker = new Worker(new URL('./cad.worker.ts', import.meta.url), { type: 'module' });
    worker.onmessage = (ev: MessageEvent<FromCad>) => {
      const m = ev.data;
      const r = regens.get(m.id);
      regens.delete(m.id);
      if ('result' in m) r?.resolve(m.result);
      else r?.reject(new Error(m.error));
    };
  }
  const id = nextId++;
  return new Promise((resolve, reject) => {
    regens.set(id, { resolve, reject });
    worker!.postMessage({ id, timeline } satisfies ToCad);
  });
}
