import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { Analysis } from './Analysis';
import { capabilities, createBackend, type SimBackend } from './backend/api';
import type { CadResult, Collisions, DroneReport } from './backend/types';
import type { Command, Firmware, Mech, Part, Project, RunReport, Wire } from './backend/types';
import { seat } from './breadboard';
import { ComponentEditor, NEW_COMPONENT } from './ComponentEditor';
import { Icon } from './icons';
import { Button, Checkbox, CodeEditor, FileButton, NumberInput, Select, TextInput } from './widgets';
import { MechEditor, mechGroup, moveGroup, NEW_MECH } from './MechEditor';
import { isBoard, isPython, modelOf, partDef, PARTS, setProjectComponents, sketchFile } from './library';
import { layoutOf, placement, thumbOf } from './parts';
import type { PartDef } from './library';
import { BenchView } from './render/BenchView';
import { CircuitView } from './render/CircuitView';
import { netsOf } from './render/wires';
import { folder, fromFiles, isHex, opfs, toFiles, unzip, zip, type Files } from './storage';
import {
  ACCENT_PRESETS,
  THEMES,
  applyTheme,
  loadCustomTheme,
  loadThemePref,
  parseTheme,
  resolveTheme,
  saveCustomTheme,
  saveThemePref,
  systemDarkQuery,
  type Theme,
  type ThemeChoice,
  type ThemePref,
} from './theme';

const BASE = import.meta.env.BASE_URL;
/** Parameters the user changes while the simulation runs (injected, not saved). */
const LIVE: Record<string, { key: string; label: string; min: number; max: number; log?: boolean }[]> = {
  pot: [{ key: 'pos', label: 'Turn knob (live)', min: 0, max: 1 }],
  psu: [
    { key: 'v', label: 'Voltage, 0–30 V (live)', min: 0, max: 30 },
    { key: 'i_lim', label: 'Current limit, 0–10 A (live)', min: 0, max: 10 },
  ],
  multimeter: [{ key: 'mode', label: 'Measure (live)', min: 0, max: 1 }],
  switch: [{ key: 'on', label: 'Switch on (live)', min: 0, max: 1 }],
  spdt: [{ key: 'on', label: 'Slide to 2 (live)', min: 0, max: 1 }],
  ldr: [{ key: 'lux', label: 'Light, 1–100k lux (live)', min: 1, max: 100_000, log: true }],
  ntc: [{ key: 'temp_c', label: 'Temperature, −20–120 °C (live)', min: -20, max: 120 }],
  lm75: [{ key: 'temp_c', label: 'Temperature, −55–125 °C (live)', min: -55, max: 125 }],
  servo: [{ key: 'load_nm', label: 'Load torque, 0–0.3 N·m (live)', min: 0, max: 0.3 }],
  dc_motor: [{ key: 'load_nm', label: 'Load torque, 0–0.5 N·m (live)', min: 0, max: 0.5 }],
  keypad: [{ key: 'key', label: 'Press key 1–16, 0 = none (live)', min: 0, max: 16 }],
  ds3231: [{ key: 'temp_c', label: 'Temperature, −40–85 °C (live)', min: -40, max: 85 }],
};
const PARAM_LABELS: Record<string, string> = { ohms: 'Resistance (Ω)', watts: 'Power rating (W)', vf: 'Forward voltage (V)', if_ref: 'Reference current (A)', n: 'Ideality', rs: 'Series R (Ω)', if_max: 'Max current (A)', pos: 'Position (0–1)', vr_max: 'Max reverse voltage (V)', vz: 'Zener voltage (V)', iz_ref: 'Zener test current (A)', rz: 'Zener impedance (Ω)', p_max: 'Max power (W)', on: 'On (0/1)', v: 'Voltage (V)', r_int: 'Internal resistance (Ω)', i_lim: 'Current limit (A)', i_max: 'Max current (A)', r10: 'Resistance at 10 lux (Ω)', gamma: 'Gamma', r_dark: 'Dark resistance (Ω)', lux: 'Light (lux)', r25: 'Resistance at 25 °C (Ω)', beta: 'Beta (K)', temp_c: 'Temperature (°C)', bf: 'Forward gain β', br: 'Reverse gain', vbe: 'Vbe at ref. current (V)', ic_ref: 'Ref. collector current (A)', ic_max: 'Max collector current (A)', vth: 'Threshold voltage (V)', k: 'Transconductance k (A/V²)', lambda: 'Channel-length modulation (1/V)', vgs_max: 'Max |Vgs| (V)', id_max: 'Max drain current (A)', accurate: 'Accurate mode', sketch: 'Arduino C++ sketch', addr: 'I2C address (decimal)', r_load: 'Supply load (Ω)', v_min: 'Min supply (V)', v_max: 'Max supply (V)', us_min: 'Pulse at 0° (µs)', us_max: 'Pulse at full range (µs)', range_deg: 'Range (°)', deg_per_s: 'Speed (°/s)', torque_nm: 'Stall torque (N·m)', load_nm: 'Load torque (N·m)', r_stall: 'Stall load (Ω)', r: 'Winding resistance (Ω)', friction: 'Friction (N·m·s)', gear: 'Gear ratio', vih: 'Input high threshold (V)', r_in: 'Input resistance (Ω)', r_shunt: 'Shunt resistance (Ω)', mode: 'Start mode (0 = volts, 1 = amps)', r_en: 'Enable pull-up (Ω)', vsat: 'Saturation drop at 1 A (V)', r_on: 'On resistance (Ω)', distance_cm: 'Distance (cm)', motion: 'Motion', hold_s: 'Hold time (s)', vil: 'Input low threshold (V)', r_out: 'Output resistance (Ω)', common_anode: 'Common anode', vf_r: 'Red forward voltage (V)', vf_g: 'Green forward voltage (V)', vf_b: 'Blue forward voltage (V)', active_low: 'Active low input', r_coil: 'Coil resistance (Ω)', r_contact: 'Contact resistance (Ω)', i_contact_max: 'Max contact current (A)', pressure_hpa: 'Pressure (hPa)', ax: 'Acceleration X (g)', ay: 'Acceleration Y (g)', az: 'Acceleration Z (g)', gx: 'Rotation X (°/s)', gy: 'Rotation Y (°/s)', gz: 'Rotation Z (°/s)', humidity: 'Relative humidity (%)', dht11: 'DHT11 data format', start_ms: 'Min start pulse (ms)', offset_v: 'Output at 0 °C (V)', steps_per_rev: 'Full steps per turn', max_rpm: 'Max speed (rpm)', start_unix: 'Start time (Unix s, UTC)', key: 'Pressed key (0 = none, 1–16)', x: 'Stick X (0–1)', y: 'Stick Y (0–1)', pressed: 'Pressed', position: 'Position (detents)', moisture: 'Moisture (%)', threshold: 'Wet threshold (%)', level_mm: 'Water level (mm)', hz: 'Tone (Hz)' };
/** On/off parameters, shown as checkboxes. */
const FLAGS = new Set(['on', 'accurate', 'sketch', 'motion', 'common_anode', 'active_low', 'dht11', 'pressed']);
/** Starting point for a board that has no sketch yet. */
const TEMPLATE: Record<string, string> = {
  arduino: 'void setup() {\n  pinMode(LED_BUILTIN, OUTPUT);\n}\n\nvoid loop() {\n  digitalWrite(LED_BUILTIN, HIGH);\n  delay(500);\n  digitalWrite(LED_BUILTIN, LOW);\n  delay(500);\n}\n',
  micropython: 'from machine import Pin\nimport time\n\nled = Pin(2, Pin.OUT)\nwhile True:\n    led.value(not led.value())\n    time.sleep_ms(500)\n',
};
const title = (s: string) => s[0].toUpperCase() + s.slice(1);
const DRAG_TYPE = 'application/x-larptronic-kind';
/** A new part id: boards take their short name (uno, esp32, then uno_2…); other parts are numbered (led1…). */
const freshId = (kind: string, taken: Set<string>) => {
  const board = isBoard(kind);
  const prefix = kind.startsWith('user/') ? kind.slice(5) : board ? (partDef(kind)?.aliases?.[0] ?? 'board') : modelOf(kind);
  let n = 1;
  let id = board ? prefix : `${prefix}1`;
  while (taken.has(id)) id = board ? `${prefix}_${++n}` : `${prefix}${++n}`;
  return id;
};
const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));
const savedNumber = (key: string, fallback: number, lo: number, hi: number) => {
  try {
    const v = Number(localStorage.getItem(key));
    return Number.isFinite(v) && v > 0 ? clamp(v, lo, hi) : fallback;
  } catch {
    return fallback;
  }
};
/** Side panels stay as the user left them; open unless stored as 0. */
const savedOpen = (side: 'left' | 'right') => {
  try {
    return localStorage.getItem(`larptronic.open.${side}`) !== '0';
  } catch {
    return true;
  }
};
const saveNumber = (key: string, value: number) => {
  try {
    localStorage.setItem(key, String(Math.round(value)));
  } catch {
    // storage unavailable: the size still applies for this session
  }
};

async function fetchOk(url: string) {
  const r = await fetch(url);
  if (!r.ok) throw new Error(`${url}: ${r.status}`);
  return r;
}

