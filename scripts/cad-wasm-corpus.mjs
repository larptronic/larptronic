// Native vs web on the CAD reference corpus (M1b): every part regenerates in the web
// module (target/cad-wasm) to its hand-computed volume, and after its early edit too,
// and each body matches `lt cad` (native) in volume and triangle count.
// Usage: node scripts/cad-wasm-corpus.mjs target/cad-wasm target/release/lt
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

const [modDir, lt] = process.argv.slice(2).map((p) => resolve(p));
const cad = await (await import(join(modDir, 'cad.mjs'))).default();
const regen = (timeline) => {
  const p = cad.stringToNewUTF8(JSON.stringify(timeline));
  const out = cad._lt_cad_regen(p);
  cad._free(p);
  const r = JSON.parse(cad.UTF8ToString(out));
  cad._lt_cad_release(out);
  return r;
};
const dir = 'tests/cad-corpus';
const expected = JSON.parse(readFileSync(join(dir, 'expected.json'), 'utf8'));
const close = (v, w, tol) => Math.abs(v - w) <= tol * Math.abs(w);
let failed = 0;
for (const [file, want] of Object.entries(expected)) {
  const timeline = JSON.parse(readFileSync(join(dir, file), 'utf8'));
  const total = (r) => r.bodies.reduce((s, b) => s + b.volume, 0);
  const t0 = performance.now();
  const web = regen(timeline);
  const ms = performance.now() - t0;
  // `lt cad` prints "body: 7744.549 mm³, 56 triangles" per body.
  const native = execFileSync(lt, ['cad', join(dir, file)], { encoding: 'utf8' })
    .split('\n').filter(Boolean).map((l) => l.match(/^(.+): ([\d.]+) mm³, (\d+) triangles$/));
  const same = native.length === web.bodies.length && native.every((m, i) => m
    && m[1] === web.bodies[i].name && Math.abs(+m[2] - web.bodies[i].volume) < 1e-3
    && +m[3] === web.bodies[i].indices.length / 3);
  for (const [k, v] of Object.entries(want.edit)) timeline.params.exprs[k] = v;
  const edited = regen(timeline);
  const ok = web.errors.length === 0 && edited.errors.length === 0 && same
    && close(total(web), want.volume, 1e-6) && close(total(edited), want.edited_volume, 1e-6);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${file} ${total(web).toFixed(3)} → ${total(edited).toFixed(3)} mm³, ${ms.toFixed(0)} ms${same ? '' : ' (differs from native)'}${[...web.errors, ...edited.errors].map((e) => `\n     ${e}`).join('')}`);
}
if (failed) {
  console.error(`${failed} parts failed`);
  process.exit(1);
}
