import type { Action, Command, Firmware, Project, RunReport, UrdfImport } from './types';

export type ToWorker =
  | { id: number; type: 'load'; project: Project; firmware: Record<string, Firmware> }
  | { id: number; type: 'execute'; cmd: Command }
  | { id: number; type: 'urdf'; files: Record<string, Uint8Array> }
  | { id: number; type: 'undo' | 'redo' }
  | { type: 'play' | 'pause' | 'reset' }
  | { type: 'speed'; value: number }
  | { type: 'inject'; part: string; action: Action }
  | { type: 'seek'; t: number }
  | { type: 'firmware'; board: string; firmware: Firmware };

export type FromWorker =
  | { type: 'reply'; id: number; project?: Project; error?: string }
  | { type: 'urdf'; id: number; robot: UrdfImport }
  | { type: 'frame'; report: RunReport }
  | { type: 'error'; message: string };
