// Performance budgets of ARCHITECTURE.md §7.7 that M0 can measure; exits 1 if one is missed.
// Usage: node scripts/perf.mjs <pkg-dir (nodejs sim-wasm)> <lt-binary>
// Node's V8 stands in for the browser's wasm engine.
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { createRequire } from 'node:module';
import { brotliCompressSync } from 'node:zlib';

const [pkgDir, lt] = process.argv.slice(2).map((p) => resolve(p));
const { Sim } = createRequire(import.meta.url)(join(pkgDir, 'sim_wasm.js'));
const results = [];
const check = (name, value, unit, ok, budget) => results.push({ name, value: `${value.toFixed(1)} ${unit}`, budget, ok });

// Uno fast-mode real-time factor, native (lt run) and wasm.
// bench/uno-busy never sleeps: it is the honest figure; the examples mostly wait in delay().
for (const dir of ['bench/uno-busy', 'examples/blink', 'examples/button']) {
  const ex = dir.split('/')[1];
  const native = +execFileSync(lt, ['run', dir, '--for', '10s'], { encoding: 'utf8' }).match(/RTF ([\d.]+)x/)[1];
  check(`Uno RTF native (${ex})`, native, '×', native >= 10, '≥ 10×');
  const stim = join(dir, 'stimuli/default.json');
  const sim = new Sim(readFileSync(join(dir, 'project.json'), 'utf8'), existsSync(stim) ? readFileSync(stim, 'utf8') : '');
  sim.addFirmware('uno', readFileSync(join(dir, '.build/uno.wasm')));
  const t0 = performance.now();
  sim.runUntil(10_000);
  const rtf = 10_000 / (performance.now() - t0);
  check(`Uno RTF wasm (${ex})`, rtf, '×', rtf >= 3, '≥ 3×');
}

// Uno accurate mode (instruction by instruction): the example polls in its main loop, never sleeps.
{
  const dir = 'examples/uno-accurate';
  const native = +execFileSync(lt, ['run', dir, '--for', '10s'], { encoding: 'utf8' }).match(/RTF ([\d.]+)x/)[1];
  check('Uno accurate RTF native', native, '×', native >= 5, '≥ 5×');
  const sim = new Sim(readFileSync(join(dir, 'project.json'), 'utf8'), readFileSync(join(dir, 'stimuli/default.json'), 'utf8'));
  sim.addFirmware('uno', readFileSync(join(dir, 'firmware/uno/firmware.hex')));
  const t0 = performance.now();
  sim.runUntil(10_000);
  const rtf = 10_000 / (performance.now() - t0);
  check('Uno accurate RTF wasm', rtf, '×', rtf >= 2, '≥ 2×');
}

// Edit → diagnostics: rebuild + solve + checks of a 200-part circuit (what an edit costs).
const parts = [{ id: 'uno', kind: 'uno', x: 0, y: 0 }];
const wires = [];
let prev = 'uno.5V';
for (let i = 0; i < 100; i++) {
  parts.push({ id: `r${i}`, kind: 'resistor', x: 0, y: 0 });
  wires.push({ id: `wr${i}`, a: prev, b: `r${i}.1` });
  prev = `r${i}.2`;
  if (i < 99) {
    parts.push({ id: `l${i}`, kind: 'led', x: 0, y: 0 });
    wires.push({ id: `wa${i}`, a: prev, b: `l${i}.A` }, { id: `wk${i}`, a: `l${i}.K`, b: 'uno.GND' });
  }
}
const big = JSON.stringify({ format: 1, name: 'perf', parts, wires });
const times = [];
for (let i = 0; i < 21; i++) {
  const t0 = performance.now();
  const sim = new Sim(big, '');
  JSON.parse(sim.runUntil(0));
  times.push(performance.now() - t0);
  sim.free();
}
times.sort((a, b) => a - b);
const p95 = times[Math.floor(times.length * 0.95) - 1];
check(`edit → diagnostics, ${parts.length} parts (wasm p95)`, p95, 'ms', p95 <= 50, '≤ 50 ms');

// LED without resistor is reported within 100 ms of virtual time.
const nr = JSON.parse(execFileSync(lt, ['run', 'examples/led-no-resistor', '--for', '500ms', '--json'], { encoding: 'utf8' }));
const led = nr.diagnostics.find((d) => d.code === 'LED_OVERCURRENT');
check('LED_OVERCURRENT after wiring (virtual)', led ? led.t_ms : Infinity, 'ms', !!led && led.t_ms <= 100, '≤ 100 ms');

// Core wasm size.
const mb = brotliCompressSync(readFileSync(join(pkgDir, 'sim_wasm_bg.wasm'))).length / 2 ** 20;
check('core wasm (brotli)', mb, 'MB', mb <= 4, '≤ 4 MB');

console.table(results);
process.exit(results.every((r) => r.ok) ? 0 : 1);
