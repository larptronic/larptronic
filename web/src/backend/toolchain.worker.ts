// Toolchain worker (ADR-014): clang/lld compiled to WebAssembly (@yowasp/clang), loaded on first
// build (~27 MB compressed, then served from the HTTP cache). Same flags as the desktop sidecar.
import flags from '../../../toolchain/flags.json';
import arduinoH from '../../../toolchain/include/Arduino.h?raw';
import mathH from '../../../toolchain/include/math.h?raw';
import sleepH from '../../../toolchain/include/avr/sleep.h?raw';
import runtimeCpp from '../../../toolchain/runtime/arduino.cpp?raw';

// toolchain/libraries/*.h (Wire, displays), keyed by file name.
const libraries = Object.fromEntries(
  Object.entries(import.meta.glob('../../../toolchain/libraries/*.h', { query: '?raw', import: 'default', eager: true }) as Record<string, string>).map(([path, text]) => [path.split('/').pop()!, text]),
);

export type ToToolchain = { id: number; source: string; defines: string[] };
export type FromToolchain =
  | { id: number; wasm: Uint8Array }
  | { id: number; error: string }
  | { progress: number };

onmessage = async (ev: MessageEvent<ToToolchain>) => {
  const { id, source, defines } = ev.data;
  let stderr = '';
  try {
    const { commands } = await import('@yowasp/clang');
    const files = { 'sketch.ino': source, include: { 'Arduino.h': arduinoH, 'math.h': mathH, avr: { 'sleep.h': sleepH } }, libraries, runtime: { 'arduino.cpp': runtimeCpp } };
    const args = [...flags.compile, '-Iinclude', '-Ilibraries', ...defines.map((d) => `-D${d}`), '-x', 'c++', 'sketch.ino', '-x', 'none', 'runtime/arduino.cpp', ...flags.link, '-o', 'sketch.wasm'];
    const out = await commands['clang++'](args, files, {
      stderr: (bytes: Uint8Array | null) => bytes && (stderr += new TextDecoder().decode(bytes)),
      fetchProgress: ({ totalLength, doneLength }: { totalLength: number; doneLength: number }) => postMessage({ progress: totalLength ? doneLength / totalLength : 0 } satisfies FromToolchain),
    });
    const wasm = out?.['sketch.wasm'];
    if (!(wasm instanceof Uint8Array)) throw new Error('compiler produced no output');
    postMessage({ id, wasm } satisfies FromToolchain, { transfer: [wasm.buffer] });
  } catch (e) {
    postMessage({ id, error: stderr.trim() || String(e) } satisfies FromToolchain);
  }
};
