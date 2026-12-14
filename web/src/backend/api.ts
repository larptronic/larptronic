import type { Action, Command, Project, RunReport } from './types';

/** Everything the UI may ask of the simulation core (ADR-001). */
export interface SimBackend {
  /** Loads a project and its firmware (board id → sketch.wasm) and resets the simulation. */
  load(project: Project, firmware: Record<string, Uint8Array>): Promise<Project>;
  /** Applies an edit; the simulation restarts from t = 0 with the new circuit. */
  execute(cmd: Command): Promise<Project>;
  undo(): Promise<Project>;
  redo(): Promise<Project>;
  play(): void;
  pause(): void;
  reset(): void;
  setSpeed(realTimeFactor: number): void;
  inject(part: string, action: Action): void;
  onFrame(cb: (r: RunReport) => void): void;
  onError(cb: (message: string) => void): void;
}

export interface Capabilities {
  tauri: boolean;
  webSerial: boolean;
}

export function capabilities(): Capabilities {
  return {
    tauri: '__TAURI_INTERNALS__' in globalThis,
    webSerial: 'serial' in navigator,
  };
}

export async function createBackend(): Promise<SimBackend> {
  // shortcut: the Tauri backend lands with src-tauri; until then every host uses the worker.
  const { WasmBackend } = await import('./wasm');
  return new WasmBackend();
}
