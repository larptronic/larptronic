// Mirrors of app-core's serde types.
import type { PartDef } from '../library';
// shortcut: hand-written; generate with ts-rs and check for drift in CI once the API grows.

export interface Part {
  id: string;
  kind: string;
  params?: Record<string, number>;
  x: number;
  y: number;
  /** Clockwise quarter turns, degrees (0, 90, 180, 270). */
  rot?: number;
  /** Mirrored left–right before `rot`. */
  flip?: boolean;
}

export interface Wire {
  id: string;
  a: string; // "<part>.<pin>"
  b: string;
  /** Bend points on the canvas (project coordinates), drawing only. */
  points?: [number, number][];
  /** `points` are the whole route, joined by straight (possibly slanted) segments; otherwise auto elbows join them. */
  free?: boolean;
  /** CSS colour chosen by the user; otherwise coloured by net. */
  color?: string;
  /** A pin seated in a breadboard hole, placed from geometry and never drawn. */
  contact?: boolean;
}

export interface Project {
  format: number;
  name: string;
  parts: Part[];
  wires: Wire[];
  probes?: Probe[];
  /** Project-local part definitions (`user/...` kinds) with Rhai behavior. */
  components?: PartDef[];
  /** Ambient temperature for the thermal rules (°C); 25 when absent. */
  ambient_c?: number;
  /** The 3D bench: rigid bodies (m, kg; y up) and joints, some driven by servos or DC motors. */
  mech?: Mech;
}

export type Shape = { box: [number, number, number] } | { cylinder: { radius: number; height: number; axis?: 'x' | 'y' | 'z' } } | { ball: { radius: number } } | { mesh: { positions: number[]; indices: number[] } };

export interface Mech {
  gravity?: [number, number, number];
  bodies: { id: string; shape: Shape; pos: [number, number, number]; mass_kg?: number; fixed?: boolean; friction?: number; rot_deg?: [number, number, number]; reflectance?: number; inertia?: { com: [number, number, number]; kg_m2: [number, number, number, number, number, number] } }[];
  joints?: { id: string; kind?: 'revolute' | 'prismatic' | 'fixed' | 'ball'; a: string; b: string; anchor: [number, number, number]; axis?: [number, number, number]; limits_deg?: [number, number]; limits_mm?: [number, number]; servo?: string; motor?: string; zero_deg?: number; damping?: number }[];
  /** Circuit sensors on the bench: an MPU-6050 on a body, an encoder on a joint. */
  mounts?: { part: string; body?: string; joint?: string }[];
  /** Joint `b` turns `ratio` times as far as joint `a` (negative: the other way). */
  gears?: { a: string; b: string; ratio: number }[];
  /** A multicopter: its battery part and its motors with their propellers (`pos` in the world, pushing up). */
  drone?: {
    battery?: string;
    load_w?: number;
    rotors: { id: string; body: string; pos: [number, number, number]; cw?: boolean; prop_m: number; ct: number; cp: number; kv: number; r_ohm: number; i0_a?: number; i_max_a?: number; j_kg_m2?: number }[];
    /** Points (m from the start) the reference pilot flies to when the bench runs. */
    flight?: { at_s: number; to: [number, number, number] }[];
  };
}

/** An imported URDF: its bench, and what the import left out or changed. */
export interface UrdfImport {
  mech: Mech;
  notes: string[];
}

/** A bench's robot as a URDF: its files (path → text), and what a URDF could not hold. */
export interface UrdfExport {
  files: Record<string, string>;
  notes: string[];
}

/** Drone check: `hover` is null when it cannot hover level, `clearance_mm` when nothing is near a propeller. */
export interface DroneReport {
  mass_kg: number;
  thrust_n: number;
  full_a: number;
  tw: number;
  hover: { throttle: number; rpm: number; current_a: number; power_w: number; battery_v: number; flight_min: number } | null;
  cg_offset_mm: number;
  clearance_mm: number | null;
  warnings: string[];
}

/** Collision check of a bench: overlaps where bodies start, pairs that meet as one joint
 *  moves (`at`: ° or, for a slide, mm), and joints that could not be swept. */
export interface Collisions {
  overlaps: { a: string; b: string; depth_mm: number }[];
  hits: { joint: string; a: string; b: string; at: number; slide: boolean }[];
  skipped: string[];
}