/** Bundled examples are served flat (`<board>.ino`/`.py`, `<board>.wasm`); map them onto the project tree. */
async function exampleFiles(name: string): Promise<Files> {
  const dir = `${BASE}examples/${name}/`;
  const json = new Uint8Array(await (await fetchOk(`${dir}project.json`)).arrayBuffer());
  const files: Files = { 'project.json': json };
  for (const part of (JSON.parse(new TextDecoder().decode(json)) as Project).parts.filter((x) => isBoard(x.kind))) {
    // Accurate-mode examples ship HEX only; a missing file may come back as index.html, so check it.
    const hex = await fetch(`${dir}${part.id}.hex`);
    const bytes = hex.ok ? new Uint8Array(await hex.arrayBuffer()) : undefined;
    if (isHex(bytes)) {
      files[`firmware/${part.id}/firmware.hex`] = bytes!;
      continue;
    }
    // Ask only for files that exist: static hosts may answer a missing path with index.html.
    const py = isPython(part);
    const wanted = [[`${part.id}.${py ? 'py' : 'ino'}`, `firmware/${part.id}/${sketchFile(part)}`]];
    if (!py) wanted.push([`${part.id}.wasm`, `.build/${part.id}.wasm`]);
    for (const [url, path] of wanted) {
      const r = await fetch(dir + url);
      if (r.ok) files[path] = new Uint8Array(await r.arrayBuffer());
    }
  }
  return files;
}

const desktop = '__TAURI_INTERNALS__' in globalThis;


// The MicroPython interpreter (~0.5 MB) is an app asset, fetched once when a Python board appears.
let interpreter: Promise<Uint8Array> | null = null;
const micropython = () =>
  (interpreter ??= fetchOk(`${BASE}micropython.wasm`).then(async (r) => new Uint8Array(await r.arrayBuffer())).catch((e) => {
    interpreter = null;
    throw e;
  }));

/** Breadboard jumper colours offered for wires. */
const WIRE_COLORS: [string, string][] = [
  ['Red', '#e5484d'],
  ['Orange', '#f76b15'],
  ['Yellow', '#ffc53d'],
  ['Green', '#30a46c'],
  ['Blue', '#0090ff'],
  ['Purple', '#8e4ec6'],
  ['White', '#f0f0f0'],
  ['Grey', '#8b8d98'],
];

