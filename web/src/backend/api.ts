import type { Action, CadResult, Collisions, Command, DroneReport, Firmware, Mech, Project, RunReport, UrdfExport, UrdfImport } from './types';

/** Everything the UI may ask of the simulation core (ADR-001). */
export interface SimBackend {
  /** Loads a project and its firmware (board id → firmware) and resets the simulation. */
  load(project: Project, firmware: Record<string, Firmware>): Promise<Project>;
  /** Applies an edit; the simulation restarts from t = 0 with the new circuit. */
  execute(cmd: Command): Promise<Project>;
  undo(): Promise<Project>;
  redo(): Promise<Project>;
  play(): void;
  pause(): void;
  reset(): void;
  setSpeed(realTimeFactor: number): void;
  inject(part: string, action: Action): void;
  /** Goes to `tMs` of virtual time; back by replaying the inputs (an input after it forks the run). */
  seek(tMs: number): void;
  /** Replaces one board's firmware and restarts the simulation. */
  setFirmware(board: string, firmware: Firmware): void;
  /** Compiles a sketch to fast-mode wasm for the board variant `defines`, or with `accurate` to
   *  ATmega328P Intel HEX (desktop only). */
  compile?(source: string, accurate?: boolean, defines?: string[]): Promise<Uint8Array>;
  /** Serial ports to program real boards through (desktop; the web asks the browser instead). */
  ports?(): Promise<string[]>;
  /** Programs a real board on `port`: Intel HEX into an Uno/Nano bootloader, or an ESP32 `.bin`. */
  flash?(port: string, image: Uint8Array, esp32: boolean): Promise<void>;
  /** Regenerates a CAD timeline (its JSON) on the OpenCascade executor: native on a
   *  desktop build that links it, else the Emscripten module when the build includes it. */
  cad?(timeline: string): Promise<CadResult>;
  /** Imports a robot: one `.urdf` among `files` (path → bytes) and the meshes it names. */
  urdf(files: Record<string, Uint8Array>): Promise<UrdfImport>;
  /** The bench's robot, `name`, as a URDF with its meshes. */
  exportUrdf(mech: Mech, name: string): Promise<UrdfExport>;
  /** Bodies of a bench that overlap at the start or meet as a joint moves. */
  collisions(mech: Mech): Promise<Collisions>;
  /** What the project's drone can do: thrust, hover, flight time, faults. */
  drone(project: Project): Promise<DroneReport>;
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
  if (capabilities().tauri) {
    const { TauriBackend } = await import('./tauri');
    return new TauriBackend();
  }
  const { WasmBackend } = await import('./wasm');
  return new WasmBackend();
}
