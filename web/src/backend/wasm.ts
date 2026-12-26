import type { SimBackend } from './api';
import type { FromWorker, ToWorker } from './protocol';
import type { FromCad, ToCad } from './cad.worker';
import type { FromToolchain, ToToolchain } from './toolchain.worker';
import type { Action, CadResult, Command, Firmware, Project, RunReport, UrdfImport } from './types';

type Req = ToWorker extends infer T ? (T extends { id: number } ? Omit<T, 'id'> : never) : never;

/** SimBackend over a module Web Worker running sim-wasm (web build, ADR-015: no SharedArrayBuffer). */
export class WasmBackend implements SimBackend {
  private worker = new Worker(new URL('./worker.ts', import.meta.url), { type: 'module' });
  private nextId = 1;
  private waiting = new Map<number, { resolve: (p: Project) => void; reject: (e: Error) => void }>();
  private robots = new Map<number, (r: UrdfImport) => void>();
  private toolchain: Worker | null = null;
  private builds = new Map<number, { resolve: (w: Uint8Array) => void; reject: (e: Error) => void }>();
  private cadWorker: Worker | null = null;
  private regens = new Map<number, { resolve: (r: CadResult) => void; reject: (e: Error) => void }>();
  /** Download progress of the compiler (0–1), reported while it loads. */
  onCompilerProgress: (fraction: number) => void = () => {};
  private frameCb: (r: RunReport) => void = () => {};
  private errorCb: (m: string) => void = () => {};

  constructor() {
    this.worker.onmessage = (ev: MessageEvent<FromWorker>) => {
      const m = ev.data;
      if (m.type === 'frame') this.frameCb(m.report);
      else if (m.type === 'error') this.errorCb(m.message);
      else if (m.type === 'urdf') {
        this.waiting.delete(m.id);
        this.robots.get(m.id)?.(m.robot);
        this.robots.delete(m.id);
      }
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

  load(project: Project, firmware: Record<string, Firmware>) {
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
  seek(t: number) {
    this.worker.postMessage({ type: 'seek', t } satisfies ToWorker);
  }
  setFirmware(board: string, firmware: Firmware) {
    this.worker.postMessage({ type: 'firmware', board, firmware } satisfies ToWorker);
  }
  compile(source: string, accurate = false, defines: string[] = []): Promise<Uint8Array> {
    // shortcut: no avr-gcc in the browser; the desktop app builds HEX, the web runs prebuilt HEX.
    if (accurate) return Promise.reject(new Error('Accurate-mode builds need avr-gcc: use the desktop app, or load a .hex file.'));
    if (!this.toolchain) {
      this.toolchain = new Worker(new URL('./toolchain.worker.ts', import.meta.url), { type: 'module' });
      this.toolchain.onmessage = (ev: MessageEvent<FromToolchain>) => {
        const m = ev.data;
        if ('progress' in m) return this.onCompilerProgress(m.progress);
        const b = this.builds.get(m.id);
        this.builds.delete(m.id);
        if ('wasm' in m) b?.resolve(m.wasm);
        else b?.reject(new Error(m.error));
      };
    }
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.builds.set(id, { resolve, reject });
      this.toolchain!.postMessage({ id, source, defines } satisfies ToToolchain);
    });
  }
  cad(timeline: string): Promise<CadResult> {
    if (!this.cadWorker) {
      this.cadWorker = new Worker(new URL('./cad.worker.ts', import.meta.url), { type: 'module' });
      this.cadWorker.onmessage = (ev: MessageEvent<FromCad>) => {
        const m = ev.data;
        const r = this.regens.get(m.id);
        this.regens.delete(m.id);
        if ('result' in m) r?.resolve(m.result);
        else r?.reject(new Error(m.error));
      };
    }
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.regens.set(id, { resolve, reject });
      this.cadWorker!.postMessage({ id, timeline } satisfies ToCad);
    });
  }
  urdf(files: Record<string, Uint8Array>): Promise<UrdfImport> {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.robots.set(id, resolve);
      this.waiting.set(id, { resolve: () => {}, reject: (e) => (this.robots.delete(id), reject(e)) });
      this.worker.postMessage({ type: 'urdf', files, id } satisfies ToWorker);
    });
  }
  onFrame(cb: (r: RunReport) => void) {
    this.frameCb = cb;
  }
  onError(cb: (message: string) => void) {
    this.errorCb = cb;
  }
}
