import type { SimBackend } from './api';
import type { FromWorker, ToWorker } from './protocol';
import type { Action, Command, Project, RunReport } from './types';

type Req = ToWorker extends infer T ? (T extends { id: number } ? Omit<T, 'id'> : never) : never;

/** SimBackend over a module Web Worker running sim-wasm (web build, ADR-015: no SharedArrayBuffer). */
export class WasmBackend implements SimBackend {
  private worker = new Worker(new URL('./worker.ts', import.meta.url), { type: 'module' });
  private nextId = 1;
  private waiting = new Map<number, { resolve: (p: Project) => void; reject: (e: Error) => void }>();
  private frameCb: (r: RunReport) => void = () => {};
  private errorCb: (m: string) => void = () => {};

  constructor() {
    this.worker.onmessage = (ev: MessageEvent<FromWorker>) => {
      const m = ev.data;
      if (m.type === 'frame') this.frameCb(m.report);
      else if (m.type === 'error') this.errorCb(m.message);
      else {
        const w = this.waiting.get(m.id);
        this.waiting.delete(m.id);
        if (m.error !== undefined) w?.reject(new Error(m.error));
        else w?.resolve(m.project!);
      }
    };
  }

  private request(msg: Req): Promise<Project> {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.waiting.set(id, { resolve, reject });
      this.worker.postMessage({ ...msg, id } as ToWorker);
    });
  }

  load(project: Project, firmware: Record<string, Uint8Array>) {
    return this.request({ type: 'load', project, firmware });
  }
  execute(cmd: Command) {
    return this.request({ type: 'execute', cmd });
  }
  undo() {
    return this.request({ type: 'undo' });
  }
  redo() {
    return this.request({ type: 'redo' });
  }
  play() {
    this.worker.postMessage({ type: 'play' } satisfies ToWorker);
  }
  pause() {
    this.worker.postMessage({ type: 'pause' } satisfies ToWorker);
  }
  reset() {
    this.worker.postMessage({ type: 'reset' } satisfies ToWorker);
  }
  setSpeed(value: number) {
    this.worker.postMessage({ type: 'speed', value } satisfies ToWorker);
  }
  inject(part: string, action: Action) {
    this.worker.postMessage({ type: 'inject', part, action } satisfies ToWorker);
  }
  setFirmware(board: string, wasm: Uint8Array) {
    this.worker.postMessage({ type: 'firmware', board, wasm } satisfies ToWorker);
  }
  onFrame(cb: (r: RunReport) => void) {
    this.frameCb = cb;
  }
  onError(cb: (message: string) => void) {
    this.errorCb = cb;
  }
}