/** Body poses (position, quaternion x y z w), hinge angles, slide travels and touching pairs at the end of the run. */
export interface MechReport {
  bodies: Record<string, { pos: [number, number, number]; quat: [number, number, number, number] }>;
  joints_deg: Record<string, number>;
  joints_mm?: Record<string, number>;
  joints_rpm?: Record<string, number>;
  joints_nm?: Record<string, number>;
  contacts?: [string, string][];
  /** The drone's test flight: where it is (m from its start) and how it answered each step. */
  flight?: {
    offset: [number, number, number];
    throttle: number;
    current_a: number;
    battery_v: number;
    used_mah: number;
    steps: { to: [number, number, number]; rise_s: number | null; overshoot_pct: number; settled_s: number | null; error_m: number }[];
  };
}

/** Voltmeter: endpoint `a` relative to `b` (ground when absent). */
export interface Probe {
  id: string;
  a: string;
  b?: string;
}

export type Command =
  | { cmd: 'addPart'; part: Part }
  | { cmd: 'removePart'; id: string }
  | { cmd: 'addWire'; wire: Wire }
  | { cmd: 'removeWire'; id: string }
  | { cmd: 'updateWire'; wire: Wire }
  | { cmd: 'addProbe'; probe: Probe }
  | { cmd: 'removeProbe'; id: string }
  | { cmd: 'setParam'; part: string; key: string; value: number | null }
  | { cmd: 'movePart'; id: string; x: number; y: number; rot?: number; flip?: boolean }
  | { cmd: 'defineComponent'; def: PartDef }
  | { cmd: 'removeComponent'; kind: string }
  | { cmd: 'setMech'; mech: Mech | null }
  | { cmd: 'setAmbient'; value: number | null }
  | { cmd: 'batch'; cmds: Command[] };

export type Action = { action: 'press' } | { action: 'release' } | { action: 'set'; key: string; value: number } | { action: 'serial'; text: string };

export interface Diagnostic {
  code: string;
  severity: 'info' | 'warning' | 'error';
  entity: string;
  message: string;
  t_ms: number;
}

export interface RunReport {
  t_ms: number;
  /** Board id → ESP-NOW MAC (boards with a radio). */
  radios?: Record<string, string>;
  /** Furthest time reached in this run: the timeline can seek anywhere up to it. */
  end_ms?: number;
  trace_hash: string;
  events: number;
  serial: Record<string, string>;
  diagnostics: Diagnostic[];
  leds_ma: Record<string, number>;
  probes: Record<string, number>;
  supplies: Supply[];
  op: { nets: { pins: string[]; v: number }[]; parts: { id: string; i_ma: number; p_mw: number; tj_c?: number }[] };
  /** Display part id → what its screen shows (absent while nothing has a display). */
  displays?: Record<string, Display>;
  /** Actuator part id → its live state (absent while nothing has an actuator). */
  actuators?: Record<string, Actuator>;
  mech?: MechReport;
}

export type Actuator = { kind: 'servo'; angle_deg: number } | { kind: 'motor'; rpm: number } | { kind: 'tone'; hz: number } | { kind: 'stepper'; angle_deg: number; steps: number };

/** Pixels: `rows` are hex strings, one per row, MSB = leftmost pixel. Text: one string per line. */
export type Display =
  | { kind: 'pixels'; w: number; h: number; on: boolean; rows: string[] }
  | { kind: 'text'; rows: string[]; on: boolean; backlight: boolean };

/** Board rail (`uno.5V`) or battery; batteries add the integrals and the life they imply. */
export interface Supply {
  id: string;
  v: number;
  i_ma: number;
  i_max_ma: number;
  avg_ma?: number;
  charge_mah?: number;
  energy_mwh?: number;
  life_h?: number;
}

/** Fast-mode firmware: a compiled sketch, or the MicroPython interpreter plus `main.py`. */
export interface Firmware {
  wasm: Uint8Array;
  script?: string;
}

/** A regenerated CAD timeline or assembly: each body's volume (mm³) and triangle mesh (mm,
 *  z up), one "feature: message" per failed feature, and for an assembly that regenerated
 *  cleanly the 3D bench it makes. */
export interface CadResult {
  bodies: { name: string; volume: number; positions: number[]; indices: number[] }[];
  errors: string[];
  mech?: Mech;
}
