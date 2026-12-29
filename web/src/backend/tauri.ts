import { Channel, invoke } from '@tauri-apps/api/core';
import type { SimBackend } from './api';
import { cadModule } from './cad';
import type { Action, CadResult, Collisions, Command, DroneReport, Firmware, Mech, Project, RunReport, UrdfExport, UrdfImport } from './types';

/** Tauri IPC is JSON: bytes travel as number arrays. */
const wire = (f: Firmware) => ({ wasm: Array.from(f.wasm), script: f.script });

/** SimBackend over Tauri IPC: the core runs natively in the desktop process. */
export class TauriBackend implements SimBackend {
  private frameCb: (r: RunReport) => void = () => {};
  private errorCb: (m: string) => void = () => {};

  constructor() {
    const frames = new Channel<string>();
    frames.onmessage = (msg) => {
      const data = JSON.parse(msg);
      if ('error' in data) this.errorCb(data.error);
      else this.frameCb(data);
    };
    invoke('subscribe', { frames });
  }

  private project(p: Promise<string>): Promise<Project> {
    return p.then((json) => JSON.parse(json), (e) => Promise.reject(new Error(String(e))));
  }
  private fire(p: Promise<unknown>) {
    p.catch((e) => this.errorCb(String(e)));
  }

  async cad(timeline: string): Promise<CadResult> {
    const native = await invoke<CadResult | null>('cad_regen', { timeline }).catch((e) => Promise.reject(new Error(String(e))));
    return native ?? cadModule(timeline);
  }

  urdf(files: Record<string, Uint8Array>): Promise<UrdfImport> {
    const wireFiles = Object.fromEntries(Object.entries(files).map(([k, v]) => [k, [...v]]));
    return invoke<UrdfImport>('urdf_import', { files: wireFiles }).catch((e) => Promise.reject(new Error(String(e))));
  }

  exportUrdf(mech: Mech, name: string): Promise<UrdfExport> {
    return invoke<UrdfExport>('urdf_export', { mech, name }).catch((e) => Promise.reject(new Error(String(e))));
  }

  collisions(mech: Mech): Promise<Collisions> {
    return invoke<Collisions>('check_collisions', { mech }).catch((e) => Promise.reject(new Error(String(e))));
  }

  drone(project: Project): Promise<DroneReport> {
    return invoke<DroneReport>('check_drone', { project: JSON.stringify(project) }).catch((e) => Promise.reject(new Error(String(e))));
  }

  load(project: Project, firmware: Record<string, Firmware>) {
    const fw = Object.fromEntries(Object.entries(firmware).map(([k, v]) => [k, wire(v)]));
    return this.project(invoke('load', { project: JSON.stringify(project), firmware: fw }));
  }
  execute(cmd: Command) {
    return this.project(invoke('execute', { cmd }));
  }
  undo() {
    return this.project(invoke('history', { redo: false }));
  }
  redo() {
    return this.project(invoke('history', { redo: true }));
  }
  play() {
    this.fire(invoke('control', { op: 'play' }));
  }
  pause() {
    this.fire(invoke('control', { op: 'pause' }));
  }
  reset() {
    this.fire(invoke('control', { op: 'reset' }));
  }
  setSpeed(value: number) {
    this.fire(invoke('control', { op: 'speed', value }));
  }
  inject(part: string, action: Action) {
    this.fire(invoke('inject', { part, action }));
  }
  seek(tMs: number) {
    this.fire(invoke('seek', { tMs }));
  }
  setFirmware(board: string, firmware: Firmware) {
    this.fire(invoke('set_firmware', { board, firmware: wire(firmware) }));
  }
  async compile(source: string, accurate = false, defines: string[] = []) {
    try {
      return new Uint8Array(await invoke<number[]>('compile', { source, accurate, defines }));
    } catch (e) {
      throw new Error(String(e));
    }
  }
  ports() {
    return invoke<string[]>('serial_ports');
  }
  async flash(port: string, image: Uint8Array, esp32: boolean) {
    try {
      await invoke('flash_board', { port, image: [...image], esp32 });
    } catch (e) {
      throw new Error(String(e));
    }
  }
  onFrame(cb: (r: RunReport) => void) {
    this.frameCb = cb;
  }
  onError(cb: (message: string) => void) {
    this.errorCb = cb;
  }
}
