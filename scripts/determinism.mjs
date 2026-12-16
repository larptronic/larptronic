// Cross-target determinism check (ADR-016): every example must produce the identical
// RunReport natively (`lt run --json`) and in WebAssembly (sim-wasm under Node).
// Usage: node scripts/determinism.mjs <pkg-dir> <lt-binary>
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { createRequire } from 'node:module';

const [pkgDir, lt] = process.argv.slice(2).map((p) => resolve(p));
const { Sim } = createRequire(import.meta.url)(join(pkgDir, 'sim_wasm.js'));
const DURATION_MS = 2000;
let failed = 0;

for (const name of readdirSync('examples')) {
  const dir = join('examples', name);
  const native = JSON.parse(execFileSync(lt, ['run', dir, '--for', `${DURATION_MS}ms`, '--json'], { encoding: 'utf8' }));
  const stimPath = join(dir, 'stimuli/default.json');
  const project = JSON.parse(readFileSync(join(dir, 'project.json'), 'utf8'));
  const sim = new Sim(JSON.stringify(project), existsSync(stimPath) ? readFileSync(stimPath, 'utf8') : '');
  for (const part of project.parts) {
    const wasm = join(dir, '.build', `${part.id}.wasm`);
    const script = join(dir, 'firmware', part.id, 'main.py');
    const hex = join(dir, 'firmware', part.id, 'firmware.hex');
    if (existsSync(hex)) sim.addFirmware(part.id, readFileSync(hex));
    else if (existsSync(script)) sim.addFirmware(part.id, readFileSync('toolchain/micropython/micropython.wasm'), readFileSync(script, 'utf8'));
    else if (existsSync(wasm)) sim.addFirmware(part.id, readFileSync(wasm));
  }
  const web = JSON.parse(sim.runUntil(DURATION_MS));
  // §4.7: a rewind replays to the same state.
  sim.seek(DURATION_MS / 3);
  const replayed = JSON.parse(sim.runUntil(DURATION_MS));
  const same = JSON.stringify(native) === JSON.stringify(web) && JSON.stringify(web) === JSON.stringify(replayed);
  console.log(`${same ? 'ok  ' : 'FAIL'} ${name} ${native.trace_hash} ${web.trace_hash}`);
  if (!same) {
    failed++;
    console.log(' native:', JSON.stringify(native), '\n web:   ', JSON.stringify(web));
  }
}
process.exit(failed ? 1 : 0);