export function App() {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const viewRef = useRef<CircuitView | null>(null);
  const benchCanvas = useRef<HTMLCanvasElement>(null);
  const benchRef = useRef<BenchView | null>(null);
  const [view, setView] = useState<'circuit' | 'bench' | 'cad'>('circuit');
  const [cad, setCad] = useState<{ name: string; result?: CadResult; error?: string }>();
  const outRef = useRef<HTMLPreElement>(null);
  const [backend, setBackend] = useState<SimBackend | null>(null);
  const [examples, setExamples] = useState<string[]>([]);
  const [saved, setSaved] = useState<string[]>([]);
  const [source, setSource] = useState('example:button');
  const [folderPath, setFolderPath] = useState<string | null>(null);
  const firmwareRef = useRef<Record<string, Uint8Array>>({});
  // Boards running HEX firmware in accurate mode (shown in the inspector).
  const [accurate, setAccurate] = useState<string[]>([]);
  const setFirmwareBytes = (fw: Record<string, Uint8Array>) => {
    firmwareRef.current = fw;
    setAccurate(Object.keys(fw).filter((b) => isHex(fw[b])));
  };
  const [project, setProject] = useState<Project | null>(null);
  const [report, setReport] = useState<RunReport | null>(null);
  // Sketch (or main.py) per board id; boards without an entry show the template.
  const [sketches, setSketches] = useState<Record<string, string>>({});
  const [codeBoard, setCodeBoard] = useState<string | null>(null);
  const [filter, setFilter] = useState('');
  const [themePref, setThemePref] = useState<ThemePref>(loadThemePref);
  const [customTheme, setCustomTheme] = useState<Theme | null>(loadCustomTheme);
  const [systemDark, setSystemDark] = useState(() => systemDarkQuery().matches);
  const [themeOpen, setThemeOpen] = useState(false);
  const [themeError, setThemeError] = useState('');
  const [leftWidth, setLeftWidth] = useState(() => savedNumber('larptronic.width.left', 220, 160, 460));
  const [rightWidth, setRightWidth] = useState(() => savedNumber('larptronic.width.right', 340, 280, 680));
  const [resizing, setResizing] = useState<'left' | 'right' | null>(null);
  const [leftOpen, setLeftOpen] = useState(() => savedOpen('left'));
  const [rightOpen, setRightOpen] = useState(() => savedOpen('right'));
  const togglePanel = (side: 'left' | 'right') => {
    const [open, set] = side === 'left' ? [leftOpen, setLeftOpen] : [rightOpen, setRightOpen];
    set(!open);
    saveNumber(`larptronic.open.${side}`, open ? 0 : 1);
  };
  const [dragOver, setDragOver] = useState(false);
  const theme = resolveTheme(themePref.choice, customTheme, systemDark);
  const [running, setRunning] = useState(false);
  const [speed, setSpeed] = useState(1);
  // Selected parts; the inspector shows one, the canvas tools act on all.
  const [selection, setSelection] = useState<string[]>([]);
  const selected = selection.length === 1 ? selection[0] : null;
  const setSelected = (id: string | null) => setSelection(id ? [id] : []);
  const [selWire, setSelWire] = useState<string | null>(null);
  const [monitor, setMonitor] = useState('');
  const [loaded, setLoaded] = useState('');
  const [tab, setTab] = useState<'serial' | 'sketch' | 'analysis' | 'component' | 'bench'>('serial');
  const [editingMech, setEditingMech] = useState<Mech | null>(null);
  // Body picked in the 3D bench, and the body the bench editor opens at.
  const [benchSel, setBenchSel] = useState<string | null>(null);
  const [mechFocus, setMechFocus] = useState<string | undefined>();
  const editMech = (focus?: string) => (setEditingMech(mech ?? NEW_MECH), setMechFocus(focus), setTab('bench'));
  const [editing, setEditing] = useState<PartDef | null>(null);
  const [error, setError] = useState('');
  const [flashing, setFlashing] = useState('');
  const [ports, setPorts] = useState<string[]>([]);
  const [port, setPort] = useState('');
  const [notice, setNotice] = useState('');
  // Live control values (switch/pot/ldr/ntc), injected into the running sim but not saved in the project.
  const [live, setLive] = useState<Record<string, number>>({});
  const runningRef = useRef(running);
  runningRef.current = running;
  useLayoutEffect(() => {
    applyTheme(theme, themePref.accent);
  }, [theme, themePref.accent]);
  // Palette thumbnails are painted from the theme's CSS, so they are redrawn after it is applied.
  const [thumbRev, setThumbRev] = useState(0);
  useEffect(() => {
    viewRef.current?.setTheme();
    benchRef.current?.setTheme();
    setThumbRev((r) => r + 1);
  }, [theme, themePref.accent]);
  const [peek, setPeek] = useState<{ def: PartDef; top: number; left: number } | null>(null);
  useEffect(() => {
    const mq = systemDarkQuery();
    const onSystemChange = (e: MediaQueryListEvent) => setSystemDark(e.matches);
    mq.addEventListener('change', onSystemChange);
    return () => mq.removeEventListener('change', onSystemChange);
  }, []);
  useEffect(() => saveNumber('larptronic.width.left', leftWidth), [leftWidth]);
  useEffect(() => saveNumber('larptronic.width.right', rightWidth), [rightWidth]);
  useEffect(() => {
    if (!themeOpen) return;
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && setThemeOpen(false);
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [themeOpen]);
  const chooseTheme = (choice: ThemeChoice) => {
    const next = { ...themePref, choice };
    setThemePref(next);
    saveThemePref(next);
    setThemeError('');
  };
  const chooseAccent = (accent?: string) => {
    const next = { ...themePref, accent };
    setThemePref(next);
    saveThemePref(next);
  };
  const uploadTheme = async (file: File | undefined) => {
    if (!file) return;
    try {
      const parsed = parseTheme(await file.text());
      saveCustomTheme(parsed);
      setCustomTheme(parsed);
      const next = { ...themePref, choice: 'custom' };
      setThemePref(next);
      saveThemePref(next);
      setThemeError('');
    } catch (e) {
      setThemeError(e instanceof Error ? e.message : String(e));
    }
  };
  const startResize = (side: 'left' | 'right', e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const startX = e.clientX;
    const start = side === 'left' ? leftWidth : rightWidth;
    setResizing(side);
    const move = (ev: PointerEvent) => {
      const dx = ev.clientX - startX;
      if (side === 'left') setLeftWidth(clamp(start + dx, 160, 460));
      else setRightWidth(clamp(start - dx, 280, 680));
    };
    const up = () => {
      setResizing(null);
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', up);
      window.removeEventListener('pointercancel', up);
    };
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', up);
    window.addEventListener('pointercancel', up);
  };
  const nudgePanel = (side: 'left' | 'right', e: React.KeyboardEvent) => {
    if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return;
    e.preventDefault();
    const dir = e.key === 'ArrowLeft' ? -1 : 1;
    if (side === 'left') setLeftWidth((w) => clamp(w + dir * 16, 160, 460));
    else setRightWidth((w) => clamp(w - dir * 16, 280, 680));
  };
  const setLiveValue = (id: string, key: string, value: number) => {
    setLive((l) => ({ ...l, [`${id}.${key}`]: value }));
    backend?.inject(id, { action: 'set', key, value });
  };
  const liveValue = (p: Project['parts'][number], key: string) => live[`${p.id}.${key}`] ?? p.params?.[key] ?? partDef(p.kind)!.model.params[key];
  // The view's callbacks are created once; this ref sees the current project and live values.
  useEffect(() => (setLive({}), setEditingMech(null), setBenchSel(null), setNotice('')), [source]);
  const pressRef = useRef<(id: string, down: boolean) => void>(() => {});
  pressRef.current = (id, down) => {
    const part = project?.parts.find((p) => p.id === id);
    if (!part) return;
    if (modelOf(part.kind) === 'button') backend?.inject(id, { action: down ? 'press' : 'release' });
    else if (down) setLiveValue(id, 'on', liveValue(part, 'on') > 0.5 ? 0 : 1);
  };

  useEffect(() => {
    createBackend().then((b) => {
      b.onFrame(setReport);
      b.onError(setError);
      if ('onCompilerProgress' in b) (b as { onCompilerProgress: (f: number) => void }).onCompilerProgress = setProgress;
      setBackend(b);
    });
    fetchOk(`${BASE}examples/index.json`).then((r) => r.json()).then(setExamples, (e) => setError(String(e)));
    if (!desktop && opfs.available()) opfs.list().then(setSaved, () => {});
  }, []);

  const show = (p: Project) => {
    setProjectComponents(p.components); // before the view redraws parts of these kinds
    setProject(p);
  };
  const apply = (p: Promise<Project>) => p.then(show, (e: Error) => setError(e.message));
  const editComponent = (def: PartDef) => {
    setEditing(def);
    setTab('component');
  };
  const closeEditor = () => {
    setEditing(null);
    setTab('serial');
  };
  const saveComponent = (def: PartDef) =>
    backend?.execute({ cmd: 'defineComponent', def }).then(
      (p) => (show(p), setError(''), closeEditor()),
      (e: Error) => setError(e.message),
    );
  const exec = (cmd: Command) => backend && apply(backend.execute(cmd));
  const projectRef = useRef(project);
  projectRef.current = project;
  /** Adds (`add`) or moves, turns and mirrors `parts` in one undoable step, seating pins that land on breadboard holes. */
  const place = (parts: Part[], add = false, wires: Wire[] = []) => {
    if (!project || !parts.length) return;
    const s = seat(project, parts);
    const cmds: Command[] = [
      ...s.parts.map((p): Command => (add ? { cmd: 'addPart', part: p } : { cmd: 'movePart', id: p.id, x: p.x, y: p.y, rot: p.rot ?? 0, flip: p.flip ?? false })),
      ...wires.map((wire): Command => ({ cmd: 'addWire', wire })),
      ...s.wires,
    ];
    return exec(cmds.length === 1 ? cmds[0] : { cmd: 'batch', cmds });
  };
  const placeRef = useRef(place);
  placeRef.current = place;
  const selParts = project?.parts.filter((p) => selection.includes(p.id)) ?? [];
  /** Turns the selected parts a quarter clockwise about their centres, or mirrors them left–right in place. */
  const turn = (how: 'rot' | 'flip') =>
    place(
      selParts.map((p) => {
        const { w, h } = placement(p);
        const rot = p.rot ?? 0;
        return how === 'rot'
          ? { ...p, rot: (rot + 90) % 360, x: Math.round(p.x + (w - h) / 2), y: Math.round(p.y + (h - w) / 2) }
          : { ...p, flip: !p.flip, rot: (360 - rot) % 360 }; // mirroring a turned part is the opposite turn of the mirrored one
      }),
    );
  // Copied parts and the wires between them (contacts are re-seated on paste).
  const clipboard = useRef<{ parts: Part[]; wires: Wire[] } | null>(null);
  const [canPaste, setCanPaste] = useState(false);
  const copy = () => {
    if (!project || !selParts.length) return;
    const inside = (ref: string) => selection.includes(ref.split('.')[0]);
    clipboard.current = structuredClone({ parts: selParts, wires: project.wires.filter((w) => !w.contact && inside(w.a) && inside(w.b)) });
    setCanPaste(true);
  };
  const removeParts = (ids: string[]) => {
    if (ids.length === 1) return removePart(ids[0]);
    exec({ cmd: 'batch', cmds: ids.map((id): Command => ({ cmd: 'removePart', id })) });
    setSelection([]);
  };
  const cut = () => {
    copy();
    if (selection.length) removeParts(selection);
  };
  /** Pastes a fresh copy (new ids) one breadboard step down-right; pasting again cascades. */
  const paste = () => {
    const c = clipboard.current;
    if (!project || !c) return;
    const STEP = 32;
    const shift = (pts?: [number, number][]) => pts?.map(([x, y]): [number, number] => [x + STEP, y + STEP]);
    const taken = new Set(project.parts.map((p) => p.id));
    const rename = new Map<string, string>();
    const parts = c.parts.map((p) => {
      const id = freshId(p.kind, taken);
      taken.add(id);
      rename.set(p.id, id);
      return { ...p, id, x: p.x + STEP, y: p.y + STEP };
    });
    const end = (ref: string) => rename.get(ref.split('.')[0]) + ref.slice(ref.indexOf('.'));
    const stamp = Date.now().toString(36);
    const wires = c.wires.map((w, i) => ({ ...w, id: `w${stamp}_${i}`, a: end(w.a), b: end(w.b), points: shift(w.points) }));
    place(parts, true, wires)?.then(() => setSelection(parts.map((p) => p.id)));
    clipboard.current = { parts: c.parts.map((p) => ({ ...p, x: p.x + STEP, y: p.y + STEP })), wires: c.wires.map((w) => ({ ...w, points: shift(w.points) })) };
  };
  // The core lets the bench go of a removed part; say what that freed, as it is easy to miss.
  const removePart = (id: string) => {
    const m = project?.mech;
    const freed = (m?.joints ?? []).filter((j) => j.servo === id || j.motor === id).map((j) => j.id);
    const mounted = (m?.mounts ?? []).some((x) => x.part === id);
    exec({ cmd: 'removePart', id })?.then(() => {
      const what = [freed.length > 0 && `joint ${freed.join(', ')} now turns freely`, mounted && 'its bench mount is gone'].filter(Boolean);
      setNotice(what.length ? `${id} removed: ${what.join('; ')}. Undo puts it back.` : '');
    });
    setSelected(null);
  };
  const removeWire = (id: string) => {
    exec({ cmd: 'removeWire', id });
    setSelWire(null);
  };
  const closeMech = () => {
    setEditingMech(null);
    setTab('serial');
  };
  const saveMech = (mech: Mech | null) =>
    backend?.execute({ cmd: 'setMech', mech }).then(
      (p) => (show(p), setError(''), closeMech(), setView(mech ? 'bench' : 'circuit')),
      (e: Error) => setError(e.message),
    );

  /** A robot from picked files; a zip counts as the files in it. */
  const importUrdf = async (picked: File[]) => {
    const files: Files = {};
    for (const f of picked) {
      const bytes = new Uint8Array(await f.arrayBuffer());
      if (/\.zip$/i.test(f.name)) Object.assign(files, await unzip(bytes));
      else files[f.name] = bytes;
    }
    return backend!.urdf(files);
  };

  const openFiles = async (files: Files) => {
    if (!backend) return;
    const { project: p, sketches, firmware } = fromFiles(files);
    setFirmwareBytes(firmware);
    const all: Record<string, Firmware> = Object.fromEntries(Object.entries(firmware).map(([b, wasm]) => [b, { wasm }]));
    for (const part of p.parts.filter((x) => isPython(x) && sketches[x.id] !== undefined)) {
      all[part.id] = { wasm: await micropython(), script: sketches[part.id] };
    }
    setSketches(sketches);
    setCodeBoard(null);
    setSelected(null);
    setError('');
    await apply(backend.load(p, all));
  };

  useEffect(() => {
    if (!backend) return;
    const [kind, name] = [source.slice(0, source.indexOf(':')), source.slice(source.indexOf(':') + 1)];
    if (kind === 'folder') return; // opened explicitly
    // A quicker switch to another project must not be overwritten when this fetch completes late.
    let stale = false;
    (kind === 'saved' ? opfs.load(name) : exampleFiles(name))
      .then((f) => (stale ? undefined : openFiles(f).then(() => setLoaded(source))))
      .catch((e) => setError(String(e)));
    return () => void (stale = true);
  }, [backend, source]);

  const currentFiles = (p: Project = project!) => {
    // Only what belongs to boards still in the project (a removed board leaves its sketch behind).
    const ids = new Set(p.parts.map((x) => x.id));
    const keep = <T,>(r: Record<string, T>) => Object.fromEntries(Object.entries(r).filter(([b]) => ids.has(b)));
    return toFiles(p, keep(sketches), keep(firmwareRef.current));
  };

  const save = async () => {
    if (!project) return;
    try {
      if (desktop) {
        const dir = folderPath ?? (await folder.pick());
        if (!dir) return;
        await folder.save(dir, currentFiles());
        setFolderPath(dir);
        return;
      }
      const name = prompt('Save project in this browser as', source.startsWith('saved:') ? source.slice(6) : project.name)?.trim();
      if (!name) return;
      if (/[/\\]/.test(name)) throw new Error('project names cannot contain / or \\');
      await opfs.save(name, currentFiles({ ...project, name }));
      setSaved(await opfs.list());
      setSource(`saved:${name}`);
    } catch (e) {
      setError(String(e));
    }
  };

  const openFolder = async () => {
    const dir = await folder.pick();
    if (!dir) return;
    try {
      await openFiles(await folder.load(dir));
      setFolderPath(dir);
      setSource(`folder:${dir}`);
    } catch (e) {
      setError(String(e));
    }
  };

  const downloadZip = (files: Files, name: string) => {
    const a = document.createElement('a');
    a.href = URL.createObjectURL(new Blob([zip(files) as BlobPart], { type: 'application/zip' }));
    a.download = name;
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 1000);
  };
  const exportLtp = () => project && downloadZip(currentFiles(), `${project.name || 'project'}.ltp`);
  /** Downloads the bench's robot as a zip; gives what the URDF could not hold. */
  const exportUrdf = async (m: Mech) => {
    const name = project?.name || 'robot';
    const { files, notes } = await backend!.exportUrdf(m, name);
    const text = new TextEncoder();
    downloadZip(Object.fromEntries(Object.entries(files).map(([k, s]) => [k, text.encode(s)])), `${name}-urdf.zip`);
    return notes;
  };

  const importLtp = async (file: File | undefined) => {
    if (!file) return;
    try {
      await openFiles(await unzip(new Uint8Array(await file.arrayBuffer())));
      setFolderPath(null);
      setSource(`folder:${file.name}`);
    } catch (e) {
      setError(String(e));
    }
  };

  useEffect(() => {
    if (!canvasRef.current || !backend) return;
    const view = new CircuitView(canvasRef.current, {
      select: (ids) => (setSelection(ids), ids.length && setSelWire(null)),
      selectWire: (id) => (setSelWire(id), id && setSelection([])),
      updateWire: (wire) => exec({ cmd: 'updateWire', wire }),
      moved: (moves) => placeRef.current(moves.map((m) => ({ ...projectRef.current!.parts.find((p) => p.id === m.id)!, x: m.x, y: m.y }))),
      wire: (a, b) => exec({ cmd: 'addWire', wire: { id: `w${Date.now().toString(36)}`, a, b } }),
      press: (id, down) => pressRef.current(id, down),
      isRunning: () => runningRef.current,
    });
    viewRef.current = view;
    return () => view.dispose();
  }, [backend]);

  useEffect(() => {
    if (!project) return;
    // Live values are drawn (a supply's volts, a switch's lever) but never saved: only the view's copy gets them.
    const shown = structuredClone(project);
    for (const p of shown.parts)
      for (const [k, v] of Object.entries(live)) if (k.startsWith(`${p.id}.`)) p.params = { ...p.params, [k.slice(p.id.length + 1)]: v };
    viewRef.current?.setProject(shown, selection, selWire);
  }, [project, selection, selWire, live]);
  useEffect(() => {
    if (report) viewRef.current?.setFrame(report);
  }, [report]);

  const mech = project?.mech;
  const bench = view === 'bench' && !!mech;
  const cadView = view === 'cad';
  // Flat layout of the bench (top view): its readout, and what the long-lived view calls back.
  const [top, setTop] = useState(false);
  const [layoutInfo, setLayoutInfo] = useState<string | null>(null);
  // The bench's last collision check, dropped once the bench changes.
  const [checked, setChecked] = useState<{ of: Mech; found: Collisions } | null>(null);
  const collisions = checked && checked.of === mech ? checked.found : null;
  const checkCollisions = () =>
    mech && backend?.collisions(mech).then(
      (found) => (setFlown(null), setChecked({ of: mech, found })),
      (e: Error) => setError(e.message),
    );
  // The drone check also depends on the battery part, so any edit drops it.
  const [flown, setFlown] = useState<{ of: Project; report: DroneReport } | null>(null);
  const drone = flown && flown.of === project ? flown.report : null;
  const checkDrone = () =>
    project && backend?.drone(project).then(
      (report) => (setChecked(null), setFlown({ of: project, report })),
      (e: Error) => setError(e.message),
    );
  const layoutLive = useRef({ mech, saveMech });
  layoutLive.current = { mech, saveMech };
  // The 3D bench and the CAD view share one canvas and renderer; one shows at a time.
  useEffect(() => {
    if (!(bench || cadView) || !benchCanvas.current) return;
    const b = new BenchView(benchCanvas.current, setBenchSel, {
      group: (id) => mechGroup(layoutLive.current.mech, id),
      moved: (id, dx, dz) => layoutLive.current.mech && layoutLive.current.saveMech(moveGroup(layoutLive.current.mech, id, dx, dz)),
      info: setLayoutInfo,
    });
    benchRef.current = b;
    return () => {
      b.dispose();
      benchRef.current = null;
    };
  }, [bench, cadView]);
  useEffect(() => void (bench && benchRef.current?.setMech(mech)), [mech, bench]);
  useEffect(() => benchRef.current?.setTop(bench && top), [top, bench, cadView]);
  useEffect(() => void (cadView && benchRef.current?.setCad(cad?.result)), [cad, cadView]);
  useEffect(() => benchRef.current?.select(benchSel), [benchSel, bench, cadView]);
  useEffect(() => void (bench && benchRef.current?.setPoses(report?.mech)), [report, mech, bench]);
  /** A timeline, or an assembly picked together with the timeline files its parts name. */
  const openCad = async (files: File[]) => {
    if (!files.length || !backend?.cad) return;
    const texts = await Promise.all(files.map((f) => f.text()));
    const docs = texts.map((t) => {
      try {
        return JSON.parse(t);
      } catch {
        return undefined;
      }
    });
    const i = Math.max(0, docs.findIndex((d) => Array.isArray(d?.parts)));
    const name = files[i].name;
    setCad({ name });
    try {
      let text = texts[i];
      if (Array.isArray(docs[i]?.parts)) {
        for (const p of docs[i].parts) {
          if (typeof p?.timeline !== 'string') continue;
          const j = files.findIndex((f) => f.name === p.timeline.split('/').pop());
          if (j < 0 || docs[j] === undefined) throw new Error(`${p.id}: open ${p.timeline} together with the assembly`);
          p.timeline = docs[j];
        }
        text = JSON.stringify(docs[i]);
      }
      setCad({ name, result: await backend.cad(text) });
    } catch (e) {
      setCad({ name, error: e instanceof Error ? e.message : String(e) });
    }
  };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // Keys typed into a field (the sketch editor too) are text, not commands.
      if (!backend || (e.target as HTMLElement).closest('input, textarea, select')) return;
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'z') apply(e.shiftKey ? backend.redo() : backend.undo());
      const mod = e.ctrlKey || e.metaKey;
      const key = e.key.toLowerCase();
      if ((e.key === 'Delete' || e.key === 'Backspace') && selWire) removeWire(selWire);
      else if ((e.key === 'Delete' || e.key === 'Backspace') && selection.length) removeParts(selection);
      else if (mod && key === 'c') copy();
      else if (mod && key === 'x') cut();
      else if (mod && key === 'v') paste();
      else if (!mod && key === 'r') turn('rot');
      else if (!mod && key === 'f') turn('flip');
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  });

  const toggleRun = () => {
    if (!backend) return;
    if (running) backend.pause();
    else backend.play();
    setRunning(!running);
  };

  /** Adds a part: at `pos` (project coordinates) when dropped, else near the view centre. */
  const addPart = (kind: string, pos?: [number, number]) => {
    if (!project) return;
    const id = freshId(kind, new Set(project.parts.map((p) => p.id)));
    // In the middle of the view, nudged so repeated adds do not stack exactly.
    const [cx, cy] = pos ?? viewRef.current?.viewCenter() ?? [330, 140];
    const l = layoutOf(kind);
    const k = pos ? 0 : project.parts.length % 5;
    const at = { x: Math.round(cx - (l?.w ?? 40) / 2 + k * 12), y: Math.round(cy - (l?.h ?? 40) / 2 + k * 12) };
    place([{ id, kind, ...at }], true)?.then(() => setSelected(id));
  };
  const onPartDragStart = (e: React.DragEvent, kind: string) => {
    e.dataTransfer.setData(DRAG_TYPE, kind);
    e.dataTransfer.setData('text/plain', kind);
    e.dataTransfer.effectAllowed = 'copy';
  };
  const onStageDragOver = (e: React.DragEvent) => {
    if (!project || !Array.from(e.dataTransfer.types).includes(DRAG_TYPE)) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = 'copy';
    if (!dragOver) setDragOver(true);
  };
  const onStageDragLeave = (e: React.DragEvent) => {
    if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setDragOver(false);
  };
  const onStageDrop = (e: React.DragEvent) => {
    const kind = e.dataTransfer.getData(DRAG_TYPE);
    setDragOver(false);
    if (!kind || !project) return;
    e.preventDefault();
    addPart(kind, viewRef.current?.screenToWorld(e.clientX, e.clientY));
  };

  const [building, setBuilding] = useState(false);
  const [progress, setProgress] = useState(1);
  const boardParts = project?.parts.filter((p) => isBoard(p.kind)) ?? [];
  const code = boardParts.find((p) => p.id === codeBoard) ?? boardParts[0];
  // shortcut: flipping a board's `sketch` flag keeps already-edited code; clear it to get the other template.
  const codeText = code ? (sketches[code.id] ?? TEMPLATE[isPython(code) ? 'micropython' : 'arduino']) : '';
  const accurateParam = (p: Project['parts'][number]) => (p.params?.accurate ?? partDef(p.kind)?.model.params.accurate ?? 0) >= 0.5;
  // Selecting a board on the canvas opens its sketch.
  useEffect(() => {
    if (selected && boardParts.some((p) => p.id === selected)) setCodeBoard(selected);
  }, [selected]);

  const build = async () => {
    const board = code;
    const sketch = codeText;
    if (!backend || !board) return;
    if (isPython(board)) {
      // Python needs no build: restart the interpreter with the edited script.
      try {
        backend.setFirmware(board.id, { wasm: await micropython(), script: sketch });
        setError('');
        setTab('serial');
      } catch (e) {
        setError(String(e));
      }
      return;
    }
    if (!backend.compile) return;
    setBuilding(true);
    try {
      const wasm = await backend.compile(sketch, accurateParam(board), partDef(board.kind)?.board?.defines);
      setFirmwareBytes({ ...firmwareRef.current, [board.id]: wasm });
      backend.setFirmware(board.id, { wasm });
      setError('');
      setTab('serial');
    } catch (e) {
      setError(String(e));
    } finally {
      setBuilding(false);
    }
  };

  const loadHex = async (board: string, file: File) => {
    const bytes = new Uint8Array(await file.arrayBuffer());
    if (!isHex(bytes)) return setError(`${file.name}: not an Intel HEX file`);
    setFirmwareBytes({ ...firmwareRef.current, [board]: bytes });
    backend?.setFirmware(board, { wasm: bytes });
    setError('');
  };

  // Programs a real board with a file: Intel HEX (Uno/Nano bootloader) or an ESP32 `.bin`.
  const flashFile = async (kind: string, file: File) => {
    const esp32 = partDef(kind)?.board?.mcu === 'ESP32';
    const bytes = new Uint8Array(await file.arrayBuffer());
    const progress = (done: number, total: number) => setFlashing(`Flashing ${Math.round((100 * done) / total)}%`);
    setFlashing('Flashing…');
    try {
      if (backend?.flash) {
        if (!port) throw new Error('choose a serial port');
        await backend.flash(port, bytes, esp32);
      } else {
        const flash = await import('./flash');
        const link = await flash.requestPort();
        if (esp32) await flash.flashEsp32(link, bytes, progress);
        else await flash.flashAvr(link, flash.imageFromHex(new TextDecoder().decode(bytes)), progress);
      }
      setFlashing(`Flashed ${file.name}`);
    } catch (e) {
      setFlashing(`Flashing failed: ${e instanceof Error ? e.message : e}`);
    }
  };

  const sel = project?.parts.find((p) => p.id === selected);
  const wireSel = project?.wires.find((w) => w.id === selWire);
  const wireNets = project ? netsOf(project.wires) : null;
  const boards = boardParts.map((p) => p.id);
  // Components print to the monitor too; only boards take input.
  const monitored = [...new Set([...boards, ...Object.keys(report?.serial ?? {})])];
  const monitorBoard = monitored.includes(monitor) ? monitor : monitored[0];
  const serial = (monitorBoard && report?.serial[monitorBoard]) ?? '';
  useEffect(() => {
    const pre = outRef.current;
    if (pre && tab === 'serial') pre.scrollTop = pre.scrollHeight; // follow new output, like a terminal
  }, [serial, tab]);
  const sendSerial = (e: React.FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    const input = e.currentTarget.elements.namedItem('line') as HTMLInputElement;
    if (!backend || !monitorBoard) return;
    backend.inject(monitorBoard, { action: 'serial', text: input.value + '\n' });
    input.value = '';
  };

  const q = filter.trim().toLowerCase();
  const matches = (d: PartDef) => !q || [d.name, d.id, ...d.category].some((t) => t.toLowerCase().includes(q));
  const groups: [string, PartDef[]][] = [
    ['Boards', PARTS.filter((d) => d.board)],
    ...[...new Set(PARTS.filter((d) => !d.board).map((d) => d.category[0]))].map((c): [string, PartDef[]] => [title(c), PARTS.filter((d) => !d.board && d.category[0] === c)]),
    ['Project components', project?.components ?? []],
  ];
  const thumbs = useMemo(
    () => new Map([...PARTS, ...(project?.components ?? [])].map((d) => [d.id, thumbOf(d.id)])),
    [thumbRev, project?.components], // thumbRev: the applied theme
  );
  const showPeek = (d: PartDef, el: HTMLElement) => {
    const r = el.getBoundingClientRect();
    setPeek({ def: d, top: Math.max(8, Math.min(r.top - 4, window.innerHeight - 220)), left: r.right + 10 });
  };

  const accentInput = /^#[0-9a-f]{6}$/i.test(themePref.accent ?? '')
    ? themePref.accent!
    : /^#[0-9a-f]{6}$/i.test(theme.colors.accent)
      ? theme.colors.accent
      : '#c0392b';
  return (
    <div className={`app${resizing ? ' resizing' : ''}`} data-loaded={project ? 'true' : 'false'} data-source={loaded}>
      <header>
        <div className="brand-wrap">
          <svg className="brand-mark" viewBox="0 0 32 32" aria-hidden="true">
            <rect x="1.5" y="1.5" width="29" height="29" rx="4" fill="var(--accent)" stroke="var(--border)" strokeWidth="1.5" />
            <g fill="var(--on-accent)">
              <rect x="4.5" y="10.5" width="6.5" height="2" rx=".5" />
              <rect x="4.5" y="15" width="6.5" height="2" rx=".5" />
              <rect x="4.5" y="19.5" width="6.5" height="2" rx=".5" />
              <rect x="21" y="10.5" width="6.5" height="2" rx=".5" />
              <rect x="21" y="15" width="6.5" height="2" rx=".5" />
              <rect x="21" y="19.5" width="6.5" height="2" rx=".5" />
              <rect x="9" y="7" width="14" height="18" rx="2" />
            </g>
            <rect x="12.5" y="11" width="7" height="7" rx="1" fill="var(--accent)" />
            <circle cx="16" cy="21.5" r="1.25" fill="var(--accent)" />
          </svg>
          <strong className="brand">larptronic</strong>
        </div>
        <div className="group">
          <Select value={source} onChange={(e) => (setFolderPath(null), setSource(e.target.value))} aria-label="Project">
            {source.startsWith('folder:') && <option value={source}>{source.split(/[/\\]/).at(-1)}</option>}
            <optgroup label="Examples">
              {examples.map((x) => (
                <option key={x} value={`example:${x}`}>{x.replace(/-/g, ' ')}</option>
              ))}
            </optgroup>
            {saved.length > 0 && (
              <optgroup label="Saved in this browser">
                {saved.map((x) => (
                  <option key={x} value={`saved:${x}`}>{x}</option>
                ))}
              </optgroup>
            )}
          </Select>
          <Button className="primary" onClick={save} title={desktop ? 'Save to the project folder' : 'Save in this browser (OPFS)'}>Save</Button>
          {desktop && <Button onClick={openFolder}>Open…</Button>}
          {!desktop && <Button onClick={exportLtp}>Export .ltp</Button>}
          <FileButton input={{ accept: '.ltp,.zip', hidden: true, onChange: (e) => (importLtp(e.target.files?.[0]), (e.target.value = '')) }}>
            Import .ltp
          </FileButton>
        </div>
        <div className="group transport">
          <Button onClick={toggleRun} aria-label={running ? 'Pause' : 'Run'} className={running ? 'running' : 'primary'}>
            {running ? (
              <svg className="btn-icon" viewBox="0 0 16 16" aria-hidden="true"><rect x="3" y="2" width="3.4" height="12" fill="currentColor" /><rect x="9.6" y="2" width="3.4" height="12" fill="currentColor" /></svg>
            ) : (
              <svg className="btn-icon" viewBox="0 0 16 16" aria-hidden="true"><path d="M4 2.5v11l9-5.5z" fill="currentColor" /></svg>
            )}
            {running ? 'Pause' : 'Run'}
          </Button>
          <Button onClick={() => (backend?.reset(), setLive({}))} title="Restart the simulation from t = 0">
            <svg className="btn-icon" viewBox="0 0 16 16" aria-hidden="true"><path d="M13 8a5 5 0 1 1-1.5-3.6M13 2.5v3h-3" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" /></svg>
            Reset
          </Button>
          <label title="Simulation speed relative to real time">
            Speed
            <Select value={speed} onChange={(e) => (setSpeed(+e.target.value), backend?.setSpeed(+e.target.value))}>
              {[0.1, 0.5, 1, 2, 10].map((s) => (
                <option key={s} value={s}>{s}×</option>
              ))}
            </Select>
          </label>
        </div>
        <div className="group">
          <Button onClick={() => backend && apply(backend.undo())} title="Undo (Ctrl+Z)" aria-label="Undo">
            <svg className="btn-icon" viewBox="0 0 16 16" aria-hidden="true"><path d="M6 3 2.5 6.5 6 10M3 6.5h5.5a4 4 0 0 1 4 4V13" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" /></svg>
          </Button>
          <Button onClick={() => backend && apply(backend.redo())} title="Redo (Ctrl+Shift+Z)" aria-label="Redo">
            <svg className="btn-icon" viewBox="0 0 16 16" aria-hidden="true"><path d="M10 3l3.5 3.5L10 10M13 6.5H7.5a4 4 0 0 0-4 4V13" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" /></svg>
          </Button>
        </div>
        <div className="theme-wrap">
          <Button className="theme-toggle" aria-haspopup="dialog" aria-expanded={themeOpen} onClick={() => setThemeOpen((o) => !o)} title="Theme, fonts and accent">
            <svg className="btn-icon" viewBox="0 0 16 16" aria-hidden="true">
              <path d="M8 1.5a6.5 6.5 0 1 0 0 13c.9 0 1.4-.6 1.4-1.3 0-.4-.2-.8-.4-1.1-.2-.3-.4-.6-.4-1 0-.7.6-1.3 1.4-1.3h1.3A2.2 2.2 0 0 0 13.5 7.6C13.5 4.2 11 1.5 8 1.5Z" fill="none" stroke="currentColor" strokeWidth="1.4" />
              <circle cx="4.8" cy="7" r="1" fill="currentColor" />
              <circle cx="6.8" cy="4.5" r="1" fill="currentColor" />
              <circle cx="9.8" cy="4.5" r="1" fill="currentColor" />
            </svg>
            Theme
          </Button>
          {themeOpen && (
            <>
              <div className="popover-backdrop" onClick={() => setThemeOpen(false)} />
              <div className="theme-popover" role="dialog" aria-label="Theme">
                <div className="popover-head">
                  <h3>Theme</h3>
                  <Button className="close-btn" onClick={() => setThemeOpen(false)} aria-label="Close theme panel"><Icon name="x" /></Button>
                </div>
                <div className="theme-list" role="group" aria-label="Themes">
                  <Button className={themePref.choice === 'auto' ? 'theme-item on' : 'theme-item'} aria-pressed={themePref.choice === 'auto'} onClick={() => chooseTheme('auto')}>
                    <span className="theme-swatch auto" aria-hidden="true" />
                    <span className="theme-name">Auto (system)</span>
                    <span className="theme-meta">{theme.mode} · {theme.name}</span>
                  </Button>
                  {customTheme && (
                    <Button className={themePref.choice === 'custom' ? 'theme-item on' : 'theme-item'} aria-pressed={themePref.choice === 'custom'} onClick={() => chooseTheme('custom')}>
                      <span className="theme-swatch" aria-hidden="true" style={{ background: `linear-gradient(90deg, ${customTheme.colors.bg} 0 36%, ${customTheme.colors.panel} 36% 54%, ${customTheme.colors.accent} 54% 78%, ${customTheme.colors.accentAlt} 78%)` }} />
                      <span className="theme-name">{customTheme.name}</span>
                      <span className="theme-meta">custom · {customTheme.mode}</span>
                    </Button>
                  )}
                  {THEMES.map((t) => (
                    <Button key={t.id} className={themePref.choice === t.id ? 'theme-item on' : 'theme-item'} aria-pressed={themePref.choice === t.id} onClick={() => chooseTheme(t.id)}>
                      <span className="theme-swatch" aria-hidden="true" style={{ background: `linear-gradient(90deg, ${t.colors.bg} 0 32%, ${t.colors.panel} 32% 50%, ${t.colors.accent} 50% 70%, ${t.colors.accentAlt} 70% 84%, ${t.colors.text} 84%)` }} />
                      <span className="theme-name">{t.name}</span>
                      <span className="theme-meta">{t.mode}</span>
                    </Button>
                  ))}
                </div>
                <div className="theme-accents">
                  <h4>Accent</h4>
                  <div className="accent-row" role="group" aria-label="Accent color">
                    <Button className={!themePref.accent ? 'accent-swatch on' : 'accent-swatch'} style={{ background: theme.colors.accent }} title={`Theme accent (${theme.colors.accent})`} aria-label="Use theme accent" aria-pressed={!themePref.accent} onClick={() => chooseAccent(undefined)} />
                    {ACCENT_PRESETS.map((a) => (
                      <Button key={a.value} className={themePref.accent === a.value ? 'accent-swatch on' : 'accent-swatch'} style={{ background: a.value }} title={a.name} aria-label={`Accent ${a.name}`} aria-pressed={themePref.accent === a.value} onClick={() => chooseAccent(a.value)} />
                    ))}
                    <label className="accent-custom" title="Custom accent color">
                      <input type="color" aria-label="Custom accent color" value={accentInput} onChange={(e) => chooseAccent(e.target.value)} />
                      <Icon name="plus" />
                    </label>
                  </div>
                </div>
                <div className="theme-upload">
                  <FileButton input={{ className: 'file-overlay', accept: '.json,application/json', onChange: (e) => (uploadTheme(e.target.files?.[0]), (e.target.value = '')) }}>
                    Load theme JSON…
                  </FileButton>
                  <a className="theme-example" href={`${BASE}theme.example.json`} download>Example JSON</a>
                </div>
                {themeError && <p className="theme-error" role="alert">{themeError}</p>}
                <p className="muted theme-note">JSON with <code>name</code>, <code>mode</code>, <code>colors</code> and <code>fonts</code>.</p>
              </div>
            </>
          )}
        </div>
      </header>
      <main
        className={`${leftOpen ? '' : 'left-closed'} ${rightOpen ? '' : 'right-closed'}`}
        style={{ gridTemplateColumns: `${leftOpen ? `${leftWidth}px 7px ` : ''}minmax(0, 1fr)${rightOpen ? ` 7px ${rightWidth}px` : ''}` }}
      >
        <nav className="palette" aria-label="Parts" onScroll={() => setPeek(null)}>
          <TextInput type="search" placeholder="Search parts…" aria-label="Search parts" value={filter} onChange={(e) => setFilter(e.target.value)} />
          <p className="muted palette-hint">Drag a part onto the bench, or click to add it.</p>
          {groups.map(([label, defs]) => {
            const shown = defs.filter(matches);
            return (
              shown.length > 0 && (
                <details key={label} open>
                  <summary>{label}</summary>
                  {shown.map((d) => (
                    <Button
                      key={d.id}
                      className="part"
                      disabled={!project}
                      draggable={!!project}
                      aria-describedby={peek?.def === d ? 'part-peek' : undefined}
                      onDragStart={(e) => (setPeek(null), onPartDragStart(e, d.id))}
                      onClick={() => addPart(d.id)}
                      onMouseEnter={(e) => showPeek(d, e.currentTarget)}
                      onFocus={(e) => showPeek(d, e.currentTarget)}
                      onMouseLeave={() => setPeek(null)}
                      onBlur={() => setPeek(null)}
                    >
                      <img className="part-thumb" src={thumbs.get(d.id)} alt="" draggable={false} />
                      <span className="part-name">{d.name || d.id.slice(5)}</span>
                    </Button>
                  ))}
                </details>
              )
            );
          })}
          <Button className="part new" aria-label="+ New component…" onClick={() => editComponent(NEW_COMPONENT)}><Icon name="plus" />New component…</Button>
          {peek && (
            <div id="part-peek" className="part-peek" role="tooltip" style={{ top: peek.top, left: peek.left }}>
              <img src={thumbs.get(peek.def.id)} alt="" />
              <strong>{peek.def.name || peek.def.id.slice(5)}</strong>
              <small>
                {peek.def.pins.length} pins · {peek.def.category.join(', ')}
              </small>
            </div>
          )}
        </nav>
        <div
          className="resizer left"
          role="separator"
          aria-orientation="vertical"
          aria-label="Resize parts panel"
          aria-valuemin={160}
          aria-valuemax={460}
          aria-valuenow={Math.round(leftWidth)}
          tabIndex={0}
          title="Drag to resize (or use ← →)"
          onPointerDown={(e) => startResize('left', e)}
          onKeyDown={(e) => nudgePanel('left', e)}
        />
        <div
          className={`stage${dragOver ? ' drop-active' : ''}`}
          onDragOver={onStageDragOver}
          onDragLeave={onStageDragLeave}
          onDrop={onStageDrop}
        >
          <canvas ref={canvasRef} className="viewport" data-testid="circuit" />
          {(bench || cadView) && <canvas ref={benchCanvas} className="viewport bench" data-testid="bench" />}
          {bench && drone && (
            <div className="cad-panel" data-testid="drone" role="status">
              <p>Mass {(drone.mass_kg * 1e3).toFixed(0)} g</p>
              <p>Full throttle: {drone.thrust_n.toFixed(1)} N, {drone.tw.toFixed(2)} times the weight, {drone.full_a.toFixed(1)} A</p>
              {drone.hover && (
                <p>
                  Hover: {(drone.hover.throttle * 100).toFixed(0)}% throttle, {drone.hover.rpm.toFixed(0)} rpm, {drone.hover.current_a.toFixed(1)} A at {drone.hover.battery_v.toFixed(1)} V, {drone.hover.flight_min.toFixed(1)} min
                </p>
              )}
              <p>Centre of mass off by {drone.cg_offset_mm.toFixed(1)} mm</p>
              {drone.clearance_mm !== null && <p>Propeller clearance {drone.clearance_mm.toFixed(1)} mm</p>}
              {drone.warnings.map((w) => <p key={w} className="cad-error">{w}</p>)}
              <Button onClick={() => setFlown(null)}>Close</Button>
            </div>
          )}
          {bench && collisions && (
            <div className="cad-panel" data-testid="collisions" role="status">
              {collisions.overlaps.length + collisions.hits.length === 0 && <p>No collisions.</p>}
              {collisions.overlaps.map((o) => (
                <p key={`${o.a} ${o.b}`}>{o.a} and {o.b} overlap by {o.depth_mm.toFixed(1)} mm</p>
              ))}
              {collisions.hits.map((h) => (
                <p key={`${h.joint} ${h.a} ${h.b} ${h.at}`}>{h.joint} at {h.at.toFixed(1)}{h.slide ? ' mm' : '°'}: {h.a} meets {h.b}</p>
              ))}
              {collisions.skipped.map((s) => <p key={s} className="muted">Not checked: {s}</p>)}
              <Button onClick={() => setChecked(null)}>Close</Button>
            </div>
          )}
          {cadView && (
            <div className="cad-panel" data-testid="cad-panel">
              <FileButton input={{ className: 'file-overlay', accept: '.json,application/json', 'aria-label': 'Open CAD timeline', multiple: true, onChange: (e) => (openCad([...(e.target.files ?? [])]), (e.target.value = '')) }}>
                Open timeline or assembly…
              </FileButton>
              {cad && <p className="muted">{cad.name}{!cad.result && !cad.error && ' — regenerating…'}</p>}
              {cad?.result?.bodies.map((b) => (
                <p key={b.name}>
                  {b.name}: {b.volume.toFixed(1)} mm³
                </p>
              ))}
              {cad?.result?.mech && (
                <Button onClick={() => cad.result?.mech && saveMech(cad.result.mech)} title="Replace the project's 3D bench with this assembly (undo restores it)">
                  Send to 3D bench
                </Button>
              )}
              {[...(cad?.result?.errors ?? []), ...(cad?.error ? [cad.error] : [])].map((e) => (
                <p key={e} className="cad-error" role="alert">
                  {e}
                </p>
              ))}
            </div>
          )}
          {dragOver && <div className="drop-hint" aria-hidden="true">Drop to add</div>}
          <Button className="panel-tab left" aria-label={leftOpen ? 'Hide parts panel' : 'Show parts panel'} aria-expanded={leftOpen} title={leftOpen ? 'Hide parts panel' : 'Show parts panel'} onClick={() => togglePanel('left')}>
            <Icon name={leftOpen ? 'chevron-left' : 'chevron-right'} />
          </Button>
          <Button className="panel-tab right" aria-label={rightOpen ? 'Hide inspector panel' : 'Show inspector panel'} aria-expanded={rightOpen} title={rightOpen ? 'Hide inspector panel' : 'Show inspector panel'} onClick={() => togglePanel('right')}>
            <Icon name={rightOpen ? 'chevron-right' : 'chevron-left'} />
          </Button>
          {project && !bench && !cadView && (
            <div className="canvas-tools" role="toolbar" aria-label="Edit">
              {(
                [
                  ['copy', 'Copy (Ctrl+C)', copy, !selection.length],
                  ['cut', 'Cut (Ctrl+X)', cut, !selection.length],
                  ['paste', 'Paste (Ctrl+V)', paste, !canPaste],
                  ['trash', 'Delete selection (Del)', () => (selWire ? removeWire(selWire) : removeParts(selection)), !selection.length && !selWire],
                  ['rotate', 'Rotate 90° (R)', () => turn('rot'), !selection.length],
                  ['flip', 'Mirror (F)', () => turn('flip'), !selection.length],
                ] as const
              ).map(([icon, label, run, off]) => (
                <Button key={icon} aria-label={label.split(' (')[0]} title={label} disabled={off} onClick={run}>
                  <Icon name={icon} />
                </Button>
              ))}
            </div>
          )}
          {project && (
            <div className="views" role="group" aria-label="View">
              <Button className={view === 'circuit' ? 'on' : ''} onClick={() => setView('circuit')}>Circuit</Button>
              {mech && <Button className={view === 'bench' ? 'on' : ''} onClick={() => setView('bench')}>3D bench</Button>}
              <Button className={view === 'cad' ? 'on' : ''} onClick={() => setView('cad')}>CAD</Button>
              <Button aria-label={mech ? 'Edit bench…' : '+ 3D bench…'} onClick={() => editMech()}>
                {!mech && <Icon name="plus" />}
                {mech ? 'Edit bench…' : '3D bench…'}
              </Button>
              {bench && (
                <Button className={top ? 'on' : ''} aria-pressed={top} title="Flat layout seen from above: drag a body to place it, shift+click two points to measure" onClick={() => setTop(!top)}>
                  Top view
                </Button>
              )}
              {bench && (
                <Button title="Find bodies that overlap at the start, or meet as a joint goes through its travel" onClick={checkCollisions}>
                  Check collisions
                </Button>
              )}
              {bench && mech?.drone && (
                <Button title="Thrust, hover current and flight time of the bench's drone" onClick={checkDrone}>
                  Check drone
                </Button>
              )}
              {bench && top && layoutInfo && <span className="muted" data-testid="layout-info">{layoutInfo}</span>}
              {/* A wrapped status line would cover an open report. */}
              {bench && report?.mech && !drone && !collisions && (() => {
                const f = report.mech.flight;
                const status = [
                  ...(f ? [`drone at ${f.offset.map((x) => (Math.abs(x) < 0.005 ? 0 : x).toFixed(2)).join(', ')} m, ${(f.throttle * 100).toFixed(0)}% throttle, ${f.current_a.toFixed(1)} A at ${f.battery_v.toFixed(1)} V`] : []),
                  ...(f?.steps ?? []).map((s, i) => `step ${i + 1}: ${s.settled_s === null ? 'not settled' : `settled in ${s.settled_s.toFixed(2)} s`}, overshoot ${s.overshoot_pct.toFixed(0)}%`),
                  ...Object.entries(report.mech.joints_deg).map(([j, d]) => `${j} ${d.toFixed(1)}°`),
                  ...Object.entries(report.mech.joints_mm ?? {}).map(([j, d]) => `${j} ${d.toFixed(1)} mm`),
                  ...Object.entries(report.mech.joints_rpm ?? {}).map(([j, n]) => `${j} ${n.toFixed(1)} rpm`),
                  ...Object.entries(report.mech.joints_nm ?? {}).map(([j, t]) => `${j} ${t.toFixed(3)} N·m`),
                  ...(report.mech.contacts ?? []).map(([a, b]) => `${a}↔${b}`),
                ];
                return status.length > 0 && <span className="muted" data-testid="bench-joints">{status.join(' · ')}</span>;
              })()}
            </div>
          )}
        </div>
        <div
          className="resizer right"
          role="separator"
          aria-orientation="vertical"
          aria-label="Resize inspector panel"
          aria-valuemin={280}
          aria-valuemax={680}
          aria-valuenow={Math.round(rightWidth)}
          tabIndex={0}
          title="Drag to resize (or use ← →)"
          onPointerDown={(e) => startResize('right', e)}
          onKeyDown={(e) => nudgePanel('right', e)}
        />
        <aside>
          {error && <div className="error" role="alert" onClick={() => setError('')}>{error}</div>}
          {notice && <div className="notice" role="status" onClick={() => setNotice('')}>{notice}</div>}
          <section>
            <h3>Diagnostics{report?.diagnostics.length ? ` (${report.diagnostics.length})` : ''}</h3>
            {!report?.diagnostics.length && <p className="muted">No problems found.</p>}
            <ul className="diags" data-testid="diagnostics">
              {report?.diagnostics.map((d) => (
                <li key={d.code + d.entity} className={d.severity} onClick={() => setSelected(d.entity.split('.')[0])}>
                  <b>{d.code}</b> <code>{d.entity}</code>
                  <div>{d.message}</div>
                </li>
              ))}
            </ul>
          </section>
          {bench && benchSel && (() => {
            const b = mech!.bodies.find((x) => x.id === benchSel);
            if (!b) return null;
            const pos = report?.mech?.bodies[b.id]?.pos ?? b.pos;
            const joints = (mech!.joints ?? []).filter((j) => j.a === b.id || j.b === b.id);
            const touching = (report?.mech?.contacts ?? []).filter((c) => c.includes(b.id)).map(([x, y]) => (x === b.id ? y : x));
            const mounted = (mech!.mounts ?? []).filter((m) => m.body === b.id).map((m) => m.part);
            return (
              <section data-testid="body-info">
                <div className="title-row">
                  <h3>{b.id} <span className="muted">{Object.keys(b.shape)[0]}{b.fixed ? ' · fixed' : ''}</span></h3>
                  <Button onClick={() => editMech(b.id)}>Edit…</Button>
                </div>
                <p>Position {pos.map((v) => (v * 1000).toFixed(1)).join(', ')} mm</p>
                {joints.length > 0 && <p>Joints {joints.map((j) => `${j.id} (${j.kind ?? 'revolute'}, to ${j.a === b.id ? j.b : j.a})`).join(', ')}</p>}
                {touching.length > 0 && <p>Touching {touching.join(', ')}</p>}
                {mounted.length > 0 && <p>Carries {mounted.join(', ')}</p>}
              </section>
            );
          })()}
          <section>
            {wireSel ? (
              (() => {
                const net = wireNets!.net.get(wireSel.a)!;
                const pins = [...wireNets!.net].filter(([, n]) => n === net).map(([p]) => p);
                const kind = wireNets!.kind[net];
                const custom = !!wireSel.color && !WIRE_COLORS.some(([, c]) => c === wireSel.color);
                return (
                  <div data-testid="wire-inspector">
                    <div className="title-row">
                      <h3>{wireSel.id} <span className="muted">wire</span></h3>
                      <Button className="danger" title="Delete (Del)" onClick={() => removeWire(wireSel.id)}>Delete</Button>
                    </div>
                    <p>{wireSel.a} → {wireSel.b}</p>
                    <p className="muted" data-testid="wire-net">{kind === 'signal' ? 'Signal' : kind === 'ground' ? 'Ground' : 'Supply'} net: {pins.join(', ')}</p>
                    <fieldset className="swatches">
                      <legend>Colour</legend>
                      <div className="accent-row" role="group" aria-label="Wire colour">
                        <Button className={!wireSel.color ? 'accent-swatch auto on' : 'accent-swatch auto'} title="Auto (by net)" aria-label="Auto (by net)" aria-pressed={!wireSel.color} onClick={() => exec({ cmd: 'updateWire', wire: { ...wireSel, color: undefined } })} />
                        {WIRE_COLORS.map(([name, c]) => (
                          <Button key={c} className={wireSel.color === c ? 'accent-swatch on' : 'accent-swatch'} style={{ background: c }} title={name} aria-label={name} aria-pressed={wireSel.color === c} onClick={() => exec({ cmd: 'updateWire', wire: { ...wireSel, color: c } })} />
                        ))}
                        <label className={custom ? 'accent-custom on' : 'accent-custom'} style={custom ? { background: wireSel.color, borderStyle: 'solid' } : undefined} title="Custom wire colour">
                          <input type="color" aria-label="Custom wire colour" value={wireSel.color ?? '#808080'} onChange={(e) => exec({ cmd: 'updateWire', wire: { ...wireSel, color: e.target.value } })} />
                          {!custom && <Icon name="plus" />}
                        </label>
                      </div>
                    </fieldset>
                    {((wireSel.points?.length ?? 0) > 0 || wireSel.free) && (
                      <Button onClick={() => exec({ cmd: 'updateWire', wire: { ...wireSel, points: undefined, free: undefined } })}>{wireSel.points?.length ? `Straighten (${wireSel.points.length} ${wireSel.points.length === 1 ? 'bend' : 'bends'})` : 'Straighten'}</Button>
                    )}
                    <p className="muted">Drag a round end onto another pin to reconnect it. Drag anywhere on the wire to pull out a bend, or double-click where you want one. Every corner is a bend: drag it to move it, double-click it to remove it (its neighbours are then joined straight, slanted if need be). Straighten goes back to automatic right angles.</p>
                  </div>
                );
              })()
            ) : selection.length > 1 ? (
              <>
                <h3>{selection.length} parts selected</h3>
                <p className="muted">{selection.join(', ')}</p>
                <p className="muted">Drag any of them to move them together. The canvas tools copy, cut, delete, rotate or mirror them all.</p>
              </>
            ) : !sel ? (
              <p className="muted">Select a part or a wire to see its settings. Drag from one pin to another to wire them. Shift+click or Shift+drag selects several parts.</p>
            ) : (
              <>
                <div className="title-row">
                  <h3>{sel.id} <span className="muted">{partDef(sel.kind)?.name ?? sel.kind}</span></h3>
                  <Button className="danger" title="Delete (Del)" onClick={() => removePart(sel.id)}>Delete</Button>
                </div>
                {(() => {
                  // Pins seated in breadboard holes, by breadboard.
                  const holes = new Map<string, string[]>();
                  for (const w of project!.wires.filter((x) => x.contact && x.a.startsWith(`${sel.id}.`))) {
                    const [bb, hole] = w.b.split('.');
                    holes.set(bb, [...(holes.get(bb) ?? []), hole]);
                  }
                  return holes.size > 0 && <p className="muted" data-testid="seated">{[...holes].map(([bb, h]) => `In ${bb}: ${h.join(', ')}`).join(' · ')}</p>;
                })()}
                {report?.radios?.[sel.id] && <p className="muted">ESP-NOW MAC {report.radios[sel.id]}</p>}
                {accurate.includes(sel.id) && <p className="badge" data-testid="mode">Accurate mode: HEX firmware, run instruction by instruction</p>}
                {isBoard(sel.kind) && <Button onClick={() => (setCodeBoard(sel.id), setTab('sketch'))}>Edit sketch</Button>}
                {sel.kind.startsWith('user/') && <Button onClick={() => editComponent(partDef(sel.kind)!)}>Edit component</Button>}
                {Object.entries({ ...partDef(sel.kind)?.model.params, ...sel.params })
                  .filter(([k]) => (k !== 'accurate' || partDef(sel.kind)?.board?.mcu === 'ATmega328P') && (k !== 'sketch' || partDef(sel.kind)?.board?.firmware === 'micropython'))
                  .map(([k, v]) =>
                    FLAGS.has(k) ? (
                      <label key={k} className="field">
                        {PARAM_LABELS[k] ?? k}
                        <Checkbox defaultChecked={v >= 0.5} key={`${sel.id}.${k}.${v}`} onChange={(e) => exec({ cmd: 'setParam', part: sel.id, key: k, value: e.target.checked ? 1 : 0 })} />
                      </label>
                    ) : (
                      <label key={k} className="field">
                        {PARAM_LABELS[k] ?? k}
                        <NumberInput key={`${sel.id}.${k}.${v}`} value={v} step="any" onCommit={(value) => exec({ cmd: 'setParam', part: sel.id, key: k, value })} />
                      </label>
                    ),
                  )}
                {partDef(sel.kind)?.board?.mcu === 'ATmega328P' && (
                  <div className="field">
                    Run .hex firmware
                    <FileButton
                      input={{
                        className: 'file-overlay',
                        accept: '.hex',
                        'aria-label': 'Load HEX firmware',
                        onChange: (e) => (e.target.files?.[0] && loadHex(sel.id, e.target.files[0]), (e.target.value = '')),
                      }}
                    >
                      Choose .hex…
                    </FileButton>
                  </div>
                )}
                {['ATmega328P', 'ESP32'].includes(partDef(sel.kind)?.board?.mcu ?? '') && (backend?.flash || capabilities().webSerial) && (
                  <>
                    {backend?.ports && (
                      <label className="field">
                        Serial port
                        <Select value={port} onFocus={() => backend.ports!().then(setPorts)} onChange={(e) => setPort(e.target.value)}>
                          <option value="">choose…</option>
                          {ports.map((p) => (
                            <option key={p}>{p}</option>
                          ))}
                        </Select>
                      </label>
                    )}
                    <div className="field">
                      Flash a real board
                      <FileButton
                        input={{
                          className: 'file-overlay',
                          accept: partDef(sel.kind)?.board?.mcu === 'ESP32' ? '.bin' : '.hex',
                          'aria-label': 'Flash firmware to a real board',
                          onChange: (e) => (e.target.files?.[0] && flashFile(sel.kind, e.target.files[0]), (e.target.value = '')),
                        }}
                      >
                        Choose {partDef(sel.kind)?.board?.mcu === 'ESP32' ? '.bin' : '.hex'}…
                      </FileButton>
                    </div>
                    {flashing && <p role="status">{flashing}</p>}
                  </>
                )}
                {LIVE[modelOf(sel.kind)]?.map(({ key, label, min, max, log }) => {
                  const value = liveValue(sel, key);
                  const set = (v: number) => setLiveValue(sel.id, key, v);
                  return key === 'mode' ? (
                    <label key={key} className="field">
                      {label}
                      <Select value={value >= 0.5 ? '1' : '0'} onChange={(e) => set(+e.target.value)}>
                        <option value="0">DC volts (V–COM)</option>
                        <option value="1">DC amps (A–COM)</option>
                      </Select>
                    </label>
                  ) : key === 'on' ? (
                    <label key={key} className="field">
                      {label}
                      <Checkbox checked={value > 0.5} onChange={(e) => set(e.target.checked ? 1 : 0)} />
                    </label>
                  ) : (
                    <label key={key} className="field">
                      {label}
                      <input
                        type="range"
                        min={log ? Math.log10(min) : min}
                        max={log ? Math.log10(max) : max}
                        step={0.01}
                        value={log ? Math.log10(value) : value}
                        onChange={(e) => set(log ? 10 ** +e.target.value : +e.target.value)}
                      />
                    </label>
                  );
                })}
                {(() => {
                  const d = report?.displays?.[sel.id];
                  return d?.kind === 'text' && (
                    <pre className="field" aria-label={`${sel.id} shows`}>
                      {d.on ? d.rows.join('\n') : '(display off)'}
                    </pre>
                  );
                })()}
                {(() => {
                  const a = report?.actuators?.[sel.id];
                  return a && (
                    <div className="field" aria-label={`${sel.id} state`}>
                      {a.kind === 'servo' ? `Angle ${a.angle_deg}°` : a.kind === 'stepper' ? `Shaft ${a.angle_deg}° (${a.steps} half-steps)` : a.kind === 'motor' ? `Output shaft ${a.rpm} rpm` : a.hz > 0 ? `Tone ${Math.round(a.hz)} Hz` : 'Silent'}
                    </div>
                  );
                })()}
              </>
            )}
          </section>
          <section className="grow">
            <div className="tabs">
              <Button className={tab === 'serial' ? 'on' : ''} onClick={() => setTab('serial')}>Serial monitor</Button>
              <Button className={tab === 'sketch' ? 'on' : ''} onClick={() => setTab('sketch')}>Sketch</Button>
              <Button className={tab === 'analysis' ? 'on' : ''} onClick={() => setTab('analysis')}>Analysis</Button>
              {editing && <Button className={tab === 'component' ? 'on' : ''} onClick={() => setTab('component')}>Component</Button>}
              {editingMech && <Button className={tab === 'bench' ? 'on' : ''} onClick={() => setTab('bench')}>Bench</Button>}
            </div>
            {tab === 'bench' && editingMech ? (
              <MechEditor key={JSON.stringify(editingMech) + mechFocus} mech={editingMech} importUrdf={importUrdf} exportUrdf={exportUrdf} focus={mechFocus} save={saveMech} remove={mech ? () => saveMech(null) : undefined} close={closeMech} />
            ) : tab === 'component' && editing ? (
              <ComponentEditor
                key={editing.id}
                def={editing}
                save={saveComponent}
                remove={editing.id === 'user/' ? undefined : () => (exec({ cmd: 'removeComponent', kind: editing.id }), closeEditor())}
                close={closeEditor}
              />
            ) : tab === 'analysis' ? (
              project && <Analysis project={project} report={report} exec={exec} />
            ) : tab === 'sketch' ? (
              !code ? (
                <p className="muted">Add a board from the Boards list to write its sketch.</p>
              ) : (
                <>
                  <div className="row">
                    {boardParts.length > 1 ? (
                      <Select className="sketch-select" value={code.id} onChange={(e) => setCodeBoard(e.target.value)} aria-label="Sketch board">
                        {boardParts.map((p) => (
                          <option key={p.id} value={p.id}>{p.id}</option>
                        ))}
                      </Select>
                    ) : (
                      <b>{code.id}</b>
                    )}
                    <span className="muted">
                      {isPython(code) ? 'MicroPython main.py' : accurateParam(code) ? 'Arduino sketch · accurate mode' : 'Arduino sketch · fast mode'}
                    </span>
                  </div>
                  <CodeEditor language={isPython(code) ? 'python' : 'cpp'} value={codeText} onChange={(e) => setSketches((s) => ({ ...s, [code.id]: e.target.value }))} aria-label="Sketch source" />
                  <Button className="primary" onClick={build} disabled={building}>{building ? 'Building…' : isPython(code) ? 'Run script' : 'Build & run'}</Button>
                </>
              )
            ) : (
              <>
                {tab === 'serial' && monitored.length > 1 && (
                  <Select className="serial-select" value={monitorBoard} onChange={(e) => setMonitor(e.target.value)} aria-label="Serial monitor board">
                    {monitored.map((b) => (
                      <option key={b} value={b}>{b}</option>
                    ))}
                  </Select>
                )}
                <pre data-testid="serial" ref={outRef}>{serial}</pre>
                {tab === 'serial' && monitorBoard && boards.includes(monitorBoard) && (
                  <form className="serial-input" onSubmit={sendSerial}>
                    <TextInput name="line" placeholder={`Send to ${monitorBoard} (Enter)`} aria-label="Serial input" autoComplete="off" />
                    <Button type="submit" className="primary">Send</Button>
                  </form>
                )}
              </>
            )}
            {tab === 'sketch' && building && progress < 1 && <p className="muted">Downloading compiler… {Math.round(progress * 100)}% (first build only)</p>}
          </section>
        </aside>
      </main>
      <footer>
        <span className={running ? 'state running' : 'state'}>{running ? 'running' : 'paused'}</span>
        <input
          type="range"
          aria-label="Timeline"
          title="Drag back to rewind; a click or serial input after that starts a new future"
          min={0}
          max={report?.end_ms ?? 0}
          step={1}
          value={report?.t_ms ?? 0}
          disabled={!report?.end_ms}
          onChange={(e) => backend?.seek(+e.target.value)}
        />
        t = {((report?.t_ms ?? 0) / 1000).toFixed(3)} / {((report?.end_ms ?? 0) / 1000).toFixed(3)} s · {report?.events ?? 0} events · trace {report?.trace_hash ?? '-'}
        <span className="hint">
          Drag pin → pin to wire · click a wire to edit it, drag it to bend it · drag to move · scroll to zoom · Del deletes · {running ? 'click buttons and switches to use them' : 'press Run to start'}
        </span>
      </footer>
    </div>
  );
}
