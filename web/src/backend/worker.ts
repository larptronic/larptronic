// Core worker: owns the document (undo log) and the simulation; drives virtual time.
import init, { checkCollisions, checkDrone, Doc, exportUrdf, Sim, Urdf } from '../pkg/sim_wasm.js';
import type { FromWorker, ToWorker } from './protocol';
import type { Firmware, Project } from './types';

const FRAME_MS = 16;
const ready = init();
let doc: Doc | null = null;
let sim: Sim | null = null;
let firmware: Record<string, Firmware> = {};
let t = 0;
let running = false;
let speed = 1;

const post = (m: FromWorker) => postMessage(m);
const project = (): Project => JSON.parse(doc!.projectJson());

function frame() {
  if (!sim) return;
  try {
    post({ type: 'frame', report: JSON.parse(sim.runUntil(t)) });
  } catch (e) {
    running = false;
    post({ type: 'error', message: String(e) });
  }
}

function reset() {
  sim?.free();
  sim = null;
  t = 0;
  if (!doc) return;
  try {
    sim = new Sim(doc.projectJson(), '');
    for (const [board, fw] of Object.entries(firmware)) {
      if (project().parts.some((p) => p.id === board)) sim.addFirmware(board, fw.wasm, fw.script);
    }
  } catch (e) {
    post({ type: 'error', message: String(e) });
    return;
  }
  frame();
}

setInterval(() => {
  if (!running) return;
  t += FRAME_MS * speed;
  frame();
}, FRAME_MS);

onmessage = async (ev: MessageEvent<ToWorker>) => {
  await ready;
  const m = ev.data;
  try {
    switch (m.type) {
      case 'load':
        doc?.free();
        doc = new Doc(JSON.stringify(m.project));
        firmware = m.firmware;
        reset();
        return post({ type: 'reply', id: m.id, project: project() });
      case 'execute':
        doc!.execute(JSON.stringify(m.cmd));
        reset();
        return post({ type: 'reply', id: m.id, project: project() });
      case 'urdf': {
        const robot = new Urdf();
        try {
          for (const [path, bytes] of Object.entries(m.files)) robot.add(path, bytes);
          return post({ type: 'answer', id: m.id, value: JSON.parse(robot.import()) });
        } finally {
          robot.free();
        }
      }
      case 'exportUrdf':
        return post({ type: 'answer', id: m.id, value: JSON.parse(exportUrdf(JSON.stringify(m.mech), m.name)) });
      case 'collisions':
        return post({ type: 'answer', id: m.id, value: JSON.parse(checkCollisions(JSON.stringify(m.mech))) });
      case 'drone':
        return post({ type: 'answer', id: m.id, value: JSON.parse(checkDrone(JSON.stringify(m.project))) });
      case 'undo':
      case 'redo':
        if (m.type === 'undo' ? doc!.undo() : doc!.redo()) reset();
        return post({ type: 'reply', id: m.id, project: project() });
      case 'play':
        running = true;
        return;
      case 'pause':
        running = false;
        return;
      case 'reset':
        return reset();
      case 'speed':
        speed = m.value;
        return;
      case 'firmware':
        firmware[m.board] = m.firmware;
        return reset();
      case 'seek':
        if (!sim) return;
        sim.seek(m.t);
        t = m.t;
        return frame();
      case 'inject':
        sim?.inject(m.part, JSON.stringify(m.action));
        return frame();
    }
  } catch (e) {
    if ('id' in m) post({ type: 'reply', id: m.id, error: String(e) });
    else post({ type: 'error', message: String(e) });
  }
};
