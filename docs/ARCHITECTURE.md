# larptronic Architecture (Phase 1)

Status: **Draft v0.3**, 2026-12-14 (v0.2: A1–A3 and toolchain question answered; v0.3: descoping applied, see §11.1 "Deferred to Phase 2"). Owner: architecture. No implementation code exists yet.
Scope: desktop-first (Tauri) electronics + mechanics/robotics simulation and design workbench, also shipped as a static web app on GitHub Pages. Everything runs client-side.

Reading guide: §1 frames the problem, §2–§9 are the design, §10–§11 cover verification and delivery plan, §12 collects the Architecture Decision Records (ADRs). Items marked **⚠ Unverified** are claims I am not certain of; each one has an owner task in the M0 spike list (§11.2).

---

## 1. Assumptions, risks, open questions

### 1.1 Assumptions (proceeding on these)

| # | Assumption | Impact if wrong |
|---|---|---|
| A1 | **Confirmed:** the application is open source, MIT/Apache-2.0 dual license. | Changes how we may ship OCCT (LGPL-2.1) inside WASM and GPL sidecars; see §8.5. |
| A2 | **Confirmed:** team of 2–3 engineers (≈ 2.5 FTE, ≈ 115 productive ew/year). Estimates in §11 are in engineer-weeks (ew). | Calendar in §11.1; work is mostly sequential, little parallelism between M1a and M1b. |
| A3 | **Confirmed priority:** Phase 1 boards are Arduino Uno/Nano/Mega (AVR, fast + accurate) and ESP32 classic (Xtensa, **fast mode only**). RP2040 and ESP32-C3 accurate emulation move to Phase 2; their design (§4.4) is kept so the `Device` contract already fits them. | Xtensa accurate emulation would add ≥ 30 ew and high risk, so ESP32 fidelity rests entirely on fast mode (§4.3, R3). |
| A4 | Circuits of interest are hobby/education scale: ≤ 2 000 parts, ≤ 5 000 nets, ≤ 8 boards per project. | Solver and render budgets in §7.7 are sized for this. |
| A5 | Code signing certificates (Apple Developer ID, Windows EV/OV) are not available at first. Unsigned desktop builds are acceptable for early releases. | Gatekeeper/SmartScreen warnings; macOS auto-update UX degraded. |
| A6 | Primary browsers: Chromium-based (full features), Firefox and Safari (no WebSerial/WebUSB → no flashing, download firmware instead). | Capability matrix §2.3. |
| A7 | "No server" also forbids a CORS proxy we host. Desktop has CORS-free networking; web reaches only CORS-enabled endpoints. | Library/board-index downloads on web are curated bundles (§8.6). |

### 1.2 Top risks (summary; full table with mitigations in §11.4)

1. **OCCT in WASM**: bundle size, build complexity, Emscripten toolchain drift. Measured in M1b: 3.45 MB brotli (13.9 MB raw) for the modelling and STEP toolkits plus the executor (see "Web CAD module").
2. **Topological naming** in the parametric CAD timeline (the classic FreeCAD problem).
3. **ESP32 fast-mode fidelity**: it is the only ESP32 path in Phase 1, so FreeRTOS tasks, dual-core semantics and Wi-Fi APIs must be modeled at API level (§4.3).
4. **Fast-mode fidelity gap**: sketches/libraries that poke registers directly (FastLED, IRremote, `PORTB |=`).
5. **Cross-target determinism** (native vs WASM): floating point transcendental functions, map ordering, NaN bits.
6. **Scope**: Phase 1 as specified is ~250–330 ew (§11.3). It is a multi-year program for the assumed team.

### 1.3 Resolved questions (2026-12-14)

1. License: MIT/Apache-2.0 open source → OCCT LGPL obligations in WASM are met by publishing sources and build scripts (§8.5).
2. Team: 2–3 engineers → Phase 1 ≈ 2.0–2.6 years (§11.1); a descoping option is listed there.
3. Boards: AVR + ESP32 classic first; RP2040 and ESP32-C3 accurate deferred to Phase 2.
4. Web toolchain: a lazily downloaded in-browser compiler (≤ 60 MB brotli, cached) is acceptable → C++ fast mode on web from M0.

---

## 2. System overview and platform abstraction

### 2.1 Context diagram

```mermaid
flowchart LR
  subgraph UI["Frontend (React + TS, same code in Tauri webview and browser)"]
    App["App shell / docking"] --> Stores["Zustand stores (doc replica, UI, sim status)"]
    App --> Viewports["Viewports (three.js WebGL2)"]
    App --> Editors["Code editor, serial monitor, inspectors"]
    Stores --> BA["Backend API: SimBackend / CadBackend / ToolchainBackend / Platform"]
    Viewports --> FB["FrameBus (binary sim frames)"]
  end

  BA -->|"capability detection at startup"| T{"Tauri present?"}
  T -->|yes| Native
  T -->|no| Web

  subgraph Native["Desktop: Rust process (src-tauri)"]
    NCore["app-core + sim-core (native)"]
    NCad["cad-kernel + OCCT (native, cxx)"]
    NTool["Sidecar manager: clang, arduino-cli, espflash, picotool, clangd"]
    NPlat["serialport, fs, http (CORS-free)"]
  end

  subgraph Web["Browser: Web Workers"]
    WCore["core worker: sim-wasm (app-core + sim-core)"]
    WCad["cad worker: OCCT Emscripten + shared C++ executor"]
    WTool["toolchain worker: clang-wasm / MicroPython (lazy)"]
    WPlat["OPFS, WebSerial, WebUSB, File System Access"]
  end
```

### 2.2 Backend interfaces (TypeScript, frontend-facing)

The UI never imports Tauri or worker code directly. It receives one `Backend` object at startup.

```ts
interface Backend {
  sim: SimBackend;           // document + simulation (one authority: app-core)
  cad: CadBackend;           // geometry regeneration, tessellation, import/export
  toolchain: ToolchainBackend;
  platform: PlatformServices;
  capabilities: Capabilities;
}

interface SimBackend {
  // control plane (JSON-serialisable, mirrors Rust `Command`/`Query` enums)
  execute(cmd: Command): Promise<CommandResult>;        // returns DocPatch + inverse id
  query<Q extends Query>(q: Q): Promise<QueryResult<Q>>;
  undo(): Promise<DocPatch>; redo(): Promise<DocPatch>;
  onPatch(cb: (p: DocPatch) => void): Unsubscribe;      // patches from automation/replay
  onDiagnostics(cb: (d: DiagnosticDelta) => void): Unsubscribe;
  // data plane (binary)
  onFrame(cb: (f: SimFrame) => void): Unsubscribe;      // ≤ 60 Hz, transferable ArrayBuffer
  releaseFrame(f: SimFrame): void;                      // return buffer to pool
  sim: { run(opts: RunOpts): Promise<void>; pause(): Promise<void>;
         step(dt_ps: bigint): Promise<void>; seek(t_ps: bigint): Promise<void>; };
}

interface Capabilities {
  nativeSerial: boolean; webSerial: boolean; webUsb: boolean;
  sidecarToolchains: boolean; wasmToolchain: boolean;
  corsFreeHttp: boolean; realFilesystem: boolean; opfs: boolean;
  webgpu: boolean; sharedArrayBuffer: boolean;  // informational only; never required
}
```

Implementations:

| Package | Transport | Notes |
|---|---|---|
| `backend-tauri` | Tauri v2 `invoke` for commands; `tauri::ipc::Channel` for frames/patches (raw bytes for frames) | Commands and frames run on dedicated Rust threads, never the main thread. |
| `backend-wasm` | `postMessage` to the core worker; frames as transferable `ArrayBuffer`s from a pool of 3 | No SharedArrayBuffer needed. |

Detection: `const isTauri = '__TAURI_INTERNALS__' in globalThis;` Desktop may also force the WASM backend with a debug flag; this doubles as a parity test (§10.6).

### 2.3 Platform capabilities

| Capability | Desktop (Tauri) | Web (Chromium) | Web (Firefox/Safari) | Fallback |
|---|---|---|---|---|
| Serial (monitor, flash AVR/ESP) | `serialport` crate | WebSerial | ✗ | Download `.hex/.bin`, instructions |
| USB (RP2040 PICOBOOT, **Phase 2**) | `rusb`/picotool sidecar | WebUSB | ✗ | Download `.uf2`; drag to drive |
| UF2 mass-storage copy | fs write to mounted drive | File System Access API (directory picker) | ✗ | Download |
| Compile C/C++ (fast mode) | clang sidecar | clang-wasm worker (lazy) | same | Precompiled examples |
| Compile for real MCU (accurate/flash) | arduino-cli sidecar | ✗ in Phase 1 (upload hex/elf/uf2) | ✗ | Precompiled examples |
| MicroPython | WASM port (both) | WASM port | WASM port | — |
| Filesystem | real folders (tauri fs, scoped) | OPFS + optional File System Access | OPFS | Zip import/export |
| HTTP without CORS | Rust `reqwest` via plugin | ✗ | ✗ | Curated bundles on Pages |
| GPU | WebGL2 (WebView2, WKWebView, WebKitGTK) | WebGL2, WebGPU optional | WebGL2 | — |

`PlatformServices` exposes only these abstract operations: `serial.list/open`, `usb.requestDevice`, `fs.{openProject, saveProject, pickFile, exportFile}`, `http.fetch` (desktop only), `toolchain.ensureInstalled(id)`. Flashing protocols are **sans-IO** Rust state machines (`flash-proto`) driven over a byte-stream handle provided by the platform; see ADR-017.

---

## 3. Repository and workspace layout

### 3.1 Tree

```
/
├─ Cargo.toml                 # workspace, shared [workspace.package] version
├─ crates/
│  ├─ sim-core/               # virtual time, scheduler, pin/net model, Device trait, snapshot, trace
│  ├─ circuit-solver/         # digital resolution + MNA DC solver + circuit checks
│  ├─ devices/                # behavioral models: LED, button, pot, servo, DC motor, SSD1306, NeoPixel, sensors…
│  ├─ mcu-fast/               # wasmi host for sketch.wasm, HAL ABI, API-level peripherals, radio (ESP-NOW)
│  ├─ mcu-accurate/           # avr/, armv6m/ + rp2040/, rv32/ + esp32c3/ (features per family)
│  ├─ physics/                # rapier3d wrapper, kinematics, joint graph, gears, drone analyzers (hexapod in Phase 2)
│  ├─ cad-kernel/             # feature timeline, sketch constraint solver, regen planner, kernel op IR
│  ├─ occt-bridge/            # C++ executor over OCCT + cxx bindings (native) + Emscripten build (web)
│  ├─ part-library/           # part schema types, loader, validation, index, built-in parts (data dir)
│  ├─ project-format/         # on-disk format, canonical JSON, migrations, zip/URL codecs
│  ├─ app-core/               # document model, Command/Query/Patch, undo log, netlist compile, orchestration
│  ├─ script-host/            # Rhai sandbox for user component behaviors
│  ├─ flash-proto/            # sans-IO STK500v1 (PICOBOOT in Phase 2); ESP via espflash (desktop) / esptool-js (web)
│  ├─ sim-wasm/               # wasm-bindgen facade = core worker entry
│  └─ lt-cli/                 # headless runner: tests, golden traces, later MCP/automation host
├─ src-tauri/                 # Tauri app: native backend, platform services, sidecar manager
├─ web/                       # pnpm workspace
│  ├─ apps/workbench/         # Vite + React app (shared by desktop and web)
│  ├─ packages/backend-api/   # interfaces + generated TS types (ts-rs)
│  ├─ packages/backend-tauri/
│  ├─ packages/backend-wasm/  # worker bootstrap, message protocol, buffer pool
│  ├─ packages/renderer/      # three.js scenes: circuit canvas, 3D bench, flat layout
│  ├─ packages/ui/            # dockview panels, inspectors, editor (CodeMirror 6)
│  └─ packages/workers/       # cad worker + toolchain worker glue
├─ parts/                     # authored part data (JSON + SVG + glTF), license-tagged per pack
├─ toolchain/                 # Arduino-compatible HAL headers/runtime for fast mode (in-house, MIT)
├─ tests/                     # firmware corpus, golden traces, e2e (Playwright)
└─ .github/workflows/
```

### 3.2 Crate dependency graph

```mermaid
flowchart TD
  pf[project-format] --> pl[part-library]
  ac[app-core] --> pf
  ac --> pl
  ac --> sc[sim-core]
  ac --> cs[circuit-solver]
  ac --> ck[cad-kernel]
  ac --> ph[physics]
  ac --> mf[mcu-fast]
  ac --> ma[mcu-accurate]
  ac --> dv[devices]
  ac --> sh[script-host]
  cs --> sc
  dv --> sc
  mf --> sc
  ma --> sc
  ph --> sc
  sh --> sc
  ck -.->|"op IR only; no link to OCCT"| ob[occt-bridge]
  sw[sim-wasm] --> ac
  cli[lt-cli] --> ac
  cli --> ob
  tauri[src-tauri] --> ac
  tauri --> ob
  tauri --> fp[flash-proto]
```

Rule: every crate except `occt-bridge` and `src-tauri` is **pure Rust, `no_std`-agnostic in spirit, no OS calls, no wall-clock, no threads** and must build for `wasm32-unknown-unknown`. CI enforces this (§9).

### 3.3 Crate responsibilities and public APIs (signatures are design, not code)

| Crate | Responsibility | Key public API |
|---|---|---|
| `sim-core` | Time base, event queue, net/pin state store, `Device` trait, snapshot/restore, trace recorder | `SimTime(u64 ps)`, `Scheduler::{schedule, run_until}`, `trait Device { fn on_event(&mut self, ctx, ev); fn pins(&self) -> &[PinId]; fn snapshot(&self) -> Bytes }`, `NetStore`, `Trace::{record, iter}` |
| `circuit-solver` | Island partition, digital strength resolution, MNA + Newton DC, two-state PWM solve, rule checks | `Netlist::compile(&Doc)`, `Solver::solve_dirty(&mut NetStore) -> SolveReport`, `trait Solver` (DC now, `TransientSolver` later), `Checks::run(&Ctx) -> Vec<Diagnostic>` |
| `devices` | Behavioral models of parts; bus device models (I²C/SPI/UART transaction level) | `trait BusDevice { fn i2c(&mut self, tx: I2cTxn) -> I2cResp; … }`, `DeviceRegistry::create(model_id, params)` |
| `mcu-fast` | Load sketch.wasm into wasmi, HAL import table, virtual time via fuel, ISR dispatch, radio medium | `FastBoard::new(BoardProfile, wasm_bytes)`, `impl Device for FastBoard` |
| `mcu-accurate` | Instruction-level cores + on-chip peripherals; ELF/HEX/UF2 loaders | `AvrBoard`, `Rp2040Board`, `Esp32c3Board`, all `impl Device`; `Firmware::load(bytes)` |
| `physics` | Rigid bodies, multibody joints, collisions, kinematics (FK/IK), gear/transmission graph, analyzers | `World::step(dt)`, `JointGraph::propagate()`, `analyze_drone(&Robot) -> DroneReport`, `analyze_hexapod(..)` |
| `cad-kernel` | Feature timeline, parameters/expressions, sketch solver, regen planning → kernel op IR, persistent naming references | `Timeline::regen_plan(from) -> OpProgram`, `SketchSolver::solve(&Sketch) -> SolveResult`, `ParamTable::eval` |
| `occt-bridge` | C++ executor for `OpProgram` on OCCT; tessellation; STEP/STL import, STEP/STL export (IGES in Phase 2); naming map | C ABI: `execute(program_bytes) -> result_bytes`; `import_step(bytes)`, `export(shape_ids, format)` |
| `part-library` | Part schema, validation, indexing, pack loading | `PartDef`, `PartIndex::search`, `Pack::load(bytes)` |
| `project-format` | Versioned folder/zip format, canonical JSON writer, migrations, URL codec | `Project::{read, write}`, `migrate(json) -> json`, `encode_share_url`, `decode_share_url` |
| `app-core` | **The authority.** Document model, command bus, undo/redo log, netlist compilation, orchestrates sim and CAD regen | `Core::execute(Command) -> Result<CommandResult>`, `Core::query`, `Core::tick(wall_budget) -> Option<FrameBytes>` |
| `script-host` | Rhai engine with op budget; exposes pin/param API to user components | `ScriptDevice::new(src, budget) -> impl Device` |
| `flash-proto` | Sans-IO flashing state machines | `Stk500::new(image).feed(bytes) -> Action` |
| `sim-wasm` | wasm-bindgen exports; message decoding; frame buffer pool | `init`, `handle(msg_bytes)`, `tick()` |
| `lt-cli` | Headless runs for CI and future automation | `lt run project --for 10s --trace out.vcd`, `lt test` |

### 3.4 Library choices (comparisons; picks in bold)

**CAD kernel** (ADR-006)

| Option | License | B-rep | Fillets/shell/loft robustness | STEP/IGES | WASM | Verdict |
|---|---|---|---|---|---|---|
| **OpenCascade (OCCT)** | LGPL-2.1 + exception | Yes | Mature (imperfect, best available open source) | Yes, both | Yes via Emscripten (opencascade.js proves it) | **Pick** |
| Truck (Rust) | Apache/MIT | Yes | Booleans present; fillets/shell immature ⚠ | STEP partial | Native Rust → easy | Watch list; revisit yearly |
| Fornjot (Rust) | 0BSD | Early | No | No | Yes | Too early |
| Manifold | Apache-2.0 | Mesh only | No fillets | No | Yes | Use only for fast mesh booleans/preview if needed |

**2D sketch constraint solver** (ADR-007)

| Option | License | Fit | Verdict |
|---|---|---|---|
| SolveSpace `slvs` | GPL-3.0 | Good solver, GPL incompatible with A1 | Reject |
| FreeCAD PlaneGCS | LGPL-2.1 | C++, coupled to FreeCAD types | Reject (port effort ≈ write) |
| **In-house Rust**: graph decomposition + Levenberg–Marquardt on `faer`, DOF/redundancy via rank of Jacobian | ours | Pure Rust, runs in core worker, deterministic | **Pick** |

**Physics** (ADR-008)

| Option | License | Determinism | Multibody joints | WASM | Verdict |
|---|---|---|---|---|---|
| **Rapier3d** (+ parry3d) | Apache-2.0 | Cross-platform with `enhanced-determinism` | Yes (impulse + reduced-coordinate multibody) | Yes | **Pick** |
| Avian | MIT/Apache | Bevy-coupled | Yes | Yes | Reject (ECS coupling) |
| Bullet/MuJoCo via C | zlib/Apache | Platform-dependent | Excellent (MuJoCo) | Emscripten only | Reject for core; MuJoCo noted as future "high-fidelity robot" plugin |

Kinematics: **`urdf-rs`** (parse) + in-house FK/IK (DLS Jacobian IK, analytic 3-DOF leg IK for hexapods in Phase 2). The `k` crate is an option but adds `nalgebra` version coupling with Rapier; decide in M1c spike.

**MCU emulation** (ADR-004)

| Family | Options | Pick |
|---|---|---|
| AVR (ATmega328P/2560) | simavr (GPL-3, C), avr8js (MIT, TS), in-house Rust | **In-house Rust** (~130 instructions; peripherals: GPIO, timers 0/1/2, USART, TWI, SPI, ADC, EEPROM, watchdog). avr8js/simavr used only as black-box differential oracles in CI. |
| RP2040 (**Phase 2**) | rp2040js (MIT, TS), unicorn (GPL-2), in-house | **In-house ARMv6-M interpreter + RP2040 peripherals** (SIO, GPIO, timers, UART, I²C, SPI, PWM, ADC, DMA, **PIO**). Boot ROM: Raspberry Pi's BSD-3 bootrom image. |
| ESP32-C3 (RV32IMC, **Phase 2**) | QEMU-Espressif (GPL-2), in-house | **In-house RV32IMC core + peripherals**; ROM functions high-level emulated (HLE) unless ROM image license allows redistribution ⚠ Unverified. Wi-Fi/ESP-NOW **not** in accurate mode (closed blob talks to undocumented MAC). |
| ESP32 classic (Xtensa LX6) | QEMU-Espressif only | **Fast mode only** in Phase 1 (priority board, see §4.3 ESP32 profile). |

**Other picks**

| Concern | Pick | Why (alternatives) |
|---|---|---|
| Linear algebra | `faer` (dense + sparse LU) | Pure Rust, fast, WASM-OK (`nalgebra` kept where Rapier requires it) |
| Sketch WASM runtime (fast mode) | `wasmi` | Pure Rust interpreter → identical semantics native/web, fuel metering, resumable host calls (ADR-003) |
| User behavior scripts | `rhai` | Pure Rust, op-count limits, no I/O by default, deterministic (ADR-011) |
| Serialization (control) | `serde_json` + `ts-rs` generated TS types | Debuggable, schema-checked in CI |
| Serialization (snapshots) | `postcard` | Compact, `no_std`, stable |
| Deterministic math | `libm` crate for all transcendental functions | Same bits on native/WASM (ADR-016) |
| Frontend state | Zustand | Small, selector-based, works outside React |
| Docking | dockview | MIT, no deps, floating groups, serializable layout |
| Code editor | CodeMirror 6 | Smaller and more modular than Monaco; LSP client works with desktop clangd sidecar |
| 3D/2D rendering | three.js (WebGL2; WebGPURenderer optional) + troika-three-text | One GPU stack for all viewports (ADR-009) |
| Build | Vite, pnpm, `cargo build --target wasm32-unknown-unknown` + `wasm-bindgen-cli` (pinned) + `wasm-opt` | wasm-pack maintenance changed hands in 2025 ⚠; pinning the CLI directly removes that dependency |

---

## 4. Simulation engine

### 4.1 Virtual time and scheduler

- `SimTime = u64` **picoseconds** (exact for 16 MHz = 62 500 ps; wraps after ~213 days of virtual time; assert on overflow).
- Discrete-event scheduler: binary heap keyed by `(time, seq)`; `seq` is a monotonically increasing u64 → deterministic tie-break.
- Three kinds of participants:

| Kind | Examples | How it advances |
|---|---|---|
| Clocked | Accurate MCU cores | `run_until(t_limit)` in batches; a batch ends early on any external effect (pin write, peripheral event) |
| Event-driven | Timers, UART byte shifts, fast-mode boards, devices, scripts | Scheduled events |
| Continuous | Physics (fixed `dt` = 1 ms default, 0.25 ms for drones), circuit solver (on demand) | Physics: periodic event; solver: "dirty" flag flushed before any read |

```mermaid
flowchart TD
  A["tick(wall_budget)"] --> B["t_target = t_now + rtf * wall_dt (or ∞ if max speed)"]
  B --> C{"next event ≤ t_target and budget left?"}
  C -- no --> F["emit SimFrame if frame interval elapsed; return"]
  C -- yes --> D["pop event (time, seq)"]
  D --> E["dispatch to participant: device / MCU batch / physics step"]
  E --> G{"pins or params changed?"}
  G -- yes --> H["mark islands dirty"]
  G -- no --> C
  H --> I["lazy solve on next read or at end of instant"] --> C
```

- The core never reads a clock. The host (`src-tauri` thread loop or worker `setTimeout(0)` loop) calls `tick(wall_budget_ms, wall_dt)`; the core reports achieved real-time factor (RTF).
- Modes: real time (RTF target 1, catch-up capped at 4 frames), fixed RTF (0.01–100), max speed, single step (event or Δt), run-to-breakpoint (pin condition, serial pattern, virtual time).

### 4.2 Pin and net model (shared by both firmware modes)

```mermaid
flowchart LR
  subgraph Board["Board device (fast or accurate)"]
    FW["firmware"] --> PinCtl["PinController (per MCU pin)"]
  end
  PinCtl -->|"PinDrive {mode, level, duty, freq, strength}"| NS["NetStore"]
  NS --> CSol["circuit-solver (islands)"]
  CSol -->|"node voltages, branch currents"| NS
  NS -->|"PinSense {voltage, logic level, edge}"| PinCtl
  NS --> Dev["devices (LED, servo, sensors)"]
  Dev -->|"PinDrive"| NS
```

- **Static nets**: wires + breadboard strips + part-internal connections, merged with union-find when the document changes (`app-core` "netlist compile"; incremental per edit).
- **Islands**: connected components of nets joined by two-terminal-or-more elements. Solving is per island; one pin change re-solves one island.
- **PinDrive** (what a pin/device imposes):
  - `Input {pull: None|Up(R)|Down(R)}` → high impedance + optional pull resistor (values from board profile, e.g. AVR 20–50 kΩ).
  - `Output {level}` → Thevenin source `V = VDD|0`, `R_out` from board profile (AVR ≈ 25 Ω est.), plus `I_max` for checks.
  - `Pwm {duty, freq}` → see two-state solve, §5.3.
  - `Analog` (ADC input) → high impedance, sense voltage.
  - `Alt {peripheral}` → owned by UART/I²C/SPI peripheral.
- **PinSense**: voltage + derived logic level using the receiving pin's `VIL/VIH` (undefined band reported as `X` and flagged).
- **Shared peripheral layer**: MCU-internal peripherals differ by mode (API-level in fast, register-level in accurate), but **external** devices are shared and speak **transaction level** (I²C txn, SPI frame, UART byte with timestamp). A `PinBusDecoder` turns pin-level activity (bit-banged I²C, software serial) into transactions, and a `PinBusEncoder` does the reverse. Hence a BME280 model works unchanged with a fast-mode Wire call, an accurate-mode TWI peripheral, or bit-banging.

### 4.3 Fast mode (hypothesis H1) — evaluation and design

Verdict: **sound idea, but "without a full toolchain" is the wrong framing**. Real Arduino code uses C++ classes, templates, function pointers, `PROGMEM`, and libraries. Only a real C++ compiler handles that. Fast mode should still avoid *CPU emulation*, but compile the sketch for a virtual target (wasm32) against our HAL.

| Option | Compat with real sketches/libraries | Start latency | Determinism | Effort | Verdict |
|---|---|---|---|---|---|
| C++ subset interpreter (JSCPP-like) | Poor: templates, classes, libraries break | Instant | Good | High, never-ending | Reject |
| Transpile C++ → JS/TS | Poor, same reasons | Fast | Medium | High | Reject |
| Full C++ interpreter (cling) | Good | Slow, huge | Poor | Not WASM-friendly | Reject |
| **clang → wasm32 + in-house Arduino HAL, run in wasmi** | Good for API-level code; register-poking needs shims | 1–3 s desktop, 2–6 s web after toolchain cached ⚠ | Exact (fuel-metered) | Medium | **Pick** |
| MicroPython (WASM port) + `machine` HAL | N/A (Python) | Instant, no compiler | Good | Low | **Also pick** (zero-toolchain path on web) |

Design:

- `toolchain/` provides clean-room, MIT-licensed headers and runtime: `Arduino.h` (digital/analog/time/Serial/attachInterrupt/tone/…), `Wire`, `SPI`, `Servo`, `EEPROM`, ESP32 subset (`WiFi`, `esp_now`, `ledc`, `esp_sleep`, FreeRTOS API), RP2040 subset in Phase 2. Popular **libraries are compiled from their own source** against this HAL when they only use the Arduino API (license of each library stays with the user's build, not with us).
- Register shims: `PORTB`, `DDRB`, `PINB` etc. are defined as proxy objects whose `operator|=`, `&=`, `=` call HAL imports. This covers common direct-port code. Timing-critical bit-banging (WS2812 assembly, IR timing) is detected at compile time (inline `asm`, known library list) and the UI recommends accurate mode.
- Execution: sketch compiled with `-O2 --target=wasm32 -nostdlib` + small libc (picolibc, BSD) → module imports `hal.*`. A post-link pass (Binaryen) inserts `hal.tick(n)` at loop back-edges and function entries with the static op count of the preceding block.
- `hal.tick(n)` advances the board's virtual CPU time by `n × cycles_per_op(board)`. AVR boards are calibrated against the accurate emulator on a benchmark corpus; **ESP32 has no accurate emulator, so it is calibrated once against real-hardware `micros()` measurements** of the same corpus (results committed as data). `delay()`, `millis()`, `micros()` read/advance virtual time.
- **Yielding**: wasmi **resumable calls**: when a host import decides the board must yield (delay, time slice exhausted, blocking `Serial.read`), it returns a resumable host trap; the board's `Device` impl resumes it when the scheduler next dispatches the board. ⚠ Unverified: exact wasmi API for resumable host traps in the version we pin; fallback is Binaryen Asyncify (+~30–50% code size).
- **Interrupts**: pending ISRs (pin edge, timer) are dispatched inside `hal.tick`: the host calls the exported `__isr_dispatch(n)` re-entrantly on top of the current stack, mirroring hardware semantics. ⚠ Verify wasmi re-entrancy from a host function in M0.
- Performance target: ≥ 10× real time for a 16 MHz Uno sketch on desktop, ≥ 3× on web (wasmi is an interpreter running inside WASM on web). `delay()`-heavy sketches run far faster because idle time is skipped. ⚠ Must be benchmarked in M0.
- Rejected engine alternative: browser-native WASM + wasmtime on desktop. Faster, but two engines → divergent fuel/timing semantics and no cross-target determinism.

**ESP32 classic fast-mode profile** (the only ESP32 path in Phase 1):
- **FreeRTOS subset** (`xTaskCreate[PinnedToCore]`, `vTaskDelay`, queues, semaphores, mutexes, event groups, software timers, task notifications): each task is a separate pending wasmi resumable call on the same instance. Each task gets its own shadow-stack region in linear memory (sized from `xTaskCreate`'s stack argument); the host saves/restores the `__stack_pointer` global on every switch. Scheduling follows FreeRTOS rules (fixed priority, round-robin time slice of 1 tick = 1 ms) with two deterministic run queues for core 0/1, interleaved per quantum. ⚠ Verify that wasmi allows several suspended resumable calls on one store (M0 spike 1); fallback: Asyncify with one stack buffer per task.
- **Wi-Fi model**: `WiFi.begin` joins a virtual access point (configurable delay/failure); a virtual LAN carries UDP/TCP between simulated boards at message level; `HTTPClient` goes through a host gateway (desktop: real HTTP via Rust, CORS-free; web: CORS-enabled endpoints only); `WebServer` sketches are reachable from a built-in request panel. Packet timing comes from a simple PHY-rate + latency model.
- ESP-NOW, `ledc` PWM, ADC (with the ESP32's nonlinearity from part data), touch pins, `esp_sleep` power states, `Preferences`/NVS backed by a per-board virtual flash file.
- MicroPython's WASM port runs with an ESP32 board profile (`machine.Pin`, `PWM`, `ADC`, `I2C`, `network` subset) as the zero-compiler path.

### 4.4 Accurate mode (hypothesis H2) — evaluation and design

Verdict: **right for AVR (Phase 1); feasible for RP2040 and ESP32-C3 (deferred to Phase 2 per A3); wrong for ESP32 classic (Xtensa).**

| Target | Clock | Expected RTF native / web ⚠ estimates | Notes |
|---|---|---|---|
| ATmega328P | 16 MHz | 10–30× / 3–10× | Straightforward; reference: datasheet + AVR Instruction Set Manual |
| RP2040 (Phase 2) | 125 MHz × 2 cores | 0.5–2× / 0.2–0.8× | PIO is the long pole; cores interleaved per quantum (e.g. 64 instructions) |
| ESP32-C3 (Phase 2) | 160 MHz | 0.5–2× / 0.2–1× | ROM HLE; no Wi-Fi |
| ESP32 (Xtensa) | 240 MHz × 2 | — | Out of scope (would need QEMU-level work; GPL) |

Design rules:
- Each core is an interpreter with a predecoded instruction cache (decode once per flash address, invalidate on flash write). JIT is out of scope (no runtime codegen in WASM without generating modules; maybe later).
- Batch execution: `run_until(t_limit)` stops at the first MMIO access that has external effects. Pure-CPU stretches run in tight loops.
- Peripherals register-accurate where firmware can observe them (flags, timing), not gate-accurate.
- Input formats: Intel HEX, ELF (preferred: symbols → source-level stepping later), UF2.

### 4.5 Hybrid per-board mode (hypothesis H3)

Sound, with constraints:
- Mode is chosen **per board before run**; switching restarts that board (CPU state can't be mapped between modes). Other boards keep running only if the user picks "hot swap"; default restarts the whole sim for determinism.
- Both modes implement the same `Device` + `PinController` contract and the same board profile (pin electrical data, power model), so circuit checks, devices and multi-board links are identical.
- Expected fidelity differences are surfaced in the UI (badge "fast: timing approximate").

### 4.6 Multi-board synchronization

- All boards live in **one scheduler in one worker/thread** (ADR-010). No distributed simulation, no cross-thread sync → determinism by construction.
- Accurate cores run in **quanta** (default 10 µs virtual, adaptive down to 1 instruction when a cross-board net toggles within the last quantum). Fast boards are event-driven and naturally fine-grained.
- Links:

| Link | Model | Latency |
|---|---|---|
| Direct pin wiring | Shared net in `NetStore` | Bounded by quantum (adaptive) |
| UART | Byte-level transactions timestamped with start/stop bit timing; baud mismatch detected and flagged; bit-level only if a decoder is attached | 10 bit-times per byte |
| ESP-NOW | Radio medium device: frames with airtime from length and PHY rate, optional range/loss model with seeded RNG | Airtime + 50 µs est. |

### 4.7 Determinism, snapshot and replay

- Requirements (enforced by lint/review + tests §10.6): no `HashMap` iteration in sim paths (`BTreeMap`/`IndexMap`), seeded `rand_chacha`, `libm` for transcendental math, canonicalized NaNs at boundaries, no `f32` FMA, no wall-clock, no threads in core.
- **Snapshot**: every `Device` serializes to `postcard`; a snapshot = document hash + all device states + scheduler queue + net state. Target size: < 4 MB for typical projects (fast-mode ESP32 linear memory dominates; snapshots store only touched pages).
- **Input log**: every external stimulus (button press, slider move, serial input, fault injection) is recorded as `(SimTime, StimulusCommand)`.
- **Replay/rewind**: keyframe snapshots every 1 s virtual (ring buffer, memory-capped), seek = restore nearest keyframe + replay log. Replays are bit-identical across native and web (CI-tested).
- **Trace**: per-net value change recording on demand → VCD export (extension point for logic analyzer/scope, §11.5).

---

## 5. Circuit solver and circuit checks

### 5.1 Evaluation of hypothesis H4 (steady-state DC + rules)

Verdict: **correct for 90% of hobby circuits and much cheaper than SPICE, with three known holes**:
1. **PWM into nonlinear loads**: averaging the voltage (`duty × VDD`) is wrong for LEDs and motors. Fix: two-state solve (§5.3).
2. **RC timing** (debounce caps, charge-time ADC reads, 555 timers): needs a transient solver → extension point, not phase 1. Rule check warns "time-dependent behavior not simulated" when a capacitor/inductor sits on a net read by an MCU.
3. **Inductive kickback** (relays/motors without flyback diode): detected by rule, not simulated.

### 5.2 Solver pipeline

```mermaid
flowchart LR
  E["edit or pin change"] --> D["dirty islands"]
  D --> K{"island kind"}
  K -- "digital only: push-pull drivers, CMOS inputs, ideal switches, pulls" --> L["strength resolution (strong > pull > highZ), O(n)"]
  K -- "contains analog element" --> M["MNA assemble → Newton–Raphson (diode/BJT/MOSFET companion models) → sparse LU (faer)"]
  L --> S["PinSense + net voltages"]
  M --> S
  S --> R["rule checks for affected islands"]
  R --> X["DiagnosticDelta → UI"]
```

- MNA with voltage-source extension; Newton with step limiting (`pnjlim`-style voltage limiting on junctions), Gmin stepping then source stepping as convergence fallbacks; result marked `non-converged` (diagnostic, never silent).
- Element models (all parameters in part data): resistor, potentiometer, ideal/real voltage and current sources, battery (OCV(SoC) curve + internal R), diode/LED (Shockley with `Is, n, Rs`; LED adds color/Vf at reference current), Zener, BJT (Ebers–Moll), MOSFET (level-1 square law), linear regulator (behavioral: dropout, quiescent current, Rθ), buck/boost (behavioral efficiency map), DC motor (R + back-EMF from physics speed, quasi-static), switches/relays (R_on/R_off), opamp (ideal with rails, behavioral).
- Island re-solve is coalesced: multiple pin changes at the same `SimTime` cause one solve. Target: < 1 ms for a 200-node island in WASM.
- Extension: `trait TransientSolver { fn step(&mut self, dt) }` reuses the MNA assembly with backward-Euler/trapezoidal companion models. Alternative later: embed ngspice (BSD-3 for most of its code ⚠ verify) compiled to WASM as an optional "SPICE accuracy" backend for analysis panels (Bode, transient plots).

### 5.3 PWM two-state solve

For an island containing a PWM driver with duty `d`: solve at state ON and state OFF, then report time-weighted averages: `P_avg = d·P_on + (1−d)·P_off`, `I_rms = sqrt(d·I_on² + (1−d)·I_off²)`, LED perceived brightness from average current. Multiple PWM drivers in one island: solve the 2^k combinations up to k = 3, else fall back to voltage averaging with a warning.

### 5.4 Circuit checks

Rules are pure functions over `CheckCtx {netlist, solution, part metadata, board profiles, sim stats}` → `Diagnostic {code, severity, entities, measured, limit, message, fix_hint}`. Run per affected island after each solve, plus whole-project checks on edit.

| Rule family | Examples | Data needed (part schema) |
|---|---|---|
| Absolute max | LED/diode current > `I_max`; resistor power > rating; MCU pin current > `I_pin_max`; VCC total > `I_vcc_max` | `ratings.*` |
| Logic level | Driver `VOH` < receiver `VIH`; 5 V into non-5 V-tolerant 3.3 V pin; floating input (no driver, no pull) | `pins[].electrical` |
| Dividers / biasing | Divider output outside ADC range; divider loaded by low-impedance input; transistor not saturated in switch use | solution + topology patterns |
| Shorts | Output-to-output contention, supply-to-ground short, two outputs driving opposite levels | solution |
| Power budget | Per rail: Σ load current vs source capability (USB 500 mA, regulator `I_max`, battery C-rate) | `power.*` |
| Thermal | `T_j = T_a + P·Rθ_ja` for regulators, transistors, resistors; warn at 80% of `T_j,max` | `thermal.*` |
| Missing parts | No flyback diode on inductive load driven by transistor; LED without series resistor; no decoupling cap on MCU VCC (info) | topology patterns |
| Time-dependent | Capacitor on MCU-read net → "transient not simulated" | topology |

### 5.5 Probes, operating point, power and battery life

- Probes are document entities (voltmeter between two nets, ammeter on a pin/branch). Values come from the solution, streamed in `SimFrame` slots.
- Operating point view: table of node voltages, branch currents, per-element power; export CSV.
- **Energy meter**: each supply integrates `∫ V·I dt` over virtual time with piecewise-constant currents between solves (exact for our event model). Battery life = usable capacity (from OCV/SoC curve, cutoff voltage, optional Peukert exponent) ÷ average current over a user-selected window.
- MCU power states: board profile defines `I_active(f, V)`, `I_idle`, `I_sleep[mode]`. Fast mode maps `LowPower.*`, `esp_deep_sleep_start`, `sleep_mode()` HAL calls; accurate mode reads sleep instructions/registers.

---

## 6. 3D, CAD and robotics

### 6.1 Geometry representation

| Layer | Representation | Where |
|---|---|---|
| Authoritative model | Feature timeline + parameters + sketches (pure data in the document) | `app-core` / `cad-kernel` |
| Evaluated solids | OCCT B-rep (`TopoDS_Shape`), held in the executor's shape cache keyed by `(feature_id, input_hash)` | `occt-bridge` (native process or cad worker) |
| Display | Tessellated meshes (positions, normals, indices, face/edge id buffers) + edge polylines, transferred as `ArrayBuffer` | Renderer |
| Physics | Convex hulls / convex decomposition (parry3d VHACD) from tessellation, cached per body | `physics` |
| Parts (electronics) | glTF 2.0 models from part packs | Renderer + physics (hull) |

### 6.2 Timeline and regeneration

```mermaid
sequenceDiagram
  participant UI
  participant Core as app-core (core worker / native)
  participant CK as cad-kernel (Rust)
  participant EX as occt-bridge executor (cad worker / native)
  UI->>Core: execute(EditFeature{id, params})
  Core->>CK: invalidate from feature id, solve dirty sketches
  CK->>Core: OpProgram (ops from first dirty feature to rollback marker)
  Core-->>UI: DocPatch (immediate) + regen job id
  UI->>EX: run(OpProgram) - web: UI relays to cad worker, native: Core calls via cxx
  EX-->>UI: per-feature results: shape ids, meshes, naming map, errors
  UI->>Core: RegenResult (naming map, mass props, hulls)
```

- **Feature types (phase 1)**: sketch, extrude, revolve, fillet, chamfer, linear/circular pattern, mirror, boolean, datum plane/axis, import (STEP body).
- **Deferred to Phase 2**: sweep, loft, shell, IGES import. The `OpProgram` IR reserves their op variants so adding them needs no format migration.
- **Parameters**: global and per-part tables, expressions with units (`mm`, `deg`), evaluated in `cad-kernel` with dependency ordering and cycle detection.
- **Rollback marker** is document state (a command), distinct from undo. Features after the marker are suppressed, not deleted.
- **OpProgram** is a small serializable IR (`postcard` bytes): `Extrude {profile: SketchRef, dir, extent, op: Fuse|Cut|New}`, `Fillet {edges: [TopoRef], r}`… The C++ executor is the **same code** on desktop (linked via `cxx`) and web (Emscripten), so geometry results are identical modulo compiler float differences (tolerance-based tests, §10.5).
- **Topological naming** (risk #2): `TopoRef` = feature id + generator descriptor (which sketch entity/side created the face, using OCCT `BRepBuilderAPI_MakeShape::Generated/Modified` history) + geometric fingerprint fallback (centroid, normal, area) for disambiguation. On ambiguity the feature errors visibly ("reference lost; reselect") instead of guessing.
- Regeneration is cancellable; a newer edit cancels the in-flight program (web: terminate and respawn worker if a single op exceeds 5 s, keeping a warm spare).

### 6.3 Sketch constraint solving

- Entities: point, line, arc, circle, ellipse (later), spline (B-spline control points, later).
- Constraints: coincident, horizontal/vertical, parallel, perpendicular, tangent, equal, distance, angle, radius, symmetric, midpoint, point-on-curve, fix.
- Solver: build constraint graph → decompose into rigid clusters (DR-planning lite: connected components first, then biconnected decomposition) → solve each with Levenberg–Marquardt (`faer` dense, clusters are small) → report DOF per entity (colour-coded under/fully/over-constrained) using Jacobian rank; redundant/conflicting constraints identified via QR column pivoting.
- Drag: solve with the dragged point as a soft high-weight target each pointer move (< 2 ms for 200 entities target).

### 6.4 Assemblies, joints and transmissions

- Assembly = tree of component instances (part + transform) + **joint graph** (edges between bodies): fixed, revolute, prismatic, cylindrical, ball, planar; each with limits, home position, optional actuator binding (servo/motor device id).
- Mates are solved kinematically (assembly constraint solve, same LM machinery in 3D with 6-DOF per body) for positioning; physics uses Rapier joints for dynamics.
- **Gears/transmissions**: coupling edges with ratio (`gear_pair {z1, z2, module}`, `belt {d1, d2}`, `rack_pinion`, `lead_screw {lead}`, `worm`). Speed propagation is a graph traversal; torque = input torque × ratio × efficiency (per stage, from part data); loops/over-constraint detected. Checks: module mismatch, center distance ≠ `m(z1+z2)/2`, motor stall torque vs required torque, output speed vs requirement.
- Gear geometry generator (involute profile) is a parametric feature producing a sketch → extrude, so it stays editable.

### 6.5 Robots, collisions, drones (hexapods in Phase 2)

- **URDF import**: `urdf-rs` → links (visual/collision meshes: STL/OBJ/glTF in phase 1; COLLADA ⚠ later), joints with limits/effort/velocity. `package://` resolved against the imported folder/zip.
- **CAD assembly → robot**: assembly joint graph exported as an internal robot model (and URDF export as a bonus).
- **Collision checks**: parry3d broad/narrow phase on convex decompositions; modes: static interference (assembly), swept check along a joint trajectory, self-collision with adjacency filtering.
- **Co-simulation**: servo device receives pulse width (fast or accurate) → target angle → Rapier joint motor (PD with torque limit from servo stall torque, speed limit from datasheet, supply-voltage scaled). Current draw goes back to the circuit as a load (`I = I_idle + k·|τ|`).
- **Drone mode**: rigid body + per-motor thrust `T = k_T ω²`, torque `Q = k_Q ω²`, motor model from KV and battery voltage sag (battery model shared with §5.5). Checks: thrust-to-weight (warn < 2:1), hover throttle, hover current and flight time, CG offset vs motor geometry, arm/prop clearance (collision). Test mode: hover/step response using either user firmware or a built-in reference PID controller.
- **Hexapod mode (Phase 2)**: leg IK (analytic 3-DOF), gait generator (tripod/wave/ripple) as built-in or user firmware; checks: static stability margin (CoM projection inside support polygon), joint limit violations along gait, servo torque margin per phase, foot slip (friction cone).

### 6.6 Views

| View | Purpose | Projection |
|---|---|---|
| Circuit canvas | Breadboard-style wiring of parts | 2D orthographic, GPU |
| 3D bench | Mechanical parts, robots, mounted boards | 3D perspective/ortho |
| Flat layout | Top-down arrangement of the 3D bench (placing parts, measuring) | Orthographic projection of the same scene; edits write the same transforms |
| Sketch editor | 2D sketch on a plane | Orthographic, inside 3D bench |

Electronic parts with a 3D model can appear in both circuit canvas and 3D bench: one entity, two placements.

### 6.7 Import/export pipelines

| Format | Import | Export | Implementation |
|---|---|---|---|
| STEP (AP203/214/242) | ✓ | ✓ | OCCT `STEPControl` / `STEPCAFControl` (colors, names) |
| IGES | Phase 2 | — | OCCT `IGESControl` |
| STL | ✓ (as mesh body, non-parametric) | ✓ (binary, per body or merged, user tolerance) | OCCT tessellation → own writer |
| DXF | — (phase 1; later for sketch import) | ✓ (sketches, planar faces, projected views) | `dxf` crate (Rust) from sketch geometry or OCCT HLR output |
| URDF | ✓ | ✓ | `urdf-rs` |
| glTF | ✓ (parts) | ✓ (scene) | three.js loaders/exporters (UI side) |

---

## 7. Frontend architecture

### 7.1 State

| Store | Contents | Update source | Frequency |
|---|---|---|---|
| `docStore` (Zustand) | Read replica of the document, normalized by entity id | `DocPatch` from core | per command |
| `uiStore` | Selection, active tool, view/camera, panel layout, transient drag previews | UI | per interaction |
| `simStore` | Run state, RTF, virtual time (coarse), diagnostics list | core messages | ≤ 10 Hz |
| `FrameBus` (not React) | Latest `SimFrame` typed arrays | core frames | ≤ 60 Hz |

- React components subscribe with selectors; viewports never re-render through React on frames.
- Panels that show live values (probe readout, serial plotter) use `useFrameSlot(slot, hz = 10)`.
- Drag/move: UI shows a local preview (transform in `uiStore`) and sends **one** command on drop (`MoveParts {ids, delta}`), so IPC latency never affects pointer feel.

### 7.2 Commands, undo/redo, automation

- `Command` is a Rust enum (generated TS type) — the **only** way to mutate the document. Examples: `AddPart`, `ConnectWire`, `SetParam`, `MoveParts`, `AddFeature`, `EditFeature`, `SetRollback`, `SetBoardMode`, `LoadFirmware`, `Stimulus{…}`.
- `app-core` applies a command, computes an inverse command, appends to the undo log, emits `DocPatch`. Transactions group commands (`BeginTx/EndTx`, auto-grouped by gesture id).
- Queries are a separate enum (`GetNetVoltage`, `ListDiagnostics`, `GetOperatingPoint`…), side-effect free.
- A future local MCP server in `src-tauri` maps tools 1:1 to `Command`/`Query` variants and subscribes to the same patch stream; `lt-cli` already exercises this headless path. No UI-only mutations exist, so automation never needs DOM access.

### 7.3 Worker topology (web)

```mermaid
flowchart LR
  Main["Main thread: React, three.js render, input"] <-->|"commands/patches (structured clone), frames (transfer)"| Core["core worker: sim-wasm (app-core, sim, solver, physics, mcu, scripts)"]
  Main <-->|"OpProgram / meshes (transfer)"| Cad["cad worker: OCCT + executor (lazy)"]
  Main <-->|"sources / wasm or hex (transfer)"| Tool["toolchain worker: clang-wasm or MicroPython build (lazy)"]
  Main <-->|"bytes"| Ser["WebSerial / WebUSB (main thread APIs)"]
```

- Main thread relays between workers (no `MessageChannel` mesh) to keep one ordering point; meshes are transferred, not copied. ⚠ If relay cost shows up in profiles, pass a `MessagePort` from cad worker to core worker for hulls.
- Desktop mirrors this with Rust threads: `core` thread, `cad` thread (OCCT), toolchain sidecar processes.

### 7.4 Render loop and GPU strategy (hypothesis H5)

Verdict: **correct for viewports**; DOM/SVG remains right for panels, inspectors and text-heavy UI.

- One `RenderScheduler` with `requestAnimationFrame`; each visible viewport has its own WebGL2 context (max 4 visible); renders on demand when paused, continuously when running.
- Per frame: take latest `SimFrame` from `FrameBus` → write into GPU-side `DataTexture`s / instance attribute buffers (LED intensity, wire current, pin level, joint transforms) → draw. No per-part JS objects updated per frame.
- Circuit canvas: parts as instanced textured quads from an atlas (part SVGs rasterized at load into 2–3 mip levels; re-rasterize on deep zoom), wires as instanced line segments with SDF caps, current flow animated in shader from per-wire current, text via troika SDF. Picking: CPU R-tree (`rbush`) for 2D.
- 3D bench: three.js `MeshStandardMaterial`, instanced meshes for repeated parts, GPU id-buffer picking for faces/edges (face/edge ids from tessellation buffers). Shadows optional.
- WebGPU: opt-in via three.js `WebGPURenderer` where `navigator.gpu` exists; WebGL2 is the baseline (WKWebView/WebKitGTK WebGPU availability ⚠ varies by OS version).
- No react-three-fiber in the hot path: imperative scene controllers owned by `packages/renderer`; React mounts the canvas and overlays only.

### 7.5 Panels and docking

dockview layout serialized into the project (optional) and user prefs. Panels: Parts browser, Inspector, Diagnostics, Operating point, Power/Battery, Serial monitor + plotter (per board UART), Code editor (CodeMirror 6, tabs per board), Timeline (CAD features), Parameters, Joint/Robot panel, Sim controls/timebar (rewind scrubber), Probes.

### 7.6 Code editor and toolchains (UI side)

- CodeMirror 6 with C++/Python modes; desktop: clangd sidecar via LSP over Tauri channel; web: no LSP in phase 1 (optional clangd-wasm later ⚠).
- Build button → `ToolchainBackend.build(board, mode, sources)` → artifact (`sketch.wasm` for fast mode, `.hex/.elf/.uf2` for accurate) → `LoadFirmware` command. Build errors map to editor diagnostics.

### 7.7 Performance budgets (gated in CI, §10.7)

| Metric | Budget |
|---|---|
| Main thread per frame while running | ≤ 8 ms p95 (60 fps), 500 parts on circuit canvas |
| Edit → diagnostics visible | ≤ 50 ms p95 (200-part circuit), ≤ 150 ms (2 000 parts) |
| Uno fast-mode RTF | ≥ 10× desktop, ≥ 3× web |
| Uno accurate-mode RTF | ≥ 5× desktop, ≥ 2× web |
| Web cold start to interactive (no CAD, no toolchain) | ≤ 3 s on mid laptop, cache empty, ≤ 1 s warm |
| Core WASM size | ≤ 4 MB brotli |
| CAD worker (OCCT) | lazy; ≤ 20 MB brotli (3.45 MB measured in M1b) |
| Toolchain bundle (clang + sysroot + HAL + curated libs) | lazy; ≤ 60 MB brotli, cached in Cache Storage |
| Sketch regen | ≤ 2 ms per drag event (200 entities) |
| Feature regen | ≤ 500 ms for a 50-feature part (desktop), ≤ 1.5 s web |
| Memory | ≤ 800 MB typical project incl. OCCT |

---

## 8. Data formats

### 8.1 Project format (versioned, diffable)

A project is a **folder** (desktop) or the same tree in OPFS (web) or a `.ltp` zip (export/share):

```
my-project/
├─ project.json          # { "format": 3, "app": "0.4.0", "id", "name", "units", "boards": [...] }
├─ circuit.json          # parts (id, partRef@version, placement, params), wires, probes
├─ bench.json            # 3D instances, assemblies, joint graph, robot/drone configs
├─ cad/<part-id>.json    # parameters, sketches, feature timeline, rollback marker
├─ firmware/<board-id>/  # sketch.ino / *.cpp / *.h / main.py ; build.json (mode, board, libs)
├─ parts/                # project-local user parts (same schema as packs)
├─ stimuli/*.json        # recorded input logs (optional)
└─ assets/               # imported STEP/STL/URDF originals (kept for re-import)
```

- **Canonical JSON**: sorted keys, 2-space indent, one array element per line, numbers in shortest round-trip form, stable ULID ids, no derived data (no meshes, no solutions, no netlists). Line-based diffs are meaningful in git.
- **Versioning**: integer `format`; `project-format` holds a migration chain `vN → vN+1` (pure JSON → JSON, golden-tested). Unknown fields are preserved (`#[serde(flatten)] extra`) so older apps don't destroy newer data; opening a newer major format is read-only with a warning.
- Part references are `packId/partId@semver`; the project embeds a lock (`parts.lock.json`) with content hashes so projects keep working when packs update.

### 8.2 Part definition schema (abridged)

```json
{
  "schema": 1,
  "id": "core/led-5mm-red",
  "version": "1.0.0",
  "license": "CC-BY-4.0",
  "authors": ["in-house"],
  "category": ["output", "led"],
  "pins": [
    { "id": "A", "name": "anode", "electrical": { "kind": "passive" } },
    { "id": "K", "name": "cathode", "electrical": { "kind": "passive" } }
  ],
  "model": { "kind": "builtin", "id": "led",
             "params": { "Is": 1e-18, "n": 2.0, "Rs": 10, "color_nm": 625, "Vf_ref": 2.0, "If_ref": 0.02 } },
  "ratings": { "If_max": 0.03, "Vr_max": 5 },
  "thermal": null,
  "visual": { "breadboard": "led-5mm-red.svg", "pinAnchors": { "A": [2.54, 0], "K": [0, 0] },
              "glb": "led-5mm.glb", "states": { "brightness": { "from": "led.intensity" } } },
  "footprint": null,
  "mpn": []
}
```

- `model.kind`: `builtin` (Rust device in `devices`), `subcircuit` (composition of primitives), `script` (Rhai source + declared pins/params/state).
- Boards are parts with `board` section: MCU family, pin map (pin → MCU port/bit, ADC channel, PWM capability, 5 V tolerance, `VIH/VIL/VOH/VOL`, `R_out`, pull range), power model, supported modes.
- `footprint`, `mpn` reserved now for PCB/BOM roadmap (§11.5).
- JSON Schema generated from Rust types (`schemars`) and published for part authors; packs validated in CI.

### 8.3 User-defined components (sandboxed)

- Authored in the UI: pins, params, SVG/glTF visual, Rhai behavior with hooks `on_pin_change`, `on_timer`, `on_i2c`, `on_spi`, `on_uart`, `solve_stamp` (optional: contribute linear elements — conductance/current source — to MNA).
- Sandbox: Rhai engine with no I/O modules, `max_operations` per hook call (default 100 k), max call depth, max string/array size; exceeding budget → component faulted + diagnostic, simulation continues. Deterministic by construction.

### 8.4 Persistence

| | Desktop | Web |
|---|---|---|
| Projects | Real folders (user-chosen), autosave to `.autosave/` inside project | OPFS directory per project (same tree); `navigator.storage.persist()` requested; warn that browser storage can be cleared → nudge to export |
| App settings, recents | Tauri app config dir | IndexedDB (small KV) |
| Caches (toolchains, OCCT, compiled sketches by hash) | App cache dir | Cache Storage / OPFS |
| Open external folder | ✓ | File System Access API (Chromium only) |

Rationale for OPFS over IndexedDB for projects: same folder semantics as desktop → one `Vfs` trait, one code path; IndexedDB kept for small KV only.

### 8.5 Licensing implications

| Component | License | Implication |
|---|---|---|
| OCCT | LGPL-2.1 + OCCT exception | Desktop: dynamic linking keeps app license free; ship OCCT source offer. Web: WASM is effectively static linking → we must allow relinking: publish the executor/glue sources and build scripts (satisfied if the app is open source, A1). ⚠ Not legal advice; confirm with counsel before closed-source distribution. |
| LLVM/clang (toolchain) | Apache-2.0 w/ LLVM exception | Redistributable, including WASM build. |
| picolibc | BSD-family | OK |
| arduino-cli | GPL-3.0 | Desktop sidecar only, separate process, **downloaded on demand** (not bundled) from official releases with checksum. |
| Arduino cores (avr, rp2040, esp32) used by arduino-cli | LGPL/GPL/Apache mix | Users' builds; we don't redistribute. |
| Fast-mode HAL (`toolchain/`) | Ours, MIT, clean-room from public API docs | Must not copy ArduinoCore-API (LGPL) source; API names/signatures are interoperable interface. |
| MicroPython | MIT | Bundle the WASM port. |
| RP2040 bootrom (Phase 2) | BSD-3 | Bundle. |
| ESP32-C3 ROM (Phase 2) | ⚠ Unverified redistribution terms | HLE by default. |
| Part packs | In-house: **CC-BY-4.0** (art) / CC0 (electrical data, facts) | Datasheet values are facts; artwork drawn in-house. |
| KiCad libraries | CC-BY-SA-4.0 with design exception | Optional separate import pack; share-alike applies to the pack, not projects. Kept out of the core pack. |
| Fritzing parts | CC-BY-SA-3.0 | Not bundled (share-alike on art, and "other products" clean-room rule). |
| Vendor SPICE models | Often restrictive | Never bundled; user-import only. |
| Other products (BenchTwin, Wokwi, Tinkercad, Fritzing) | — | Clean-room policy: no code/asset/part copying; emulator authors work from vendor datasheets/ISA manuals; open-source emulators used only as black-box test oracles in CI, not as implementation references. |

### 8.6 Import/export and sharing

- Import: `.ltp`, folder, Arduino `.ino` (+ folder), `.hex/.elf/.uf2`, STEP/STL/URDF(zip) (IGES in Phase 2), part packs (`.ltpack` = zip of parts).
- Export: `.ltp`, STEP/STL/DXF/URDF/glTF, VCD traces, CSV operating point, firmware binaries.
- **Shareable links without a server**: `https://<user>.github.io/<repo>/#p=<base64url(deflate(canonical project))>` using `CompressionStream`. Fragments never reach the server. Practical limit ~ 32 KB fragment ⚠ (browser-dependent); larger projects: `#url=<https URL>` loads any CORS-enabled file (e.g. a GitHub raw/Gist URL the user hosts). Links open read-only with "Save copy".
- Library/board index on web: curated library bundle hosted with the Pages site (no runtime fetch from third-party hosts whose CORS headers we can't rely on ⚠).

---

## 9. Build and delivery

### 9.1 Pipelines

```mermaid
flowchart LR
  PR["pull_request"] --> CI["ci.yml"]
  CI --> R1["cargo fmt/clippy/test (native, linux)"]
  CI --> R2["wasm32 build check for all pure crates + wasm-bindgen-test (headless Chrome, Firefox)"]
  CI --> R3["pnpm typecheck/lint/vitest + ts-rs drift check"]
  CI --> R4["web build → Playwright e2e + perf budgets + size budgets"]
  CI --> R5["golden traces + cross-target determinism hash"]
  Main["push to main"] --> Pages["pages.yml: build wasm + web (base=/repo/) → upload-pages-artifact → deploy-pages"]
  Tag["tag v*"] --> Rel["release.yml: tauri-action matrix (win, macOS arm64+x64, linux) → draft GitHub Release + updater latest.json"]
  Manual["workflow_dispatch / LLVM version bump"] --> Deps["deps-wasm.yml: build clang-wasm bundle → versioned release assets with checksums"]
```

### 9.2 Details

- **Heavy third-party WASM artifacts** (clang-wasm bundle) are built by `deps-wasm.yml` only when their pinned version changes and published as release assets; `pages.yml` downloads them by pinned version + SHA-256. This keeps normal CI under ~15 min.
- **OCCT for the web** (M1b deviation from the release-asset plan): the composite action `.github/actions/cad-wasm` builds OCCT with Emscripten into an `actions/cache` keyed by emsdk version and `scripts/build-occt-wasm.sh`, then builds the CAD module from the commit's own executor. `ci.yml` (`core` and `web`), `pages.yml` and `release.yml` use it.
  - The module has to follow `cad-kernel` and `occt-bridge` on every commit, so only OCCT can be prebuilt.
  - A cache needs no token, no release and no extra workflow, and a pull request that changes the OCCT build tests its own.
  - Cost: about 25 minutes when the key is new or the cache was evicted (7 days unused), paid by each job that misses at the same time. On a hit, emsdk and the module add about 3 minutes per job.
  - Upgrade to a release asset if the evictions start to hurt.
- **Native OCCT**: built from source by `occt-bridge`'s build script (CMake), cached with `actions/cache` keyed on `(OCCT version, target triple, compiler)` + `sccache`. First build ~30–45 min per platform ⚠. Not done: the installers (`release.yml`) build without a native OCCT and package the Emscripten module, which `web-assets` builds once for the three systems.
  - `cad_regen` answers nothing in such a build, and `TauriBackend.cad` then runs the module (`cad.ts`) in the webview, as the web build does. CI already checks that module against the native executor on the whole corpus.
  - Cost: no STEP import in an installed app, as on the web. A build from source on a system with OCCT stays native.
- **Rust caching**: `Swatinem/rust-cache`; **pnpm**: `actions/setup-node` with `cache: pnpm`; Playwright browsers cached by version.
- **WASM build**: `cargo build -p sim-wasm --target wasm32-unknown-unknown --release` → `wasm-bindgen --target web` (CLI version pinned to the crate version, checked in CI) → `wasm-opt -O3` → brotli size check.
- **GitHub Pages base path**: Vite `base` = `process.env.BASE_PATH ?? '/'`, set to `/${{ github.event.repository.name }}/` in `pages.yml` (or `/` for a custom domain/user site). All runtime asset URLs (parts, WASM, workers) built with `import.meta.env.BASE_URL` or `new URL('./x', import.meta.url)`. Hash routing only (no 404 rewrites needed). Service worker (offline cache via `vite-plugin-pwa`) scoped to the base path.
- **COOP/COEP**: not used. Optional `coi-serviceworker` mode is **off by default** because it breaks cross-origin loads (`#url=` shares) and is not needed by the single-threaded design (ADR-015).
- **Desktop**: `tauri-apps/tauri-action` matrix; Tauri updater with our own signing keypair (free), `latest.json` attached to GitHub Releases. OS code signing optional (A5): unsigned builds documented.
- **Sidecars on desktop**: downloaded on first use into the app data dir (not `externalBin`), checksum-verified; macOS quarantine attribute handling ⚠ to verify with downloaded unsigned binaries.
- **Versioning**: one SemVer for app (Cargo `workspace.package.version` = `package.json` version, enforced in CI), managed by release-please (changelog + tag). Project `format` integer and part `schema` integer versioned independently.

---

## 10. Testing strategy

| Layer | What | Tooling |
|---|---|---|
| 10.1 Unit | Every crate; device models; HAL imports | `cargo test`, `vitest` |
| 10.2 Property-based | Solver: KCL residual < 1e-9 on random resistor/source networks; superposition on linear circuits; Newton converges for random diode/LED/resistor graphs; union-find netlist equals brute-force; sketch solver satisfies constraints after solve; project round-trip `read(write(p)) == p`; migrations idempotent | `proptest` |
| 10.3 Golden | Operating points for a circuit corpus (closed-form + cross-checked once against ngspice offline, values committed); diagnostics snapshots; canonical JSON output; CAD mass properties/volumes of a feature corpus (tolerance) | `insta` snapshots |
| 10.4 Emulator conformance | AVR: per-instruction tests (flags, cycles) from the ISA manual; differential traces vs simavr/avr8js (black-box, CI-only). ESP32 fast mode: FreeRTOS corpus (task priorities, queues, two-core pinning) with expected scheduling traces, ESP-NOW/UDP multi-board examples, timing vs real-hardware calibration data. Phase 2: ARMv6-M/pico-sdk examples and `riscv-arch-test`. Firmware corpus: Arduino examples (Blink, Fade, Button, AnalogReadSerial, Servo Sweep, Wire scanner) in **both modes** with expected pin/serial traces within tolerance (fast-mode timing ±5%) | `lt-cli test`, VCD diff |
| 10.5 CAD | Native vs web executor: same OpProgram → volumes/areas equal within 1e-6 relative; STEP round-trip | `lt-cli`, Playwright |
| 10.6 Determinism | Same project + stimuli → identical trace hash native vs `wasm32` (Node/wasm-bindgen-test) vs desktop-forced-WASM-backend; snapshot → restore → continue equals uninterrupted run | CI job "determinism" |
| 10.7 WASM | Core crates under `wasm-bindgen-test` in headless Chrome + Firefox | `wasm-bindgen-test-runner` |
| 10.8 E2E | Web: Playwright flows (place parts, wire, run Blink, see LED, diagnostics, save/reload OPFS, share link, STEP import). Desktop: `tauri-driver` WebDriver on Linux + Windows (macOS lacks a WKWebView driver ⚠ → manual smoke checklist) | Playwright, WebdriverIO |
| 10.9 Performance | `criterion` microbenchmarks (solver, cores, sketch solve); browser RTF/frame-time benchmarks via Playwright traces; trend tracked with `github-action-benchmark`, fail PR on > 10% regression of tracked metrics; bundle size budgets | criterion, Playwright |
| 10.10 Fuzz | Project/part JSON parsers, HEX/ELF/UF2 loaders, STEP import path (crash-only), Rhai sandbox limits | `cargo-fuzz` (nightly job) |

---

## 11. Roadmap

### 11.1 Milestones

| Milestone | Content | Acceptance criteria | Effort (ew) ⚠ ±40% |
|---|---|---|---|
| **M0 Vertical slice** | Uno + breadboard + LED + resistor + button + potentiometer; fast mode via clang (desktop sidecar, web clang-wasm) **and** MicroPython on ESP32 fast mode; DC solver (digital + MNA); 4 rules (LED overcurrent, pin overcurrent, floating input, short); serial monitor; circuit canvas (WebGL2); project save/load (folder + OPFS); undo/redo; both backends; CI to Pages + desktop artifacts | Blink/Button/AnalogReadSerial run on web and desktop with **identical trace hash**; LED without resistor → error within 100 ms of wiring; RTF budgets of §7.7 met for Uno fast mode; Pages deploy at `/<repo>/` works from a clean browser; installers build on 3 OSes | 30–40 |
| **M1a Electronics** | Part library v1 (≥ 150 in-house parts, schema v1, pack tooling); accurate AVR; ESP32 classic fast mode with FreeRTOS subset, Wi-Fi model and ESP-NOW; multi-board (pins, UART, ESP-NOW); all §5.4 rules; probes, OP view, power budget, battery life, thermal; snapshot/rewind; arduino-cli sidecar; flashing (STK500 serial, ESP via espflash/esptool-js); user components (Rhai) | Firmware corpus passes in both modes; two ESP32 exchange ESP-NOW packets deterministically; Uno + ESP32 over UART; FreeRTOS corpus matches expected scheduling traces; flash a real ESP32 from desktop and Chromium; battery-life estimate within 10% of hand calculation for corpus cases; flash a real Uno from desktop and Chromium; user component with script budget overrun faults gracefully | 65–80 |
| **M1b 3D / CAD / mechanics** | OCCT executor (native + web); sketch solver; all phase-1 features; parameters; timeline + rollback; assemblies + joints; gears/transmissions with speed/torque; 3D bench + flat layout; STEP import; STEP/STL/DXF export | Corpus of 30 reference parts regenerates identically native vs web; edit early feature → downstream regen without lost references on corpus; gearbox example reports correct output speed/torque; STEP round-trip volume error < 1e-6 | 80–98 |
| **M1c Robots / drones** | URDF import/export; Rapier co-sim with servos/motors; collision checks (static, swept, self); drone check/test modes | Imported reference URDF arm moves within limits under sketch control; collision detected in seeded interference cases; quad example: T/W, hover current, flight time within 10% of reference calc | 28–45 |

Total Phase 1 ≈ **203–263 ew** → **≈ 1.8–2.3 years** for 2–3 engineers (≈ 115 ew/year). Order: M0 → M1a → M1b → M1c; with a third engineer, CAD spikes (OCCT build, sketch solver) start during M1a.

**Deferred to Phase 2** (descoping applied in v0.3, ≈ −33 ew): sweep, loft and shell features; IGES import; hexapod mode (leg IK, gait generator, stability checks). RP2040 and ESP32-C3 accurate emulation and PICOBOOT flashing were already deferred in v0.2. M1c ships drones + URDF/CAD-assembly arms. Design sections for deferred items stay in this document so extension points remain valid.

### 11.1.1 Implementation status (2026-12-16)

M0 complete: CI and Pages deploy run green on `main`; `release.yml` builds the installers on the three systems (.deb, .rpm, .AppImage, .msi, .exe, universal .dmg; only the .deb was also run). Done and tested:
- `sim-core` (virtual time, trace hash), `circuit-solver` (Newton nodal DC solver), `mcu-fast` (sketch.wasm in wasmi with resumable I/O traps and fuel-based time and preemption: **spike 1 validated** with wasmi 2.0.6; needs the `auto-dispatch` feature or debug builds overflow the stack), `app-core` (project, commands, undo/redo, netlist, simulator, checks), `sim-wasm`, `lt` CLI.
- Clean-room fast-mode HAL (`toolchain/`), 4 example projects, acceptance tests, native-vs-wasm32 determinism check (identical reports on every example).
- Desktop app (`src-tauri`, Tauri 2): same core linked natively, commands over `invoke`, frames over a `Channel` from a pacing thread; "Build & run" compiles the sketch with the system clang (sidecar path). Verified running under Xvfb on Linux; release workflow (tauri-action, unsigned) not yet exercised.
- Web app (Vite + React + three.js, core in a Web Worker): run/pause/speed, serial monitor, live diagnostics, button press on canvas, drag/wire/add/delete parts, inspector, undo/redo; Playwright e2e; CI and GitHub Pages workflows.
- In-browser compiler: clang/lld compiled to WebAssembly (`@yowasp/clang`, ISC + Apache-2.0-with-LLVM-exception), loaded lazily in its own worker on the first "Build & run" (~27 MB gzip, cached by the browser). Same flags as desktop (`toolchain/flags.json`). Web (clang 22) and desktop (system clang) can emit different wasm for the same sketch, so trace hashes are identical only for identical firmware.
- Save/load: the §8.1 tree reduced to `project.json`, `firmware/<board>/sketch.ino` and `.build/<board>.wasm` (compiled firmware as cache, so reopening runs without recompiling). Desktop: a folder chosen with the native dialog, written by Rust commands that refuse paths outside that tree. Web: one OPFS directory per project (`navigator.storage.persist()` requested). Both: `.ltp` import; web: `.ltp` export (plain zip, stored entries; deflated entries accepted on import).

Deviations from the design, on purpose for M0: no separate `project-format` crate yet (format in `app-core`); checks live in `app-core`; dense solver without island partitioning; one PWM pin per circuit in the two-state solve; no interrupts in fast mode; no serial input; project JSON is pretty-printed, not yet the canonical sorted writer; no `.autosave/`, no share links, no `.ltp` export on desktop (Save writes the folder).

M1a in progress. **Part library v1** done: crate `part-library` (schema v1 types per §8.2, `Pack::from_sources`/`load_dir`, validation that collects every problem, builtin-model contract `BUILTINS`), core pack in `packs/core/` (CC-BY-4.0, 13 parts: UNO-compatible and ESP32 DevKit boards with their electrical model in a `board` section, 3 resistor ratings, 6 LED colors, button, potentiometer), embedded in the core at build time and bundled by the web app from the same files; `lt pack validate <dir>` and `lt pack schema` (JSON Schema → `packs/part.schema.json`), both checked in CI. Old projects keep working: legacy kinds (`uno`, `led`, …) are part aliases. Deviations: part refs are unversioned (no `@semver`, no `parts.lock.json`); `model.kind` is `builtin` only; `visual` names a Canvas2D layout (no SVG/glTF yet); ratings stay in `model.params`; no `.ltpack` build/import and no user packs in the app yet; the part count grows with new device models (diodes, switches, sensors, displays…), not with value variants.

**Part library ≥ 150** done (pack `core` 1.21.0, 151 parts): power BJTs (TIP120 Darlington, TIP31C/TIP32C, BD140, 2N5551) with a `to220-bce` layout, logic-level and P-channel TO-220 MOSFETs (IRLB8721, FQP30N06L, IRF4905), 1N4004/1N914/1N5817/BAT85, 4.7/5.6/6.2 V zeners, 10 mm and green 7-segment LEDs, 20 k/500 k pots, AAA/CR123A/LiPo 3S cells and a 47 k NTC; parameters from the manufacturers' datasheets (typical values). The core-pack test checks the count.

**Analog DC device models** done: solver elements `Bjt` (Ebers–Moll transport, `pnjlim` on both junctions) and `Mosfet` (level-1 square law, symmetric D/S, gate steps limited to 1 V per Newton iteration), plus `Solution::power`; builtins `diode`, `zener` (forward junction + breakdown branch sized to `vz` at `iz_ref`), `switch`/`spdt` (live `on`), `battery` (works without a board: GMIN references floating circuits), `ldr` (power law in lux), `ntc` (beta equation), `npn`/`pnp`, `nmos`/`pmos`. New checks: `DIODE_OVERCURRENT`, `DIODE_REVERSE_VOLTAGE`, `TRANSISTOR_OVERCURRENT`, `MOSFET_VGS_EXCEEDED`, `BATTERY_OVERCURRENT`, `PART_OVERPOWER` (power summed per part vs `p_max`). Core pack 1.1.0: 37 parts; parameters come from datasheet headline values (Vf at a test current, hFE, Rds(on) → k), no vendor SPICE models. Example `night-light` (LDR on A0, BC547 switching a white LED) is in the example and determinism suites. Deviations: no BJT high-injection/Early effect, no MOSFET body diode or capacitances, no Zener temperature coefficient, no battery discharge (constant OCV); thermal (`T_j`) and power-budget rules still to come; live values (`on`, `lux`, `temp_c`) are injected, not saved.

**Electrical analysis (§5.5)** done:
- `RunReport` carries the operating point (connected nets with voltage, per-part current/power/`T_j`), supplies (board rails with rating; batteries with average current, charge, energy and life) and probe readings.
- Probes are document entities (`project.probes`, voltmeter `a` relative to `b` or ground) with undoable `addProbe`/`removeProbe`; removing a part removes its probes.
- Battery charge and energy are integrated over virtual time at every time advance (exact: currents are constant between solves); life = rated `capacity_mah` ÷ average current, checked within 10% of hand calculations (constant, switched and LED loads).
- New rules: `RAIL_OVERLOAD` (rail current above its `i_max`: USB fuse, regulator), `TEMPERATURE_HIGH` (`T_j = T_a + P·rth_ja` above 80% of `tj_max`, from the part's new `thermal` section; `T_a` is the project ambient, 25 °C by default).
- Without a board, the first battery's `-` is the ground reference.
- Web: Analysis tab (probes, supplies, OP table, CSV export); `lt run` prints probes and supplies.

Deviations: constant battery OCV, no cutoff voltage or Peukert, no user-selected averaging window; boards are ideal sources, so an MCU's own supply current is not drawn from a battery that powers it; probes are voltage-only (currents are in the OP table); example stimuli run in the CLI only.

**Multi-board UART + serial input** done:
- Board data declares its UARTs (`board.uarts`: port, TX/RX firmware pins; Uno: 0 on D1/D0; ESP32: 0 on TX0/RX0, 2 on TX2/RX2). HAL imports `uart_begin/write/available/read(port, …)`; the old `serial_*` imports stay as port 0 for firmware built earlier. `Serial.begin` now starts UART 0 (TX idles high on its pin); MicroPython gets `machine.UART(id, baudrate=…)` with `write`, `any`, `read([n])`, `readline` (non-blocking, as with `timeout=0`).
- Byte-level link (§4.6): a byte ends 10 bit-times after the transmitter is free; it reaches every RX that *follows* the TX electrically, found by solving the circuit with TX high and low (so dividers, series resistors and transistor level shifters work, and a line that does not reach VIL/VIH is caught). Conservative scheduling keeps it exact: a read at `t` sees exactly the bytes whose stop bit ended by `t`.
- Checks: `UART_BAUD_MISMATCH` (> 3% apart), `UART_LEVEL`, `UART_RX_NOT_STARTED`, `UART_TX_TO_TX`, `UART_RX_OVERFLOW` (64-byte buffer, bytes arriving while full are lost), and `PIN_OVERVOLTAGE` (input above Vcc + 0.3 V, e.g. 5 V TX into a 3.3 V RX; inputs have no clamp diodes in the model).
- Serial monitor input is a stimulus (`{"action": "serial", "text": …}`) received on the board's UART 0, so it is replayable and in the trace; web: per-board monitor with an input line.
- Example `uno-esp32-uart` (pot readings from an Uno through a 1k/2k divider to an ESP32 running MicroPython, LED replies back, threshold typed into the ESP32 monitor) is in the acceptance, determinism and e2e suites.

Deviations: dropped instead of garbled bytes on errors; writes never block (no TX buffer limit or `flush` timing); one RX buffer size for all boards; MicroPython `tx=`/`rx=` pin remapping ignored; port 0 output reaches the monitor even before `begin`, but the pins only after it; `print()` on the ESP32 does not start UART 0, so it reaches the monitor only.

**ESP-NOW** done:
- Boards with `board.radio` (ESP32) get a stable MAC (Espressif OUI + FNV-1a of the part id, reported in `RunReport.radios` and the inspector). HAL imports `radio_mac/active/send/available/recv`; the host writes MAC and frames into firmware memory (`FastBoard::write_memory`).
- Radio medium (§4.6): one shared channel at 802.11b 1 Mbps; a frame takes 192 µs + 8 µs per byte (payload + 43 bytes of headers), unicast also holds the channel for SIFS + ACK; frames reach the receive queue 50 µs after their end. The medium is serialised (perfect CSMA), so runs stay deterministic.
- MicroPython: `network.WLAN` (`active`, `config('mac')`, keyword settings ignored) and `espnow.ESPNow` (`active`, `add_peer`/`del_peer`, `send(mac, msg)`/`send(msg)`, `recv([timeout_ms])`, `irecv`, `any`) with the ESP-IDF error names (`ESP_ERR_ESPNOW_NOT_FOUND`, `_EXIST`, `_FULL`, `_NOT_INIT`); 250-byte payloads, 20 peers.
- Checks: `ESPNOW_NOT_DELIVERED` (unicast to a MAC no board has, or to a board with ESP-NOW off), `ESPNOW_RX_OVERFLOW` (526-byte receive buffer), `NO_RADIO`.
- Example `espnow-remote` (a button on one ESP32 broadcasts, the other lights an LED and acknowledges by unicast) is in the acceptance, determinism and e2e suites.

Deviations: no range, interference or channel model; `send` returns at once instead of waiting for the ACK; `recv` polls every 250 µs; no encryption (LMK/PMK), RSSI or `irecv` buffer reuse.

**Radio loss** done: the project's `radio_loss` (0–1, default 0) drops each frame copy independently per receiver, drawn from a splitmix64 stream seeded by the project's `seed` (default 1) in event order, so a run repeats exactly; a lost unicast copy is not acknowledged (ESP-NOW `send` returns False). ESP-NOW and Wi-Fi share the draws and the airtime.

**Wi-Fi UDP** done: one simulated access point. `WiFi.begin` (any SSID/key) joins 500 ms later as 192.168.4.(2 + board index), mask /24, gateway 192.168.4.1.
- A datagram costs 20 µs preamble + (payload + 64 header bytes) at 24 Mbps, twice (station → AP → station), on the same air as ESP-NOW; it is readable 100 µs after the air frees. Broadcast is 192.168.4.255 or 255.255.255.255.
- C++: `WiFi.h` (`begin`, `disconnect`, `status`, `isConnected`, `localIP`, `broadcastIP`, `IPAddress` printable) and `WiFiUdp.h` (`begin`/`stop`, `beginPacket`/`write`/`print`/`endPacket`, `parsePacket`, `available`/`read`/`peek`, `remoteIP`/`remotePort`).
- MicroPython: `WLAN.connect`/`disconnect`/`isconnected`/`ifconfig`, and a `socket` module with UDP only (`socket(AF_INET, SOCK_DGRAM)`, `bind`, `sendto`, `recvfrom`/`recv`, `settimeout`/`setblocking`, `setsockopt` accepted, `close`; ephemeral ports from 49152).
- Checks: `UDP_RX_OVERFLOW` (16 unread datagrams per port), `NO_RADIO`.
- Example `wifi-udp` (a sensor broadcasts a pot reading, a display acknowledges by unicast) is in the acceptance and determinism suites.

Deviations: no TCP, DNS, DHCP timing, TLS, HTTP or access-point mode; no RSSI or roaming; datagrams over 1472 bytes are not fragmented; a socket polls every 250 µs.

**User components (Rhai, §8.3)** done:
- A project carries its own part definitions (`project.components`, ids `user/<name>`, `model.kind: script`, Rhai source in `model.source`), validated with the pack rules; undoable `defineComponent`/`removeComponent`. Saving refuses syntax errors and changes that would break existing instances (a pin used by a wire or probe, a param an instance sets); removing refuses a component still in use. A project with a broken component still loads: the problem shows up when it runs.
- Crate `script-host` (Rhai 1.27, no modules, no time, no `eval`): hooks `init()`, `on_pin_change(pin, high)`, `on_timer()`, state in `this`; API `read`, `is_high`, `drive(pin, volts)`, `release`, `timer(ms)`, `now_ms`, `param`, `print` (to the part's monitor). Limits per hook call: 100 k operations, call depth 32, strings 4 KiB, arrays 1024, maps 256.
- In the simulator a driven pin is a source with `r_out` (default 25 Ω) to ground; inputs use hysteresis (`vih`/`vil` params, default 2.0/0.8 V). Script timers are scheduled with boards and stimuli (ties: stimuli, boards, scripts); after each event the circuit is re-solved and pin changes delivered, up to 16 rounds (`SCRIPT_OSCILLATION`).
- A script error or budget overrun faults the component (`SCRIPT_FAULT`, its pins released); the simulation goes on.
- Web: "Project components" in the Add part menu, a component editor (pins, params, source), a generic box layout, script output in the serial monitor. Example `user-component` (an Uno enables a Rhai blinker and counts its edges) is in the acceptance, determinism and e2e suites.

Deviations: no `on_i2c`/`on_spi`/`on_uart`/`solve_stamp` hooks, no SVG/glTF visual and no custom layouts; one timer per component; drives are ideal sources behind a resistor (no current limit or analog load model); no fuzzing of the sandbox yet.

**Accurate AVR (§4.4)** done:
- Crate `mcu-accurate`: a clean-room ATmega328P at 16 MHz. Flash is predecoded once into instructions (the whole ATmega328P set, with the manual's flags and cycle counts) and loaded from Intel HEX.
- Peripherals as firmware sees them: GPIO (PINx toggle writes included), timers 0/1/2 in every waveform mode with overflow, compare and capture flags, USART0 (2-byte RX FIFO, overrun, UDRE/TXC), ADC (13/25 ADC clocks, free running, bandgap and temperature channels), INT0/INT1 and pin-change interrupts, EEPROM, interrupt priorities and the one-instruction delay after SEI/RETI, SLEEP.
- Timers are not ticked per instruction: counters follow from the cycle count (shared prescaler) and are brought up to date on register access and at their next flag event, so idle and busy firmware run equally fast.
- Same `Request`/`Step` protocol as fast mode (moved to `sim-core`), with Uno pin numbers.
  - The core runs in batches that end at its first register write with an external effect (pin drive, timer PWM output as a duty, UART byte, ADC sample), or at the next event of anything else in the simulation.
  - Pin levels (Schmitt trigger between VIL and VIH) and received UART bytes are pushed in before each batch.
  - Two accurate cores leapfrog in 10 µs quanta; with fast boards, scripts and stimuli the schedule stays exact.
- Firmware: `firmware/<board>/firmware.hex` chooses accurate mode for that board (CLI, web, desktop, `.ltp`). The web inspector can also load a `.hex` into an Uno. `scripts/build-avr.sh` builds C (avr-gcc + avr-libc) to HEX.
- Tests:
  - per-instruction flag and cycle tests;
  - avr-gcc firmware in `crates/mcu-accurate/tests/fw` (cycle-exact `_delay_ms`, interrupt-driven UART, ADC, PWM, INT0, PCINT, EEPROM);
  - example `uno-accurate` (pot → hardware PWM LED, INT0 button, serial echo) in the acceptance, determinism, perf and e2e suites.
- Performance: RTF about 22× native, 18× wasm (budgets 5× / 2×).

Deviations:
- Arduino sketches build for accurate mode with our own core (below), not arduino-cli: no Arduino libraries (Servo, Wire, …) yet.
- Only the ATmega328P (UNO and Nano pinouts); the Mega (ATmega2560) runs in fast mode only.
- No SPI, TWI, analog comparator, watchdog reset, clock prescaler or external timer clocks: their registers only store values.
- OCR double buffering and the one-tick compare-match delay are not modelled; the ADC reference is always AVcc; UART frames are 8N1 whatever UCSR0C says; EEPROM writes complete at once.
- Timer outputs reach the circuit as a PWM duty, not as edges.
- No ELF loader and no simavr/avr8js differential runs yet.
- `FLOATING_INPUT` and `UNDEFINED_LOGIC_LEVEL` are not reported for accurate boards (the core reads pins without asking).
- Fast-mode timing is not yet calibrated against this core.

**Arduino sketches in accurate mode** done:
- `toolchain/avr/`: a clean-room Arduino core for the ATmega328P, written from the Arduino language reference and the datasheet, with the same API as the fast-mode header plus `attachInterrupt`.
  - Timers as on an Uno: timer0 fast PWM /64 gives `millis`/`micros`; timers 1/2 phase-correct PWM drive `analogWrite`.
  - `Serial`: 64-byte RX and TX buffers driven by the RX and UDRE interrupts.
  - `delay` sleeps in IDLE between timer0 ticks when that cannot overshoot: same timing as a busy wait, fewer instructions to simulate.
- A board's `accurate` parameter (core pack 1.5.0, `mcu` model; 1 = on, ATmega328P boards only) chooses the build target. `lt run` builds `firmware/<board>/sketch.ino` with avr-g++ into `.build/<board>.hex`; `lt build x.ino -o x.hex` does the same.
- The desktop "Build & run" does the same through the sidecar; the user needs `gcc-avr` + `avr-libc` installed, like clang for fast mode. The web app has no avr-gcc: it explains that and still runs prebuilt HEX.
- Saved projects keep HEX built from a sketch in `.build/` as a cache.
- Tests:
  - the `uno-accurate` C firmware rewritten as an Arduino sketch gives the same serial output and LED current;
  - every Uno example sketch gives the same serial output and LED currents in both modes. The only exception is `millis()` reading 999 where fast mode says 1000: on a real Uno, timer0 overflows every 1.024 ms.
  - CI installs avr-gcc for these tests.

Deviations: no prototype generation for `.ino` (as in fast mode); `F()` strings stay in RAM; `attachInterrupt` exists only in accurate mode; no `tone`, `pulseIn`, `shiftOut` or SPI/Wire.

**Rewind (§4.7)** done, as replay + keyframes:
- `app_core::Timeline` wraps the `Simulator`. Its input log is the stimulus queue: file stimuli and injected inputs, applied or still queued.
- Seeking back restores the latest keyframe at or before the target (or rebuilds from t = 0), gives it the full log and runs forward. Inputs recorded after the target are replayed.
- A new input after a seek forks the run: later injected inputs and later keyframes are dropped. File stimuli stay.
- Keyframes are in-memory clones every 1 s virtual, at most 64 (the oldest go first). The AVR program is shared between clones; the Rhai engine is shared and stateless between hooks.
- `RunReport.end_ms` is the furthest time of the run or its last fork.
- CLI, sim-wasm (`Sim.seek`), desktop (`seek` command) and `SimBackend.seek` use it. The web footer has a timeline slider.
- Tests:
  - unit tests (accurate AVR, Rhai): fork from a keyframe, then replay from t = 0 and from a keyframe give the reference run;
  - a fast-board replay test;
  - the determinism script checks seek + replay in wasm for every example;
  - an e2e timeline test.

Deviations:
- Projects with a fast-mode board (wasmi paused inside a host call, which cannot be copied) get no keyframes: every rewind replays from t = 0, which is slow for long runs.
- Snapshots are not serialized (no `postcard`, no save to disk).
- Keyframes are not thinned for long runs.

**Nano and Mega boards, ambient temperature, MCU current total** done:
- Core pack 1.6.0 (39 parts):
  - `core/nano-compatible`: ATmega328P with the UNO pin numbers plus A6/A7 (pins 20/21, analog); fast and accurate mode;
  - `core/mega2560-compatible`: ATmega2560, D0–D53 and A0–A15 (pins 54–69), `Serial1`–`Serial3` on D18/D19, D16/D17, D14/D15; fast mode only.
- Boards have `defines`, the board variant's symbols, passed as `-D` to sketch builds. The Mega sets `ARDUINO_AVR_MEGA2560`: the fast-mode header then uses the Mega pin numbers and declares `Serial1`–`Serial3`. `lt run`, `lt build --board <kind>`, the desktop and the in-browser compiler pass them; validation allows C identifiers only.
- Accurate mode: ADC6/ADC7 read pins 20/21 (Nano; the UNO reports `BAD_PIN`). A Mega with `accurate` on is refused before the build, and the inspector does not offer the flag.
- Project `ambient_c` (25 °C when absent, −55…150 °C), set in the Analysis tab through the undoable `setAmbient` command. `T_j` in the OP table and `TEMPERATURE_HIGH` use it.
- New rule `MCU_OVERCURRENT` (error): the GPIO current a board's pins source, or sink, together above its `i_vcc_max`. ATmega328P/2560: 200 mA per VCC/GND pin; ESP32: 1.1 A cumulative IO output.
- Example `nano-mega-uart` (Nano pot on A7 → UART → Mega `Serial1`, PWM LED on D44, pot on A8) is in the acceptance, determinism and e2e suites. The in-browser compile e2e test builds its Mega sketch, so the defines reach the compiler worker.

Deviations:
- `TEMPERATURE_HIGH` and `RAIL_OVERLOAD` predate this step (electrical analysis); it adds the ambient setting and the MCU total.
- Nano A6/A7 accept digital calls in the simulation; on the hardware they are analog inputs only.
- The MCU total counts GPIO current only, not the chip's own supply current; the ATmega 100 mA per-port-group limits are not checked.
- On-board regulators are ideal sources: no regulator dissipation or `T_j`, only the rail `i_max`.

**I2C bus and displays** done (lifts the "no Wire" deviations above):
- Byte-level bus in `sim-core`: `I2cStart{sda, scl, addr, read}` (→ ACK), `I2cWrite{byte}` (→ ACK), `I2cRead{ack}` (→ byte), `I2cStop`; trace codes 16–19. The simulator finds the targets by the nets of the board's SDA/SCL pins; a read is the AND of all addressed targets (open drain). A target answers only while VCC−GND ≥ `v_min`.
- Device models (`app-core::i2c`, from the datasheets): `ssd1306` (128×64 OLED: command stream with arguments, horizontal/vertical/page addressing, column/page windows, segment remap, COM direction, start line, invert, display on/off), `lcd1602_i2c` (HD44780 behind a PCF8574: P0 RS, P1 RW, P2 E, P3 backlight, P4–P7 D4–D7; 8- then 4-bit init, DDRAM/CGRAM, entry mode, display shift, A00 ROM subset), `lm75` (LM75A: pointer, temperature 0.125 °C, config, THYST, TOS). `RunReport.displays` holds each display's content: pixels as hex rows, or text rows plus backlight.
- Core pack 1.7.0 (42 parts): `core/oled-ssd1306-128x64-i2c` (0x3C), `core/lcd1602-i2c` (0x27), `core/lm75a-i2c` (0x48, live `temp_c`). `addr` must be 8–119.
- Diagnostics: `I2C_ADDRESS_CONFLICT` (two targets with one address on one bus), `SUPPLY_OVERVOLTAGE` (VCC−GND above `v_max`), and at the first START `I2C_SDA_SCL_SWAPPED` (error) and `I2C_DEVICE_UNPOWERED` (warning).
- Firmware side:
  - `toolchain/libraries/` is on the include path of fast and accurate builds (CLI, desktop, in-browser compiler). `Wire.h`: one file, host calls in fast mode (the bus time is charged as SCL clocks: 10 for START + address, 9 per byte), TWI register polling on the ATmega328P; `begin()` resets 100 kHz in both. `LiquidCrystal_I2C.h` (the common library's method names) and `SSD1306.h` (1 KiB frame buffer, lines, rectangles, text with an original 5×7 font) are clean-room headers.
  - `Print` is now the base class of `HardwareSerial`, `TwoWire` and the display drivers in both cores; `SDA`/`SCL` constants per variant (UNO/Nano 18/19, Mega 20/21); `pgm_read_byte` in fast mode.
  - Accurate mode: TWI master in `mcu-accurate` (TWBR/TWSR/TWAR/TWDR/TWCR/TWAMR, prescaler, TWINT interrupt, status codes 0x08–0x58, one byte per 9 SCL periods).
  - MicroPython: `machine.I2C(id, scl=, sda=, freq=)` (bus 0 defaults SCL 18/SDA 19, bus 1 25/26) and `machine.SoftI2C(scl, sda)` with `scan`, `writeto`, `readfrom`, `readfrom_into`, `writeto_mem`, `readfrom_mem`, `readfrom_mem_into`; address NACK raises `OSError(ENODEV)`.
- Web/desktop: the OLED, LCD and LM75 layouts; screens are separate textures repainted only when the content changes; the inspector shows the LCD text (screen readers) and an LM75 temperature slider.
- Examples `i2c-displays` (UNO + LCD + OLED + LM75, same displays and serial in fast and accurate mode) and `esp32-i2c` (MicroPython scan, LM75, raw SSD1306 commands) are in the acceptance and determinism suites; `i2c-displays` also in e2e.

Deviations:
- No electrical model of SDA/SCL: no pull-up check, no rise time, no 3.3 V/5 V level check (an ESP32 can drive a 5 V LCD backpack).
- Controller only: no target (slave) mode, no clock stretching, no arbitration; STOP completes at once; no TWWC write-collision flag.
- Fast mode charges bus time but not the CPU work at the real clock: `i2c-displays` runs ~15 ms per loop slower than accurate mode (fast-mode CPU timing estimate).
- One display size each (128×64 OLED, 16×2 LCD); the LCD ROM maps only ASCII, ¥, →, ←, ° and CGRAM slots (drawn as ▒); OLED contrast, scrolling and charge-pump state are not modelled.
- MicroPython has no `framebuf` or `ssd1306` module; `SoftI2C` is the same byte-level bus as `I2C`, and `timeout=` is ignored.

**Actuators and PWM** done (prepares M1c, robot):
- PWM timing: `Request::PwmWrite{pin, period_ns, high_ns}` (trace code 20). `analogWrite` in fast mode is 490 Hz; accurate mode reports each timer output's real period and duty (normal/CTC/fast/phase-correct modes, toggle outputs). Pulses made by toggling a pin (interrupt-driven Servo and tone in accurate mode) are measured from the edges; a signal is stale after two periods, or 50 ms with no period yet.
- Solver: `Element::Motor` (steady-state DC motor: winding `r`, constant `k`, viscous `friction`, load torque `tau`; stalled below `r·tau/k`, then I = (V·b + k·τ)/(r·b + k²)). `Solution::speed` gives the shaft speed.
- Models: `servo` (pulse → target angle between `us_min` and `us_max`, slew at `deg_per_s`; supply load `r_load`, `r_stall` when the load torque reaches `torque_nm`), `dc_motor` (gear ratio, live `load_nm` at the output shaft), `buzzer` (load `r_load`; reports the tone frequency), `l298n` (inputs to GND via `r_in`, ENA/ENB jumpers as a 5 V pull-up through `r_en`, each output a saturated junction `vsat` + `r_on` to VS or GND, brake when both inputs are equal, outputs open when disabled; logic levels follow the solution by fixed-point iteration).
- Core pack 1.8.0 (46 parts): `core/servo-sg90`, `core/dc-gear-motor-tt` (1:48), `core/buzzer-passive`, `core/l298n-module`. `RunReport.actuators`: servo angle, motor rpm at the output shaft (signed), tone Hz.
- Diagnostics: `SERVO_STALLED`, `MOTOR_STALLED` (warnings), `DRIVER_OVERCURRENT` (error, an L298N output above `i_max`), `SUPPLY_OVERVOLTAGE` for servos.
- Firmware: fast mode `tone(pin, hz[, ms])`/`noTone` and `pwm_write` host import; AVR core `tone`/`noTone` on Timer2 CTC with an interrupt toggling the pin; shared `toolchain/libraries/Servo.h` (fast: 50 Hz host PWM; AVR: Timer1 at 2 MHz sequencing up to 8 servos from the compare-A interrupt, as the classic library, with a measured latency trim); MicroPython `machine.PWM(pin, freq=, duty_u16=, duty_ns=)` with `init`, `deinit`, `freq`, `duty_u16`, `duty_ns`.
- Fixed in both cores: `min`/`max` returned a reference to their own parameter when both arguments had one type (`decltype` of an lvalue conditional), so results were garbage.
- Web/desktop: servo horn at the live angle, motor rpm and buzzer Hz readouts on the canvas, the same values in the inspector, live load-torque sliders.
- Examples `actuators` (UNO: pot → servo, L298N speed/direction from PWM, buzzer pitch; serial equal in both modes, actuators within tolerance) and `esp32-servo` (MicroPython PWM) are in the acceptance and determinism suites; `actuators` also in e2e.

Deviations:
- Motors are steady state: no inrush, inertia or electrical time constant; speed follows the voltage at once. Servo current while moving is not modelled (only idle or stalled load).
- The two-state PWM solve switches one PWM pin (the first that is not a servo or buzzer signal); other PWM pins sit at their nearer level. Two power PWM outputs in one circuit average wrongly.
- Fast mode: a timed `tone(pin, hz, ms)` stops only inside `delay()`/`delayMicroseconds()`; `analogWrite` is always 490 Hz.
- AVR: `Servo` uses Timer1 (no PWM on pins 9/10 meanwhile), `tone` uses Timer2 (no PWM on 3/11), as the classic core. No audio output.

**Interrupts and SPI** done (lifts "no interrupts in fast mode"):
- Fast-mode interrupts: `attachInterrupt`/`detachInterrupt` (Uno INT0/INT1 on D2/D3, Mega INT0–INT5), `interrupts()`/`noInterrupts()`. `Request::AttachInterrupt{pin, mode}` (trace 21) tells the simulator which pins to watch; on a matching edge (CHANGE, FALLING, RISING; trace 23) it calls `FastBoard::interrupt`. The handler runs as a second resumable wasmi call (through the firmware's `lt_isr` export, a function-table index) above the paused main call; interrupts do not nest, wait while disabled, and never come between a request and its answer. A board inside `delay()` takes the interrupt at the edge's time and then finishes the delay.
- SPI: `Request::SpiTransfer{sck, mosi, miso, byte}` (trace 22, answers the MISO byte). Devices are chosen by their CLK/DIN nets and a low chip select; a CS rising edge latches. Model `max7219` (16-bit words, digit registers as matrix rows, scan limit, shutdown, display test; CS thresholds from the datasheet, VIH 3.5 V), part `core/max7219-matrix-8x8` (core pack 1.9.0, 47 parts).
- Firmware: shared `toolchain/libraries/SPI.h` (`begin`, `beginTransaction`/`SPISettings`, `transfer`, `transfer16`, buffer transfer, bit order, clock divider; fast: one host call per byte; AVR: SPCR/SPSR/SPDR polling). Accurate core: SPI controller peripheral (clock dividers and SPI2X, DORD, SPIF/WCOL, STC interrupt vector 17). MicroPython `machine.SPI(1|2, baudrate, *, sck, mosi, miso, firstbit)` and `SoftSPI` with `write`, `read`, `readinto`, `write_readinto`; bus time charged as 8 clocks per byte.
- Web/desktop: MAX7219 matrix layout (lit pixels in red).
- Examples `interrupts` (button on D2 counted by a FALLING handler during `delay()`) and `spi-matrix` (scrolling heart): same serial and displays in fast and accurate mode; acceptance, determinism and e2e suites. An ESP32 test drives the bus from MicroPython (a 3.3 V CS never reaches the MAX7219's VIH, so it stays blank).

Deviations:
- Fast-mode interrupt latency: at most one fuel slice (2.5 ms on the Uno) while the sketch computes; immediate inside `delay()`. LOW mode is taken as FALLING. Edges of PWM signals do not trigger interrupts. MicroPython `Pin.irq`: see below.
- SPI devices see mode 0 only; data mode and clock are stored, not modelled; fast mode (C++) charges no bus time. MAX7219: one module (no daisy chain), no code-B decoding, intensity not reported, fixed supply load.
- Accurate core: SPI controller only, SCK/MOSI edges are not shown on the pins, any SPDR access clears SPIF.

**MicroPython soft IRQs, board timers, MCP3008** done:
- Fast-mode board timers: host import `timer_set(id, period_us, periodic, f)` (period ≤ 0 stops it). A due timer queues `f` like a pin interrupt; a timer deadline also ends the time slice of a `delay()`, so it fires on time there. `irq_wake()` from a handler cuts the paused main call's `delay()` short.
- MicroPython (scheduler on): `Pin.irq(handler, trigger=Pin.IRQ_FALLING|Pin.IRQ_RISING)` and `machine.Timer(0–3, mode=ONE_SHOT|PERIODIC, period=ms | freq=Hz, callback)` / `deinit()`. The firmware's `lt_isr(slot)` only calls `mp_sched_schedule` and `irq_wake`; the callback runs in the main call at the next bytecode check or inside `time.sleep*`, which loops until its end time. Handlers are GC roots (`MP_REGISTER_ROOT_POINTER`); the scheduler's atomic sections mask board interrupts.
- SPI MISO: each selected device wired on CLK/DIN shifts the byte and returns what it drives; the board reads the AND of the devices whose DOUT is on its MISO net (1 where none drives). A CS falling edge starts a frame. Model `mcp3008` (start bit, single-ended or differential channel, null bit, B9–B0; code = round(1024·Vin/VREF), clamped), part `core/mcp3008` (core pack 1.10.0, 48 parts).
- Examples `spi-adc` (Uno: pot on CH0 → serial and an 8-row bar on the MAX7219 sharing the bus; same output in both modes) and `esp32-irq-adc` (MicroPython: button counted by `Pin.irq`, `Timer` sampling the MCP3008 at 3.3 V).

Deviations:
- MicroPython callbacks are soft IRQs only (`hard=True` is ignored): they wait for the next bytecode check, never run inside a C call such as `espnow.recv`'s polling, and at most 4 can be pending. `Pin.irq` returns None (no irq object).
- MCP3008: DOUT is read by the board, not solved as a circuit element; analog inputs load nothing and are sampled at once; after B0 DOUT drives nothing (no LSB-first repeat); CS thresholds fixed (VIH 2.0 V).

**ESP32 Arduino C++ + FreeRTOS** done:
- An ESP32 runs an Arduino C++ sketch when its `sketch` flag is set (inspector checkbox; MicroPython stays the default; the CLI picks by file, `sketch.ino` or `main.py`). Builds define `ESP32` and `ARDUINO_ARCH_ESP32` (GPIO numbering, every GPIO interrupts, Arduino-ESP32 A0–A19 aliases, LED_BUILTIN 2). Board field `sketch_ps_per_fuel` (3000 ps, against 500 for the interpreter) times compiled sketches. Core pack 1.11.0.
- FreeRTOS in fast mode (`toolchain/libraries/FreeRTOS.h`, included by Arduino.h on ESP32): `xTaskCreate`/`xTaskCreatePinnedToCore`, `vTaskDelete`, `vTaskDelay`, `vTaskDelayUntil`, `xTaskGetTickCount`, `taskYIELD`, critical sections; queues (`xQueueCreate`, send to back/front, receive, peek, FromISR variants, counts, reset); binary and counting semaphores and mutexes (`xSemaphore*`, FromISR variants). 1 tick = 1 ms.
- Scheduler in `FastBoard`: each task is its own resumable call (exported `lt_task(fn, arg)`) on its own shadow stack, swapped through the exported `__stack_pointer`; task 0 is Arduino's loopTask (setup, then loop, priority 1). The highest ready priority runs; equal priorities take turns at each 1 ms tick; switches happen at slice (60 µs on the ESP32) and host-call boundaries, never inside a critical section or between a request and its answer. Kernel calls `task_create`, `task_delete`, `task_yield`, `rtos_wait(addr, timeout)` and `rtos_signal(addr)`; queues and semaphores are firmware code on top of wait/signal. Interrupt handlers may signal (FromISR calls) but not block.
- Example `esp32-freertos` (button ISR → semaphore → priority-3 task → queue → logger task; periodic sampler with `vTaskDelayUntil`; loop() blinks): acceptance (exact serial order), determinism and e2e; a test checks round-robin between two busy equal-priority tasks and preemption by a higher one.

Deviations:
- (Lifted by the two-core scheduler below.) No priority inheritance; no task notifications, suspend/resume, software timers, event groups or recursive mutexes; task stacks and queues come from a 96 KB arena that is never freed. Critical sections do not nest.
- `sketch_ps_per_fuel` is estimated (≈ 7 Xtensa cycles at 240 MHz for a 9-instruction wasm loop body), not measured on hardware.
- Switching a board's `sketch` flag in the web keeps code already edited for the other language.

**Two cores and the firmware corpus** done:
- `FastBoard` schedules two cores. Each keeps its own clock and picks the highest ready task among those pinned to it (`xTaskCreatePinnedToCore`) or unpinned (`xTaskCreate`, `tskNO_AFFINITY`) and not running on the other core; the core whose clock is behind runs the next slice (core 1 on a tie), so pinned tasks run side by side. An idle core keeps pace with the busy one. Task 0 (setup/loop), interrupt handlers and timers run on core 1, as in Arduino-ESP32. `xPortGetCoreID` reads the running core (HAL `core_id`); `portNUM_PROCESSORS` is 2.
- Corpus tests: two pinned spinners finish together and an unpinned higher-priority task takes the free core (`freertos_tasks_run_on_both_cores`, exact serial trace); AnalogReadSerial, Fade, Servo Sweep and an I2C scanner, written from the published behaviour of the Arduino examples, agree in fast and accurate mode within 5% of full scale (`arduino_corpus_agrees_in_both_modes`), next to Blink, Button and the other examples already compared in both modes.

Deviations: requests from the two cores can reach the simulator up to one slice (10 µs) out of order; a critical section stops both cores (no spinlocks); handlers never run on core 0; the corpus is checked through serial, LED current and servo angle, not VCD pin traces.

**arduino-cli for real libraries** done: an accurate-mode build (`lt run`, and the desktop's `compile` command) first compiles against the clean-room core in `toolchain/avr`; if that fails and an `arduino-cli` is installed (`LT_ARDUINO_CLI`, else on `PATH`), it runs `arduino-cli compile --fqbn arduino:avr:uno` in a scratch sketch folder and takes its `.ino.hex`, so sketches that include libraries from the user's Arduino setup build with the official AVR core. Without arduino-cli the clean-room error says how to get it. A test drives the call through a stand-in `arduino-cli`.

Deviations: arduino-cli is used where installed, not bundled as a sidecar (it is GPL-3.0; bundling per platform is packaging work for the installers); always the Uno FQBN; not checked here against a real arduino-cli and the official core (the session's network has no access to the Arduino downloads), so whether the accurate core runs everything the official core uses is unverified; the web build has no arduino-cli path.

**Flashing real boards** done:
- Uno/Nano: crate `flasher` speaks the STK500v1 subset of Arduino's bootloaders (sync with retries, enter, load address + program page, read back and verify every page, leave), written from the protocol's public command list; the board is reset into its bootloader by a DTR pulse. `image_from_hex` trims the image to its last used 128-byte page. Desktop and CLI open the port with the `serialport` crate (no libudev); `lt flash <firmware.hex> --port P [--baud 115200]` (no argument lists the ports). The web does the same over Web Serial in `web/src/flash.ts` (Chromium).
- ESP32: an application `.bin` (from Arduino-ESP32 or ESP-IDF) is written at 0x10000: on the desktop and in `lt flash app.bin` by an installed `espflash write-bin` (`LT_ESPFLASH` overrides), in the browser by esptool-js (Apache-2.0, loaded on demand).
- Inspector: boards with an ATmega328P or an ESP32 get "Flash a real board" (a `.hex` or `.bin` file) with a serial-port choice on the desktop (the browser shows its own picker) and a progress/status line.
- Tests: the Rust protocol against a stand-in bootloader (programs and verifies the `uno-accurate` HEX; a silent port and a stuck bit are errors); e2e flashes the HEX through a stand-in `navigator.serial` and checks the DTR reset and the written reset vector.

Deviations: not run against real hardware here (no boards on this machine): the M1a criteria "flash a real Uno/ESP32 from desktop and Chromium" still need a manual check; the ESP32 path (espflash, esptool-js) is untested beyond type checks; only the app partition is written, so the board must already have a bootloader and partition table; espflash is used where installed, not bundled; the desktop shows no per-page progress; Mega (STK500v2) and the simulator's own fast-mode wasm cannot be flashed (an ESP32 sketch needs a real Xtensa build, e.g. from arduino-cli).

**Parts library v2** done (core pack 1.12.0, 69 parts):
- Arduino `pulseIn`/`pulseInLong`, `shiftOut`, `shiftIn` (`LSBFIRST`/`MSBFIRST`) in both cores, as loops over `digitalRead`/`digitalWrite`/`micros()`.
- Script parts (Rhai, `model.kind: "script"`): `core/hc-sr04` (TRIG high ≥ 10 µs, then after 0.2 ms ECHO high for 58.3 µs/cm, 2–400 cm, 38 ms with nothing in range; param `distance_cm`), `core/pir-hc-sr501` (OUT 3.3 V while `motion` is set and for `hold_s` after it ends, polled every 20 ms), `core/74hc595` (SRCLK shift, RCLK latch, SRCLR clear, OE high releases the outputs, Q7S cascade).
- Builtin `seg7` (eight LEDs A–G, DP to a common pin) and `rgb_led` (R, G, B dies with their own forward voltage): each pin is a series `rs` plus an LED diode, direction set by `common_anode`; reported as `leds_ma["<id>.<pin>"]`, with the per-LED overcurrent check. Parts: 7-segment 0.56" CC/CA red, RGB LED 5 mm CC/CA.
- Builtin `relay`: module input through `r_in` (to VCC when `active_low`, else to GND); the coil (`r_coil`, VCC–GND) is energised while the input is on and VCC ≥ `v_min`, and closes COM–NO, else COM–NC; open contacts are left out like an open switch. Solved in the same logic-state fixed point as the L298N. `CONTACT_OVERCURRENT` above `i_contact_max`. Part `core/relay-module-5v`.
- Variants on existing models: LED 3 mm red/yellow/green, resistor 2 W, 1N5408, zener 12 V 1 W, S8050, BD139, IRF540N, 18650 and LiPo 1S cells, pots 1 k/100 k.
- Examples `shift-7seg` (HC-SR04 by `pulseIn` → decimetre digit via `shiftOut` into a 74HC595 → 7-segment) and `relay-pir` (PIR → relay switching a 9 V lamp, PWM RGB status LED): acceptance in both modes, determinism and e2e.

Deviations:
- Script parts draw no supply current and use fixed thresholds (VIH/VIL params); the PIR has no warm-up time, retrigger jumper or sensitivity; the HC-SR04 has no beam angle, echo noise or temperature-dependent speed of sound.
- Relay switching is instantaneous (no coil inductance, bounce or flyback); the module's input LED/optocoupler is a resistor.
- 7-segment/RGB dies share one model per part: no per-segment brightness spread.
- DHT22 (single-wire timing) and 28BYJ-48 + ULN2003 stepper are not in this round.

**Parts library v3** done (core pack 1.13.0, 91 parts):
- I2C models `bmp280` (id 0x58, datasheet example trimming values at 0x88, ctrl_meas/config, soft reset, 20-bit data at 0xF7–0xFC; the raw values are found by bisection on the datasheet's integer compensation, so firmware gets the live `temp_c`/`pressure_hpa` back; forced mode samples once) and `mpu6050` (WHO_AM_I 0x68, asleep after reset until PWR_MGMT_1 clears bit 6, accel/temp/gyro at 0x3B–0x48 scaled by ACCEL_CONFIG/GYRO_CONFIG full-scale ranges; live `ax ay az` in g, `gx gy gz` in °/s, `temp_c`). Data registers are sampled at the first byte of each read transaction. `Chip::read` now takes the part's live params. Library `BMP280.h` (begin, readTemperature, readPressure).
- Builtin `stepper` (28BYJ-48 + ULN2003 board): IN1–IN4 above `vih` energise coils (`r_coil` each, VCC–GND) once VCC ≥ `v_min`; solved in the logic-state fixed point with the L298N and relays. After every event the coil pattern is matched against the 8 half-step patterns; a change of ±1/±2 half-steps moves the shaft (`steps_per_rev` full steps per turn), anything else moves nothing. `STEPPER_SKIPPING` when the average rate over ≥ 20 ms windows exceeds `max_rpm`. Reported as `Actuator::Stepper { angle_deg, steps }`. Library `Stepper.h` (4-wire, full steps; pins become outputs at the first step, as fast mode runs no I/O in static constructors).
- Script parts: `core/dht22-module` / `core/dht11-module` (open drain: after a host start pulse ≥ `start_ms` the script plays the response, 40 bits and the closing low as timed segments; DHT22 tenths with sign bit, DHT11 whole numbers clamped to 0–50 °C), `core/lm35` / `core/tmp36` (VOUT = `offset_v` + 10 mV/°C, polled every 20 ms). Library `DHT.h` (DHT11/DHT22, at most one read per 2 s, NAN on no answer or bad checksum).
- Fast mode gets a clean-room `<math.h>` (included by Arduino.h, as on a real core): sqrt/floor/ceil/trunc/fabs are wasm instructions; exp/log/pow/trig/atan2 use argument reduction + Taylor series (within ~4 ulp of the host libm on the test grid). The AVR core's Arduino.h now includes avr-libc's `<math.h>` too.
- wasmi compiles firmware eagerly: with lazy translation the compile work of a function's first call was charged as fuel, i.e. virtual time, and a large function (a setup() with everything inlined) needed more than a whole slice, halting the board. MicroPython start-up costs ~15 ms more natively.
- A board halted with nothing else scheduled is now reported (`FIRMWARE_HALTED`); before, the run ended silently.
- Variants: LED 3 mm blue/white, 10 mm red, 1N4001, zener 9.1 V, BC337, IRLZ34N, servos MG90S/MG996R, resistor 1/8 W, NTC 100 k, LDR GL5516, 3×AA and LiPo 2S packs, 12 mm button.
- Examples `i2c-sensors` (BMP280 + MPU-6050 tilt via `atan2`), `stepper` (pot → angle → Stepper.h) and `dht-lcd` (DHT22 → serial and LCD): acceptance in both modes, determinism and e2e.

Deviations:
- BMP280: one fixed set of trimming values; oversampling, IIR filter, standby time and conversion time are not modelled (data is ready at once); no SPI. MPU-6050: no DLPF, sample-rate divider, FIFO, interrupts, DMP or self-test; noise-free.
- Stepper: no torque, load or inertia; steps are never actually lost, only warned about; the board's phase LEDs are not drawn.
- DHT: the 2 s minimum interval between reads is not enforced by the sensor; LM35/TMP36 cannot output below 0 V (no negative-supply circuit).
- `math.h`: no errno, no long double; sin/cos lose precision for |x| ≫ 1e6.

**Parts library v4** done (core pack 1.14.0, 122 parts):
- Script API `show(text)`: a script part's display rows (`\n`-separated), reported in `displays` as text like the LCD; the script decides what an unpowered display shows.
- Script part `core/tm1637-4digit` (two-wire protocol: start/stop = DIO edge while CLK high, LSB-first bits sampled on CLK rising, ACK pulled low from the 8th falling edge to the 9th; data/address/display-control commands, 6 grid registers; the first 4 are decoded to characters, bit 7 of digit 1 = colon). Library `TM1637Display.h` (setBrightness, setSegments, clear, encodeDigit, showNumberDec/Ex), open-drain like the chip: a 1 releases the line to INPUT_PULLUP.
- I2C model `ds3231`: BCD time at 0x00–0x06 (24-hour), control/status/alarm registers stored, temperature at 0x11–0x12 in ¼ °C (live `temp_c`), pointer wraps after 0x12, OSF set until cleared. The clock is `start_unix` (UTC) plus virtual time; writing a time register restarts it from the written value. I2C chips now see the virtual time (`now_s`) on writes and reads. Library `RTClib.h` (RTC_DS3231 begin/now/adjust/lostPower/getTemperature, DateTime incl. `__DATE__`/`__TIME__` and unixtime).
- Builtin `keypad` (4×4): live `key` 1–16 (row-major, 0 = none) joins its row and column through `r_on`. A script that mirrors one line onto the other was tried first: it cannot tell a column the sketch drives low from one that floats (both read 0 V), so it reported the wrong key. Library `Keypad.h` (makeKeymap, getKey on key-down, waitForKey, debounce interval).
- Builtin `buzzer_active`: `r_load` across + −, reports `Actuator::Tone` at `hz` while the voltage across is ≥ `v_min`.
- Script parts: `core/joystick-module` (VRx/VRy = live `x`/`y` × supply behind `r_out`, SW to GND while `pressed`), `core/rotary-encoder-ky040` (follows live `position` one detent at a time, a full quadrature cycle per detent at 2 ms per phase, CLK first clockwise), `core/soil-moisture-module` (AO from VCC dry to 0.3·VCC saturated, DO low at or above `threshold`), `core/water-level-sensor` (S 0–0.7·supply over 40 mm).
- Fix: on AVR boards `pinMode(OUTPUT)` on a pin in INPUT_PULLUP now starts high (the pull-up bit is the output latch); it went low for an instant first, a glitch the TM1637 saw as a clock edge in accurate mode.
- Variants: resistors 3 W/5 W, 1N5822, UF4007, zeners 3.3 V 1 W/12 V 0.5 W/15 V 1 W, BC548, BC558, S8550, 2N4401, 2N4403, BS170, pots 5 k/50 k, LDR GL5539, NTC 5 k, CR2025, 2×18650, LED 3 mm orange / 10 mm white, motor 130, active buzzer 3 V.
- Examples `rtc-clock` (DS3231 → TM1637 HH:MM with blinking colon + date on serial), `keypad-buzzer` (code lock; the active buzzer through an NPN, as it draws ~30 mA) and `analog-inputs` (joystick, encoder by polling CLK, soil and water sensors): acceptance in both modes, determinism and e2e.

Deviations:
- TM1637: brightness is not shown; key scanning (0x42) is not modelled. Unknown segment patterns show as `?`.
- DS3231: no 12-hour mode, alarms, square wave/32 kHz outputs, aging offset or battery switch-over; the day-of-week register is computed from the date, writes to it are ignored.
- Keypad: one key at a time; no bounce. Encoder: no bounce, the detent count is the live param (no free spinning). Soil/water: linear approximations of a typical module, not calibrated curves.
- NeoPixel/WS2812 is not in this round: its 800 kHz one-wire protocol needs ~0.4/0.8 µs pulse widths, which the firmware produces with cycle-counted assembly (AVR) or the RMT peripheral (ESP32). Fast mode has neither cycle timing nor RMT, so only accurate mode could decode it, and a part that works in one mode only breaks the both-modes rule of the examples.

**3D bench, first slice** (start of M1c; no CAD yet):
- Crate `physics`: Rapier 0.36 (`f32`, `enhanced-determinism`), fixed 1 ms step, y up, SI units. Bodies are primitives (box, cylinder, ball) with a mass, fixed or dynamic, placed at a position (and, since the follow-up below, a start rotation); joints were revolute (world anchor and axis, optional limits, no contacts between the two bodies). A servo-driven joint is a force-based position motor: rated torque at 2° error (`torque_nm` / 0.035 rad), critically damped for the inertia of the chain it swings (parallel-axis sum, start pose), torque capped at `torque_nm`. `World` is `Clone` (Rapier's pipelines are workspaces and start fresh), so timeline keyframes keep working.
- Project format: optional `mech { gravity, bodies[], joints[] }`; a joint's `servo` names a circuit servo part and `zero_deg` the servo angle at the joint's start pose. Unknown bodies, non-servo bindings, zero axes and non-positive sizes/masses are refused when the simulator is built.
- Co-simulation in `app-core`: when virtual time advances, the bench steps every 1 ms; each joint targets its servo's slewing angle with the rated torque while the servo is powered and receives a valid pulse train, and is limp otherwise. Body poses (f32 bits) go to the trace every 10 ms (tag 24), so the native-vs-wasm determinism check covers the physics; `RunReport.mech` gives body poses (0.1 mm) and joint angles (0.1°).
- Web: "Circuit | 3D bench" switch when the project has a `mech` section; three.js perspective view with orbit controls, rendered on demand, bodies at the reported poses, joint angles in the overlay.
- Example `servo-arm` (two pots → two SG90 servos → shoulder/elbow of a two-link arm): pose acceptance in both modes, non-servo binding refused, determinism, e2e. Core wasm 0.8 → 1.4 MB brotli.

**Two-way coupling** (follow-up): the torque each servo-driven joint's motor applies (Rapier's motor impulse ÷ substep) comes back to the circuit. The servo's load conductance goes from idle (`r_load`) to stall (`r_stall`) in proportion to |τ| / `torque_nm`, quantized in 8 steps, so `I = I_idle + k·|τ|` and solved states stay cacheable (cache key = pin drives + servo loads). A sagging supply then weakens or unpowers the servo through the existing `v_min` check. Full torque held for 200 ms after the servo's own slew ended raises `SERVO_STALLED` with the held and commanded angles. A new command slews from the joint's measured angle. Battery charge is integrated between bench steps, since currents now change every millisecond. `servo-arm` powers its servos from a 4×AA pack with a common ground; from the Uno's 5 V rail, two slewing SG90s raise `RAIL_OVERLOAD` (577 mA). A 0.5 kg forearm stalls the shoulder at ~700 mA and overloads the pack.

**DC motors and wheels** (follow-up): a joint's `motor` names a DC motor part; the joint turns freely (no limits, no position loop). In the circuit the bound motor becomes its back-EMF `k·gear·ω_joint` (quantized to 50 mV, part of the solve-cache key) in series with `r`, so drivers, rails and batteries see start-up, running and braking currents. Each millisecond the bench takes the PWM-averaged terminal voltage and the exact joint speed, `i = (v − k·ω_m)/r`, and applies `gear·(k·i − b·ω_m)` to the joint (reaction on the other body; torques last one step). Bodies gain `friction` (Coulomb, default 0.5), and cylinders an `axis` (`x|y|z`, the collider is turned inside the unrotated body). The actuator report gives a bench motor's output rpm from the joint. Example `robot-car`: L298N, two TT motors, 4×AA, caster ball; drives 0.45 m in 1 s at ~139 rpm, then spins in place, in both CPU modes. The web bench frames the bodies' start poses.

**Sensors on the bench** (follow-up): `mech.mounts` puts circuit parts on the bench, and the bench writes their live params every step (the same params stimuli `set`, read by I2C chips and Rhai scripts when the firmware asks). An MPU-6050 on a body lies flat with its x along the body's x: `ax…az` (g) are the specific force, acceleration from the step's velocity change minus gravity, so +1 g on z at rest; `gx…gz` (°/s) are the angular velocity, both in the body's axes. An encoder (a part with `detents_per_rev`, e.g. KY-040 = 20) on a joint gets `position` = unwrapped joint angle in detents; the KY-040 script then plays the quadrature one detent per 8 ms (≤ 125 detents/s). `robot-car` counts left-wheel detents on an interrupt and reads the yaw rate over I2C: ~44 detents for 1 s forward, ≈ −250 °/s while spinning right. Pack `core` 1.15.0 (KY-040 1.1.0: `detents_per_rev`).

**Bench motor diagnostics** (follow-up): `BATTERY_OVERCURRENT` is now a continuous rating. It fires once a battery has delivered more than `i_max` without a break for 500 ms of virtual time, checked where charge is integrated. A start-up inrush or a short slew no longer trips it (`robot-car` starts clean); a sustained overload still does. A bench DC motor raises `MOTOR_STALLED` when, over a 200 ms window with more than 0.5 V across it, its joint turned less than a tenth of what that voltage would spin it freely (`|v| / (k·gear)`). This works on windows rather than instantaneous back-EMF because a jammed joint rocks on its limit. Example: `robot-car` with the left wheel's joint limited to ±5° stalls at ~0.7 A behind the L298N's drop.

**Rotations, joint kinds and contacts** (follow-up): a body takes a start `rot_deg` (Euler x, y, z in °, intrinsic, the same order as three.js so the web view matches). Joints gain a `kind`: `revolute` (default), `prismatic` (slide along `axis`, optional `limits_mm` from the start pose), `fixed`, `ball` (about `anchor`; `axis` is ignored by these two). Every kind is built the same way: one world frame at the anchor with its x along the axis, expressed in each body's start frame, so angles, slide travel, motor torque and speed are read from the joint's own frames and count from the start pose whatever the bodies' rotations. An IMU reads in its body's axes, so it follows the body's start rotation. Servos, DC motors and encoders are refused on anything but a revolute joint. The report adds `joints_mm` (slides) and `contacts`: pairs of bodies touching after the last step, from Rapier's narrow phase (jointed pairs never collide). `joints_deg` now lists revolute joints only. `robot-car` reports both tyres and the caster on the ground.

**Limit switches from contacts** (follow-up): a switch part (`switch` or `spdt` model) mounted on a body is closed (`on` = 1) while that body touches any other body; for an SPDT that means C–NO. New part `core/microswitch` is a lever limit switch: C, NC (`1`) and NO (`2`) on the `spdt` model (pack `core` 1.16.0). A flip invalidates the solution and the solve cache, as a stimulus does. Any touch counts: there is no lever travel, actuation force or bounce. Accurate cores normally run in batches up to the next known event, so while a switch is mounted every bench step (1 ms) bounds a batch and the firmware sees the flip within 1 ms. Example `bumper-car`: the `robot-car` chassis with a bumper on a fixed joint and a wall 0.3 m ahead. It touches at ~0.64 s, backs off for 0.4 s, turns and stops, in both CPU modes. Reversing a motor that is still turning forward drives its back-EMF above the supply. The L298N's switches, which have no flyback diodes, are then all reverse-biased and the motor loop floats on leakage. Its rounding noise (~1e-8 V) follows the circuit's voltage scale, not the node's own voltage. So the solver now settles nodes and junctions against 1 nV + 0.1 ppm of the largest voltage in the circuit.

**Ranging sensors on the bench** (follow-up): a part with a `distance_cm` param (the HC-SR04) mounted on a body gets `distance_cm` every bench step. The value comes from one ray cast from the body's centre along its own x axis, skipping the body itself, to the first other body within 4.5 m (Rapier's query pipeline); with nothing in range it reads 500 cm and the module times out. The module's script reads the param when it starts its echo, so nothing else changes. To aim a sensor, give it its own thin body on a `fixed` joint with a `rot_deg`. It is a single ray, so there is no beam cone, surface angle or minimum-range blind spot. Example `sonar-car`: the `robot-car` chassis with an HC-SR04 body on the front and a wall 0.5 m ahead. It ranges every 20 ms (50.5 cm at the start), brakes under 15 cm and stops at ~10 cm in both CPU modes (see the flyback diodes below).

**L298N flyback diodes** (follow-up): each output of the L298N module now has the board's two flyback diodes, OUT → VS and GND → OUT, with new param `vf_flyback` = 1.0 V at 1 A (1N4007-class). L298N 1.1.0, pack `core` 1.17.0. The output transistors still conduct one way, so before this a turning motor whose switches were reverse-biased had no current path: "brake" (both inputs low) coasted, and a reversal floated the motor loop on leakage. Now braking current flows through one low-side switch and one diode. It brakes while the back-EMF exceeds their ~1.9 V, then lets the motor roll on, as a real L298N does. A reversal returns current to VS through the diodes. `sonar-car` stops ~3 cm sooner after braking. Before, it coasted to ~7 cm.

**Gears between joints** (follow-up): `mech.gears` pairs two revolute joints: `b` turns `ratio` times as far as `a` (negative for two spur gears in mesh), counted from the start pose. Rapier has no gear constraint, and an impulse outside its solver cannot carry a load from a light pinion to a heavy arm, so each pair is built from three pieces:
- `b`'s joint motor, inside the solver, holds `b`'s speed at `ratio·ω_a` and pulls back a fifth of any drift in the unwrapped angles (multi-turn safe).
- `b`'s inertia seen through the mesh, `ratio²·I_b`, is added to `a`'s body about the joint axis, so the inertial coupling is implicit. A servo on `a` is also tuned for it.
- Only the non-inertial load goes back to `a` explicitly, one step late: `τ_a = −ratio·(τ_b − I_b·α_b)`. Gravity and outside loads change slowly enough for that.

For an ideal gear this gives `(I_a + r²·I_b)·α_a = τ_drive + r·τ_load`. A gear's `b` has no servo or motor of its own and sits in one mesh only. There is no backlash, tooth friction or efficiency. Rapier's motor impulse counts against the joint axis that `speed()` uses; `torque()` hid this by taking the magnitude. Example `gear-arm`: an SG90 turns a pinion in mesh with the arm's gear at −0.5; the servo going +60° sets the arm at −30°, held level before, in both CPU modes.

**Gearbox speed and torque** (M1b criterion "gearbox example reports correct output speed/torque"):
- **Brake (`damping`):** a revolute joint takes `damping` (N·m per rad/s), a viscous brake or dynamometer resisting with `damping`·ω. It is refused on a joint with a servo, whose position loop uses the same Rapier motor.
  - On a free or motor-driven joint it is Rapier's velocity motor with target 0. That is implicit in the solver, so it is stable however light the body.
  - On a joint a mesh drives, that joint's motor already holds the gear speed. There the brake is added to the torque the mesh delivers: `τ_b += damping·ω_b`.
- **Gear trains:**
  - A joint that one mesh drives and that drives another, such as the middle shaft of a two-stage box, no longer takes the downstream load on its own body as an outside torque. With a light shaft, that explicit torque diverged within a few steps.
  - Instead it passes the load up as a brake on the mesh that drives it, one step late. The load reaches, by explicit torque, only the first joint of the train, the one that a motor, a servo or nothing drives.
- **Report:**
  - `joints_rpm` gives the speed of each joint that a motor or a mesh turns.
  - `joints_nm` gives the torque each mesh delivers to its joint: positive along the joint's speed axis, and at steady state the load downstream.
  - `lt run` prints both on the joint lines, and the app's bench status shows them.
- **Example `gearbox`:**
  - Setup: a 6 V bench supply drives a TT gear motor turning a flywheel. Two stages follow, −1/3 and −1/4 (1:12 in all), with a 1 N·m·s/rad brake on the output.
  - Closed form: `ω_in = g·k·V/r / (g²k²/r + g²f + ratio²·c)`, from the motor model's torque line against the brake seen through the train.
  - Result: input 145.4 rpm, middle 48.5 rpm, output 12.1 rpm and 1.268 N·m. The test checks all of them against the closed form.

Deviations:
- Ideal gears: no efficiency, backlash or tooth friction.
- The motor's torque is still explicit, so the first joint of a train needs some inertia. Its stability bound is `(g²k²/r + ratio²·c)·dt < 2·I`, which is why the example has a flywheel rather than a 2 g pinion. Making the motor implicit, as Rapier's velocity motor with its back-EMF slope as damping, would lift this.
- A train's reflected inertia reaches only one stage up: the first joint does not carry `r1²·r2²·I_out`. This changes transients, not the steady state.

**Line sensors on the bench** (follow-up): bodies take a `reflectance` (0–1, default 0.5): the share of infrared light their surface sends back, e.g. 0.9 for white card and 0.05 for black tape. The 3D bench shows a body with a set reflectance as that grey level. A part with a `reflectance` param mounted on a body gets that param every bench step. The value comes from the ranging ray along the body's x, which now also reports which body it hit: the reflectance of the first other body within 2 cm, or 0 with nothing there (no light back, so it reads as black). New part `core/tcrt5000-module` (pack `core` 1.18.0): AO goes from VCC (black) to 0.1·VCC (white), and DO is low while reflectance ≥ `threshold` (0.4), polled every millisecond. To aim one down, give it its own body with `rot_deg` [0, 0, −90] on a `fixed` joint. It is one ray with a sharp edge, and there is no spot size or ambient light. Example `line-follower`: the `robot-car` chassis with two boards 15 mm either side of a 20 mm black tape that veers 8° left. A board over the tape stops the wheel on its side. After 1.8 s it is ~5 mm off the tape's centreline in both CPU modes; driving straight on it would be ~11 cm off.

**Bench editor** (follow-up): new command `setMech { mech }` replaces the project's bench (`null` removes it), with undo and redo. `Document::execute` builds the simulator for a new bench with no firmware and refuses one that does not build (a bad joint, an unknown servo, motor or mounted part), so the message is the same one a run would give. Undo and redo skip this check, so a loaded project's bench that does not build can still be returned to. In the web app, "+ 3D bench…" (or "Edit bench…") opens a Bench tab with the bench as JSON. Buttons there append a body, a joint or a mount with a free id, and "Save bench" sends `setMech`. It is JSON text only: there are no per-field forms and no picking in the 3D view.

**IR obstacle sensors** (follow-up): a part with both `distance_cm` and `reflectance` mounted on a body gets both from the ranging ray: the distance and the reflectance of the body hit (0 with none). New part `core/ir-obstacle-module` (FC-51 class, pins OUT GND VCC, pack `core` 1.19.0). OUT goes low while `distance_cm` ≤ `range_cm` · sqrt(reflectance / 0.9), polled every millisecond. The light that comes back falls with the square of the distance, so the trimmer's `range_cm` (10 cm, set for white) shrinks for darker surfaces: about 3.3 cm at reflectance 0.1. It is one ray, with no beam spread or ambient IR. Example `obstacle-car`: the `robot-car` chassis with the module on the front and a wall 0.4 m ahead. It sees a white wall at ~0.69 s (10 cm), then brakes, backs off and spins ~90° left; a dark wall is seen ~0.14 s later. Both CPU modes give the same result. Motor stall check: the 200 ms window now opens only once a joint is no longer turning back against its voltage faster than the stall bound. Before, a reversal from full speed (forward, then back, netting little) read as `MOTOR_STALLED`; a joint jammed on a limit still stalls.

**Picking in the 3D bench** (follow-up): clicking a body in the bench view, without dragging to orbit, selects it. The view casts a ray from the camera through the click (three.js `Raycaster`) and lights up the body it hits; a click on empty space clears the selection. The side panel shows the body's id, shape and whether it is fixed, its position from the last report (start pose before a run), its joints, what it touches and the parts mounted on it. "Edit…" opens the bench editor with that body's `"id"` line selected. This is web-only and the core is unchanged.

**Removing a part the bench names** (follow-up): `removePart` now also lets go of the part in the bench, as it already did for wires and probes. Joints lose it as their `servo` or `motor`, and mounts that carry it are dropped. The inverse batch ends with `setMech` holding the old bench, so undo binds the part again. Before this, the bench kept naming the missing part and the project failed only at the next run. The web app says what the removal freed, for example "s2 removed: joint elbow now turns freely. Undo puts it back." It does this only on removal, so free joints meant to be free, such as a caster, raise no warning. The CLI has no edit commands. Instead, the text report of `lt run` now has a `--- bench ---` section with one line per joint, saying what turns it (`servo s1`, `motor ml`, `gear ×-0.5 from input`, `free` or `rigid`) and its final angle or travel, plus one line per mount. A joint whose servo was taken out of the file then reads `free`. `--json` is unchanged.

**Reflective sensor spot and a PID line follower** (follow-up): a line sensor now reads the mean reflectance over a 6 mm square spot. The bench casts 16 rays from points across the sensor body's own y–z plane, so `World::range` takes a start offset in the body's frame. The points form a golden-ratio lattice: each has its own y and its own z, so the reading steps by 1/16 over an edge crossed at any angle. A square grid that fine would need 256 rays. An 11 × 11 grid gave 1/11 steps with 121 rays, and made `line-follower-pid` run ~24% slower. AO now grades over a tape edge instead of jumping. Example `line-follower-pid`: the two boards sit over the tape's two edges (±10 mm), so each is half on black when the car is centred. The sketch steers with a PD loop on AO left minus AO right, trimming the wheels' `analogWrite`. It first reads 783 counts (one board on black, the other on white). Within ~1.4 s it settles to 0 ± 98 counts (one spot step per board) and heads 8° ± 1° along the tape, in both CPU modes. The DO `line-follower` weaves along one edge instead. The spot is a fixed square with equal weights, whatever the sensor's height.

**Sonar cone** (follow-up): a sonar (a ranger without `reflectance`, e.g. HC-SR04) now hears a 15° cone, the angle on the module's sheet, instead of one thin ray. `World::echo` casts 17 rays (the axis plus two staggered rings of 8, at half and full half-angle). It returns the nearest hit whose surface faces back within 45° of its ray. A smooth surface met at a slant mirrors the ping away, so a floor met at a glance stays silent. A 2 cm pole 5.7° off the axis is heard; the thin ray misses it. The IR obstacle module keeps its thin ray. All rays are equally loud: no transducer lobe, no echo strength, no multipath. The existing car examples read the same as before.

**Topology rules** (M1a, §5.4): three rules read how parts are wired.
- `OUTPUT_CONTENTION` (error): two GPIO outputs on one net held at opposite levels.
- `MISSING_FLYBACK` (warning): a DC motor with a transistor's collector/emitter or drain/source on one of its pins, and no diode or zener part across its two pins.
- `TRANSISTOR_NOT_SATURATED` (warning): a BJT or MOSFET whose base or gate sits on a GPIO held at its on level, directly or through one resistor, that still drops more than 0.5 V at more than 1 mA. The message gives the drop, the current and the power, with the fix: a lower base resistor, or more gate drive or a logic-level MOSFET.

Some §5.4 rows need no rule yet:
- A divider beyond the ADC's range is already `PIN_OVERVOLTAGE`, because every board's ADC spans 0–VCC.
- LED without series resistor is `LED_OVERCURRENT`.
- Decoupling and capacitor-transient rules wait for bare MCU and capacitor parts; the library has none.
- The relay module and ULN2003 carry their own diodes.

Deviations: a gate or base fed from a fixed rail is not treated as a switch, to keep linear stages quiet. A motor driven high-side through a transistor counts as switched; a diode anywhere across the motor's pins counts as its flyback, whatever its orientation.

**Battery discharge model** (M1a, §5.5): battery parts carry two more parameters.
- `chem`: 0 alkaline, 1 Li-ion/LiPo, 2 lithium coin.
- `soc`: state of charge, 1 = full; it can be set live like any parameter.

What they change:
- The source voltage is the nominal `v` times the chemistry's OCV(SoC) curve, linear between 6 points. Alkaline reads `v` when full, so existing projects are unchanged. Li-ion reads 4.2/3.7/3.0 V full, at 60 % and empty; coin cells are flat down to a cliff at 2.0 V.
- The curve's 0 % point is the cutoff. `BATTERY_LOW` (warning) fires when the terminal voltage under load falls below it.
- Life = `soc` × capacity ÷ average current. Peukert's law (k 1.3 alkaline, 1.05 Li-ion, 1.2 coin) cuts the capacity above the current it is rated at: C/20 h, C/5 h, C/1000 h. Below that current no correction applies, because the law would promise more than the cell holds.
- An AA at 455 mA lasts 3.7 h, not the naive 5.5 h. The earlier low-current hand calculations are unchanged.

Deviations: SoC does not fall with the charge drawn during a run, since seconds of virtual time barely move it. There is one generic curve per chemistry, with no temperature or ageing.

**Boards on batteries and sleep states** (M1a, §5.5): a board part's new `usb` parameter (default 1) chooses USB power, where the rails stay ideal sources. With `usb: 0`, the board runs off the input its profile names in `power`: `5V` on Uno/Nano/Mega, `VIN` on the ESP32 DevKit.
- **Input load.** That pin becomes a load, the solver's new `Element::Load` (constant current, falling off linearly below 0.1 V). It draws `i_active`, or `i_sleep` while the MCU sleeps, plus whatever the other rails and the GPIO outputs deliver. The circuit is solved again until that sum settles, as with the L298N bridges.
- **Checks.** `BOARD_BROWNOUT` (input below `v_min`) and `SUPPLY_OVERVOLTAGE` (above `v_max`) watch the input.
- **Board currents** ⚠ Unverified, typical clone figures: Uno 46/34 mA, Nano 19/6 mA, Mega 70/35 mA, ESP32 DevKit 50/10 mA. The Uno barely drops asleep because its regulator, USB bridge and LEDs keep drawing.
- **Firmware APIs:**
  - fast mode: `<avr/sleep.h>` (`sleep_mode`/`sleep_cpu` sleep until an interrupt) and a clean-room `LowPower` library (watchdog periods, or `SLEEP_FOREVER`, ended early by any interrupt);
  - ESP32 sketches: `esp_sleep_enable_timer_wakeup`, `esp_light_sleep_start`, `esp_deep_sleep_start`, `esp_deep_sleep`;
  - MicroPython: `machine.lightsleep([ms])` and `machine.deepsleep([ms])`;
  - accurate mode: avr-libc's own `<avr/sleep.h>`, reading the core's SLEEP state.
- **Deep sleep** releases the pins, the radio and the interrupt handlers. At the wake time the firmware boots afresh from the module already compiled (`FastBoard::reboot`), and `micros()` restarts from that boot.
- **HAL.** The new imports are `hal.sleep(on)` (`Request::Sleep`), `hal.deep_sleep(us)` (`Request::DeepSleep`) and `hal.wait_irq(us)`, a delay that the next interrupt handler ends.
- **Examples.** `esp32-deep-sleep` (2S LiPo; 100 ms awake per second) averages 14.5 mA, matching the hand calculation. `uno-sleep` (3×AA; the button on INT0 wakes it) averages ~36 mA in both CPU modes.

Deviations:
- The regulators are ideal (no dropout or quiescent current beyond `i_active`/`i_sleep`), and every sleep mode draws the same current.
- No ESP32 wake sources other than the timer (and any interrupt for light sleep), no RTC memory and no `esp_sleep_get_wakeup_cause`/`machine.reset_cause()`.
- Accurate mode samples the sleep state at the end of each batch.

M1b started. **CAD kernel: parameters and sketch solver** done (crate `cad-kernel`, pure Rust, `libm` only, builds for wasm32):
- `ParamTable`: named expressions (`2 * wall + 40 mm`) with `+ - * /`, parentheses and units `mm`, `cm`, `m`, `in`, `deg`, `rad`. Values carry their length and angle powers, held in mm and rad; `+`/`-` between different dimensions is an error. Parameters evaluate in dependency order; each failure is reported under its own name (parse error, unknown name, the whole cycle, or `Depends` on a failed parameter).
- `Sketch`: points, lines, circles and arcs (radius implied by center and start), and the §6.3 constraints: coincident, horizontal/vertical, parallel, perpendicular, equal, distance, angle, radius, fix, midpoint, point on curve, line–circle tangent, symmetric.
- `Sketch::solve` runs Levenberg–Marquardt with `(JᵀJ + λI)` steps, so unconstrained geometry stays where it was. It then reduces the Jacobian at the solution, in constraint order, to get: the sketch's DOF, the under- or fully-constrained status of each point and curve (from the null space), constraints implied by earlier ones (redundant), and constraints left unsatisfied (conflicting).
- Tests: rectangles from rough starts (fully constrained, one dimension missing, a redundant parallel, a conflicting length), circle/arc/tangent/symmetry cases, 50 random rectangles with a fixed seed, JSON round trip.

Deviations: no `faer`, no cluster decomposition and a numeric Jacobian: one dense solve for the whole sketch, ≈ 33 ms for 200 points + 200 lines in release (the 2 ms drag target needs clusters and an analytic Jacobian); no ellipses or splines; tangency only line–circle; sketch dimensions were numbers (lifted below).

**Feature timeline and op IR** done (`cad_kernel::timeline`):
- `Timeline`: parameter table, ordered features, rollback marker (features from the marker on are suppressed, not deleted). Phase-1 feature types: sketch (on XY/XZ/YZ or a datum plane, with `dims` binding constraint values to expressions), extrude (distance, symmetric), revolve (about a construction line of its sketch), fillet, chamfer, linear and circular pattern, mirror, boolean, datum plane (offset), STEP import.
- `regen_plan(from)` evaluates parameters, drives and solves each sketch, extracts closed profile loops, resolves planes and expressions to numbers, and emits an `OpProgram` for features `from..rollback`. Earlier features are walked but emit nothing, since the executor caches their shapes.
  - Profile loops: lines and arcs joined at shared points or coincident constraints; every joint must join exactly two curve ends. Circles are loops on their own. Construction curves are left out.
  - Bodies are named by the feature that created them; fuse, cut and the dressing features need a current body.
- The IR (`Op`) carries only numbers in mm and rad: profile loops with frames, extrude, revolve, fillet/chamfer on `TopoRef`s, patterns as steps, mirror frames, booleans, STEP import.
- `TopoRef` = feature id + generator (lateral face/edge from a sketch curve, cap, cap edge) + optional centroid fingerprint.
- Errors are collected per feature: a wrong dimension (length vs angle), a conflicting or unconverged sketch, an open or branched profile, a missing body, a non-construction revolve axis, a bad count. A feature that uses a failed one reports "uses failed feature X".

Deviations: the IR is serde data (JSON in tests), not postcard bytes yet; sketches sit on principal or datum planes only (not on faces); no hole detection inside profiles (left to the executor); patterns and mirrors take whole features, not faces; Sweep/Loft/Shell op variants not reserved yet.

**OCCT executor, first slice** done (crate `occt-bridge`, native only):
- A C++ executor over OpenCascade 7.6 (`cpp/executor.cpp`) exposes a C ABI of opaque shape handles. The Rust `Executor` walks the `OpProgram` op by op and keeps profiles by sketch feature id and bodies by name, so a later regeneration can send only the ops from the edited feature on.
- Profiles: one planar face per loop (lines, three-point arcs, circles). Nesting depth comes from area and point classification: holes and islands are found by the executor, as the IR leaves them to it.
- Extrude along the sketch normal (a negative distance goes the other way; `symmetric` splits the distance across both sides) and revolve about the construction line. Each face is swept, then even depths are fused and odd ones cut, in depth order. `new`, `fuse` and `cut` apply the result to the body, and `boolean` folds tool bodies into the target.
- Volume (`BRepGProp`) and triangle meshes (`BRepMesh`, outward winding, f32 positions in mm).
- Errors are per feature: OCCT exceptions and failed builders become messages, and ops on a missing profile or body say so.
- `lt cad <timeline.json> [--step out.step] [--stl out.stl]` regenerates a timeline, prints each body's volume and triangle count, and exports all bodies. If a feature fails, nothing is exported.
- Tests check hand-computed volumes: a plate with a hole and an island, cut and fuse into the current body, full and quarter revolves, a boolean. They also check that the mesh's signed volume matches the B-rep's within 1%. CI installs OCCT with `scripts/occt-dev.sh` and sets `LT_REQUIRE_OCCT`, so the tests cannot pass on the stub.

Deviations:
- System OCCT: Ubuntu's `libocct-*-dev` 7.6.3. Its packages leave out `NCollection_AliasedArray.hxx`, so the script fetches that header from the same OCCT tag into `target/`, checked by SHA-256.
- No source build yet for macOS/Windows; the Emscripten build is described under "Web CAD module". Where OCCT is missing, the crate builds a stub whose every op fails with a message.
- The ABI is per-op handles driven from Rust, not `execute(program_bytes)`.
- Not yet in this slice (all landed later, below):
  - fillet, chamfer and STEP import;
  - `TopoRef` resolution and naming history;
  - a shape cache keyed by input hash;
  - the desktop app and the 3D view.

**Patterns, mirror and export** done (`occt-bridge`):
- The executor keeps what each extrude or revolve added to or cut from its body (its tool solid and op). Linear and circular patterns repeat that tool `count − 1` times by the step (translation, or rotation about the axis); a mirror adds one copy reflected in the plane. Each copy gets the feature's own op, so a patterned hole cuts and a patterned boss fuses; copies of a `new` feature are fused. Patterning anything else (a boolean, another pattern) reports that it cannot be repeated.
- STEP export: OCCT's `STEPControl_Writer`, AP214, mm, all named bodies in one compound. It needs `libocct-data-exchange-dev`, which `scripts/occt-dev.sh` now installs. `build.rs` reads the OCCT version from `Standard_Version.hxx` and links `TKSTEPBase`/`TKSTEPAttr`/`TKSTEP209`/`TKSTEP` before 7.8, `TKDE`/`TKDESTEP` from 7.8 on (e.g. Arch's 7.9); CI only exercises 7.6.
- STL export: our own binary writer over the executor's meshes (`Mesh::stl`), one solid, mm, with facet normals from the winding.
- DXF export (`lt cad <timeline> --dxf out.dxf`, `cad_kernel::dxf::sketches`): every sketch's solved profile as ASCII DXF R12, with LINE, ARC and CIRCLE entities.
  - Coordinates are the sketch plane's (u, v) in mm, with `$INSUNITS` = 4 (mm), and each sketch goes on a layer named by its feature id. Construction curves are left out, as in the profile.
  - Arcs are written counter-clockwise: a clockwise arc swaps its ends.
  - It comes from the plan, not the solids, so it needs no OpenCascade and is written before the solids are built.
  - It uses our own writer, about 40 lines; the `dxf` crate was not needed for three entity types.
  - Checks: a unit test of the angles and layers, an `lt cad` test on a corpus part, and ezdxf reading the corpus sketches and a slot with arcs with no audit errors (not in CI).
  - Deviations:
    - sketches only: no planar faces or projected views of the solids, which need OCCT sections or HLR;
    - the CLI only: the app exports neither STEP, STL nor DXF yet.
- Tests: a row of four holes plus a mirrored boss, and four pins in a circular pattern, against hand-computed volumes. A box is exported to STEP (header and a `MANIFOLD_SOLID_BREP`) and to STL, whose triangle count, size and signed volume are checked.

Deviations:
- Patterns and mirrors repeat whole features, not faces, as the IR already does.
- Copies are fused or cut one at a time: fine for tens of copies; a large pattern needs one boolean with all copies as tools.
- STEP export has no colours or names per body yet (needs `STEPCAFControl`).

**STEP import** done (`occt-bridge`):
- `ImportStep` reads every root of the file with `STEPControl_Reader` (units mm) into one shape, a new body named by the feature, so later features fuse, cut or pattern onto it like any body.
- The executor opens the path as given; `lt cad` resolves it against the timeline's folder. A missing or unreadable file fails the feature with the path in the message.
- Round trip: a plate with two holes and a revolved ring is exported, imported and fused with a boss. The imported volume matches the exported one within 1e-6 relative, the M1b criterion.

Deviations: no colours, names or assembly structure (`STEPCAFControl`/XDE); several solids in one file come in as one compound body; no healing (`ShapeFix`) of foreign files.

**Naming, fillet and chamfer** done (`occt-bridge`, risk #2):
- Every shape handle carries a naming map: a key per generated edge, such as `pad: lateral edge of curve 1` or `pad: end cap edge of curve 0`. The profile records which sketch curve each edge came from. Extrude and revolve name the start and end cap edge of each curve (`FirstShape`/`LastShape`) and the lateral edges its vertices swept (`Generated`). A lateral edge where two lines meet carries both curves' keys.
- Each later operation carries the map on with OCCT's history: the profile-loop booleans, fuse/cut, pattern and mirror copies, fillet and chamfer. A sub-shape becomes its `Modified` images, or is kept if the result still holds it. `IsDeleted` is not used: `BRepFilletAPI_MakeFillet` reports untouched edges as deleted.
- Fillet and chamfer turn each `TopoRef` into its key and pick the matching edges in the current body. With several matches, such as the two lateral edges of a line, the reference's `centroid` picks the edge with the nearest midpoint. There is no guessing:
  - no match fails with "reference lost; reselect";
  - several matches and no centroid fail with "N edges match…";
  - two matches equally near fail too;
  - a `cap` reference is a face and fails.
- OCCT chains the edge to its tangent neighbours, as CAD tools do: a chamfer on an edge that runs into a fillet carries on round it.
- Test: a block with a hole cut, a fillet on one vertical edge (by curve and centroid) and a chamfer on a top edge, against (r² − πr²/4)·L and d²/2·L. After the sketch is widened from 40 to 50 mm, the same references still pick the same edges and the volumes match again. The error cases are tested too.
- Links `TKFillet`.

Deviations:
- Only edges are named: no faces yet (shell, draft and face selections need them), and no vertices.
- When an edge is split, each piece keeps the key and the centroid picks one piece, not the whole chain.
- A circle's lateral edge is its seam and cannot be filleted.
- Keys are strings inside the executor; the UI will need the map back (key → edge) to make references from a pick.

**CAD view in the app** done (desktop):
- A CAD view sits next to Circuit and 3D bench. "Open timeline…" reads a timeline JSON. The desktop app regenerates it with the executor through the `cad_regen` Tauri command and shows each body in the bench's three.js view. The panel lists each body's volume and each failed feature's message.
- Meshes travel as JSON number arrays (chordal deflection 0.1 mm), in mm with z up. The view scales them to metres with y up, as the bench is.
- `lt_cli::cad_regen` is the one regeneration path: parse, plan, resolve import paths, run. Both `lt cad` and the Tauri command use it. The command runs it on a blocking thread, as the executor's handles are not `Send`.
- On the web it runs the Emscripten module (see "Web CAD module") when the build includes it, else it says the build has none.

**Web CAD module** (M1b criterion "corpus regenerates identically native vs web"):
- **OCCT build:** `scripts/build-occt-wasm.sh` builds OCCT 7.6.3, the version CI's native build uses, with Emscripten.
  - It is static and holds only the 19 toolkits the executor needs, as the closure of their `EXTERNLIB` lists.
  - It is built with wasm exceptions, because modelling failures arrive as C++ exceptions.
  - It takes about 20 minutes on 4 cores.
- **Executor module:** `crates/cad-wasm` is the same Rust executor and C++ code as the desktop app, built for `wasm32-unknown-emscripten`.
  - `occt-bridge/build.rs` links the static toolkits there.
  - `scripts/build-cad-wasm.sh` writes `target/cad-wasm/cad.{mjs,wasm}`, an ES module factory.
  - It exports `lt_cad_regen(timeline JSON) → result JSON`, the CAD view's `{bodies, errors}`. That is `occt_bridge::regen_view`, which now also backs the Tauri command.
  - One executor lives across calls, so edits reuse the shape cache.
- **Pitfalls found on the way:**
  - OCCT's CMake defines `OCC_CONVERT_SIGNALS` on Unix, which puts `setjmp` inside `try` blocks. This Emscripten (7.0.5) then emits a module that wasm-opt rejects ("popping from empty stack"), so the build undefines it; wasm has no POSIX signals to convert anyway.
  - Emscripten's default 64 KB stack overflows silently into the heap in OCCT's intersectors: the first cut crashed in `free`. The module links with `STACK_SIZE=8MB`.
  - `emcc` links as C, so the module adds `-lc++ -lc++abi`.
- **Size:** 13.9 MB raw, 4.9 MB gzip and 3.45 MB brotli for the `.wasm`, against the 20 MB budget; the `.mjs` is 70 kB.
- **Native vs web:** `node scripts/cad-wasm-corpus.mjs target/cad-wasm target/release/lt` regenerates the whole corpus in the module and checks four things for each part:
  - the hand-computed volume (1e-6 relative);
  - the edited volume;
  - no errors;
  - each body's volume (to 1e-3 mm³) and triangle count against `lt cad`.

  30/30 pass, at 1–60 ms per part in Node.
- **In the app:** `WasmBackend.cad` runs a module worker (`cad.ts`, `cad.worker.ts`) that imports `<base>/cad/cad.mjs` on the first regeneration. `scripts/build-web.sh` copies the module there when `target/cad-wasm` exists.
  - Without it the worker reports "This build has no CAD module…"; an e2e test checks this by blocking the file.
  - With it, an e2e test regenerates a corpus part in Chromium. The test skips when the local build has no module.
- **CI:** `.github/actions/cad-wasm` (§9.2) builds the module in the `core` and `web` jobs and in Pages.
  - `core` runs the native vs web corpus comparison against its own `lt`.
  - `web` runs the browser test.
  - The Pages app ships the module.
  - The OCCT tarball is checked against a pinned SHA-256.

Deviations:
- No STEP import on the web: the module has no file system yet, so imports fail with their path.
- emsdk is pinned (7.0.5); `rustc` is CI's stable, so a stable that breaks the Emscripten target shows up as a red `core`/`web` job.

**Flat layout** (§6.6, M1b): the 3D bench's "Top view" button shows the same scene from above.
- **View:** an orthographic camera looks down y with −z up the screen, the bench's 1 cm grid underneath. It pans and zooms only, and opens framing the bodies.
- **Placing:** dragging a body moves it in x and z, snapped to 1 mm, with its position read out while dragging.
  - On release, the app writes the new start positions through the undoable `setMech`.
  - The body moves with every body joined to it (`mechGroup`: the joint graph's component, a fixed frame included), and those joints' anchors move by the same step (`moveGroup`). A joint therefore keeps its geometry, and a robot moves as one piece.
  - A placement edit keeps the camera where it is; only a bench with other bodies is framed again.
- **Measuring:** shift+click two points (on a body or on the floor plane) draws a dimension line over the bodies and reads out the distance and its Δx and Δz in mm. A third click starts over.
- **Test:** an e2e test on the gearbox drags the frame. It checks that the frame, a wheel and a joint anchor moved by one snapped step while heights stayed the same, then measures two points.

Deviations:
- **Plan view only:** no rotation and no height changes in the flat layout, and no snapping to other bodies.
- **Groups follow joints:** a body joined to the bench's ground moves the ground with it; to move one body alone, remove its joint first.

**URDF import** (§6.5, first slice of M1c): `physics::urdf` turns a robot description into the project's `mech`.
- **Links** become bodies, z up turned to y up. A link takes its collision shapes, or its visual ones if it has none. One primitive stays a primitive; several shapes, or a mesh, become one mesh.
  - `<inertial>` gives the mass and the new `BodyDef.inertia` (centre of mass and tensor), which Rapier and the servo loop use. A tensor that is not positive definite falls back to the shape's own inertia, with a note.
  - An empty frame glued to its parent (`tool0`, `world`) is folded into it. An empty link on a moving joint gets a 5 mm ball.
- **Joints:** revolute, continuous, prismatic, fixed and floating, with their limits. A joint that cannot be at 0 starts at its nearest limit, with a note. `mimic` between hinges becomes a gear pair.
- **The root** stands fixed on the bench, with everything glued to it; a wheeled robot needs `fixed` set to false.
- **Meshes:** STL, binary or ASCII, with `scale`. The app matches each URI to the picked or zipped file whose path ends most like it. The CLI looks for `package://` in the folders above the URDF.
- **Use:** "Import URDF…" in the bench editor fills in the JSON and lists the notes. The user adds each joint's `servo` or `motor`, then saves (undoable). On the command line: `lt urdf robot.urdf [--mech bench.json]`.
- **Tests:** `tests/urdf/demo_arm` is an original two-hinge arm. Driven by servo-arm's sketch to ±90°, it stops at its limits of 60° and −80°. An e2e test imports it from a zip.

Deviations:
- **Parser:** `roxmltree` with an in-house reader instead of `urdf-rs`: one small dependency, no file access of its own, so the same code runs in the browser.
- **Formats:** no OBJ, glTF or COLLADA meshes, no xacro (expand it first), no planar joints.
- **Left out:** `effort`, `velocity`, `dynamics` and `mimic` offsets (the servo or motor part sets torque and speed), and limits of ±180° or more.
- **Collisions:** a link collides as its convex hull. Bodies joined directly do not collide.

**URDF export** (§6.5, fifth and last slice of M1c): `physics::urdf_out` writes the bench's robot as a URDF with its meshes.
- **Which robot:** a URDF holds one tree, so the group of joined bodies with the most joints is written. The rest (a floor, a wall) is left out, with a note.
- **Links:** each body's shape, as both visual and collision, with the mass and inertia the bench simulates. A mesh becomes an ASCII STL. A fixed base hangs from a `world` link.
- **Joints:** a link's frame sits at the joint that carries it, so every joint is at 0 in the start pose. The base becomes the root: a joint written the other way round is flipped, and its angle keeps its sign. A gear pair becomes a `mimic`, a hinge without limits is `continuous`.
- **Refused:** ball joints, loops, a robot fixed to the bench in two places, repeated names. The result is read back with the importer before it is given out.
- **Use:** "Export URDF" in the bench editor downloads a zip; `lt urdf <project-dir> --out <dir>`.
- **Tests:** an arm with a turned mesh, a slide and a gear pair falls the same way for 0.3 s after a round trip.

Deviations:
- **Placeholders:** `effort` and `velocity`, which a URDF requires, are written as 10. A slide without limits gets ±1 m.
- **Left out:** servo and motor bindings, mounts, friction, reflectance and the drone's rotors. They stay in the project.
- **Mesh paths** are relative to the URDF, not `package://`.

**Collision check** (§6.5, second slice of M1c): `physics::collide::check` examines a bench without running it.
- **Static:** pairs of bodies more than 0.1 mm inside each other in the start pose, with the depth. Flush parts do not count.
- **Swept:** each hinge or slide goes alone through its travel (a hinge without limits, a full turn), with the gear train behind it. For each pair of bodies and direction, it reports the position nearest the start where they meet.
  - Steps follow the distance left and a bound on the pair's speed (conservative advancement), so a thin wall is not jumped over.
- **Self-collision:** a robot's own bodies are checked like any others. Bodies glued by fixed joints count as one part. Parts that a joint connects are checked only if they start apart, since most overlap at the pivot.
- **Use:** "Check collisions" on the 3D bench lists the findings until the bench changes. `lt check <project-dir | bench.json>` prints them and fails if there are any.
- **Tests:** seeded cases with positions known by hand: an overlap, a 0.2 mm wall, a folding lid, a slide, a gear pair and a closed loop.
- **Found in the examples:** servo-arm's upper arm meets the base at −4.9°, gear-arm's arm meets its base at 136.6°, and the line followers' tape lies 0.3 mm inside the ground.

Deviations:
- **One joint at a time:** poses that need several joints moved together are not sampled.
- **Convex hulls, no decomposition:** a concave mesh counts as its hull, as in the simulation, and can give false hits.
- **Not swept, and listed as such:** ball joints, slides without limits and joints in a closed loop.
- **Range:** a joint's limits count, not its servo's range.

**Drone check** (§6.5, third slice of M1c): `physics::drone::check` works out what the bench's multicopter can do, without flying it.
- **Description:** `mech.drone` names the battery part, the electronics' watts and the rotors. A rotor has its body, propeller centre, turning direction, propeller diameter, `ct` and `cp`, and the motor's `kv`, `r_ohm`, `i0_a` and `i_max_a`. The drone is everything joined to the rotors' bodies.
- **Model:** thrust `ct·ρ·n²·D⁴` and torque `cp·ρ·n²·D⁵/2π` (the §6.5 `k_T ω²` and `k_Q ω²`), motor current and voltage from KV, and a lossless ESC. The battery part gives voltage against charge, internal resistance, capacity and Peukert's exponent (§5.5).
- **Report:** mass, full-throttle thrust and current with battery sag, thrust-to-weight, centre-of-mass offset, propeller clearance, and in hover the throttle, speed, current, power and flight time.
  - Hover shares the thrust so that the drone stays level and does not turn, so an off-centre load shows up as a harder-working rotor.
  - Flight time follows the falling voltage down to the cutoff, or until the battery cannot hold the hover.
- **Warnings:** thrust-to-weight below 2, currents above the battery's or a motor's rating, a centre of mass off by more than 10% of the arm, rotor torques that do not cancel, a hover that is not possible, and less than 5 mm around a propeller.
- **Use:** "Check drone" on the 3D bench, which draws the propeller discs; `lt drone <project-dir>`.
- **Reference:** the new example `quad` (0.5 kg, 5-inch propellers, the new part `core/battery-lipo-3s-1500`). A hand calculation at the nominal 11.1 V gives 77.1 W and 11.07 min with Peukert's law; the check gives 77 W and 10.8 min. Without Peukert's law the hand figure is 12.95 min.

Deviations:
- **Outside the circuit:** brushless motors and ESCs are not circuit parts, and the battery's own parameters count, not the solved circuit.
- **Static air:** sea level, no forward speed, no ESC losses, no interference between propellers.
- **Clearance:** a propeller is not checked against the body that carries it.

**Drone test flight** (§6.5 test mode, fourth slice of M1c): when `drone.flight` lists points, running the bench flies the drone to them.
- **Description:** `flight: [{at_s, to}]`: from `at_s` on, hold the point `to`, in metres from the start position. A rotor may give its inertia `j_kg_m2`; by default it is `0.3·D⁵`, 1e-5 kg·m² for a 5-inch propeller with its bell.
- **Rotors:** every 1 ms bench step integrates each motor's speed (back-EMF, resistance, no-load current, propeller torque) and puts thrust and reaction torque on the rotor's body. The battery's sag is solved together with the motor currents. An ESC holds its motor within `i_max_a`.
- **Reference pilot:** position, speed, lean, then each rotor's share and duty, at 1 kHz. It flies any rotor layout that can hold level and on its heading; others are refused.
- **Report:** `mech.flight` has the position, throttle, current, battery volts and charge used, and per step the time to 90%, the overshoot, the settling time (5% of the way, at least 1 cm) and the remaining error. Shown on the 3D bench's status line and by `lt run`.
- **Result:** `quad` hovers at 39% and 6.2 A, as the static check says. It settles 0.4 m sideways in 0.8 s with 1% overshoot.

Deviations:
- **No user firmware yet:** §6.5 also allows a flight under the user's sketch. That needs ESCs as parts driven by the board's pulses.
- **No integral term:** the pilot knows the mass and the battery's voltage and reads the true position and attitude, so nothing is left to integrate. It is not a model of a real flight controller's sensors.
- **Battery:** its voltage stays at the part's `soc` during the flight, and the circuit does not see the drone's current. Only `used_mah` counts the charge.
- **Air:** no drag, ground effect or gyroscopic torque of the propellers.

**CAD assemblies, part 1: placement** (§6.4; part 2 below adds joints and the bench):
- **Format:** an assembly is JSON `{name, parts: [{id, timeline, pos, rot_deg}]}`, held by `cad_kernel::Assembly`.
  - `pos` is where the part's origin goes, in mm.
  - `rot_deg` uses the bench's convention: intrinsic Euler angles about x, then y, then z, so `R = Rx·Ry·Rz`.
  - `timeline` is the part's timeline, given inline or as the file name of one.
  - `Assembly::check` rejects an empty list and ids that are duplicated, empty or contain `/`.
- **Regeneration:** `occt_bridge::regen_view` takes a timeline or an assembly, and an assembly works on desktop, web and CLI alike.
  - Parts sharing a timeline regenerate it once, so they reuse the executor's prefix cache.
  - Each instance's meshes are then placed. Bodies are named `<part>/<body>`; volumes are unchanged by a rigid move.
  - Errors carry the ids of the parts that use the timeline. A part whose timeline does not plan is reported while the other parts still show.
- **Timeline files:** they are filled in before regeneration.
  - `lt cad bracket.json` reads them relative to the assembly.
  - The app's CAD view opens several files at once: the assembly is the one with `parts`, and the others are its timelines, matched by file name. A missing file is named in the panel's alert.
- **Tests:**
  - `tests/cad-assembly/bracket.json` uses a plate and one post timeline three times, moved and turned about z and y.
  - The `occt-bridge` test checks each placed body's volume and bounding box against the hand-worked placement.
  - There is an `lt cad` test and two e2e tests: placement in Chromium with the web module, and the missing-file alert.

**CAD assemblies, part 2: joints and the 3D bench**:
- **Joints:** an assembly's `joints` are 3D bench joints (`physics::JointDef`: kind, limits, `servo`, `motor`, `damping`…). Their `anchor` (mm) and `axis` are in assembly space. `Assembly::check` requires `a` and `b` to name parts; the physics checks the rest when the bench is built.
- **Part fields:** a part can set `fixed` and `density_kg_m3`; the default density is PLA, 1240 kg/m³.
- **`mech` output:** when an assembly regenerates without errors, `regen_view` adds `mech`, the assembly as a project's 3D bench section.
  - There is one body per part. Its parts' meshes are moved into the bench frame: CAD (x, y, z) in mm becomes (x, z, −y) / 1000 in m with y up, the same mapping the CAD view draws with.
  - Each body is centred on its bounding box, with mass = volume × density.
  - Joints are moved into the same frame.
- **Mesh shape:** the physics has a new `Shape::Mesh {positions, indices}` (m, around the body's centre).
  - The bench shows the mesh itself; Rapier collides with its convex hull and takes inertia from it through the collider's mass.
  - `inertia_about`, used by gear trains, counts a mesh as its bounding box.
  - The physics rejects positions that do not come in threes, an index out of range, and a flat mesh (zero size on an axis).
- **Using it:**
  - `lt cad hinge.json --mech bench.json` writes the section.
  - The CAD view's "Send to 3D bench" sets it as the project's bench through the undoable `setMech` command.
- **Tests:**
  - `tests/cad-assembly/hinge.json` is a fixed plate and a lid plate on a hinge along x. The test checks the lid's mass (12 cm³ of PLA), its centre and the hinge in the bench frame.
  - On the bench, the lid swings down with its centre held 20.5 mm from the hinge line.
  - There is also a physics test (a mesh cube resting on the floor at its half height), an `lt cad --mech` test, and an e2e test (send to bench, then undo).

Deviations:
- **No mates:** joints and placement are given; no mates are solved kinematically (§6.4).
- **Convex hulls:** a concave part collides as its hull, so a U-shaped part is solid.
- **Jointed parts pass through each other:** the physics turns off contacts between jointed bodies, so the hinge's lid swings through the base.
- **Meshes in the project:** they are stored in `project.json` at the CAD view's deflection (0.1 mm), so a filleted part adds thousands of numbers.
- **Joints need anchors in mm:** a joint keeps the bench's fields; only `anchor` and `axis` change frame, and `limits_mm` is already in mm.
- **No export:** `lt cad` refuses `--step`, `--stl` and `--dxf` on an assembly; that needs a placed-shape op in the executor.
- **Interleaved timelines:** two different timelines run alternately through one executor, so each regeneration of an assembly re-runs every distinct timeline from its first op.
- **Imports:** STEP imports inside a part's timeline resolve against the assembly's folder.
- Checks: an e2e test covers the web message and checks that the circuit's edit toolbar is hidden in the CAD view. The desktop panel was checked by screenshot with mocked Tauri IPC and real meshes from `lt cad`. The desktop app starts under Xvfb with the command registered.

Deviations:
- View only: no feature tree, no editing, no picking of edges for references.
- The timeline is a file outside the project: imports resolve against the app's working directory, and nothing is saved with the project.
- Each open regenerates from scratch (no shape cache yet; see the shape cache below).

**Shape cache** done (`occt-bridge`):
- After each op, `Executor::run` keeps the op, its outcome and a snapshot of the executor's state (profiles, bodies, pattern tools). The snapshot holds handle copies that share OCCT geometry; no geometry is copied.
- The next run compares its ops with the kept ones from the start. It restores the state after the last equal op and runs from the first different one, so callers always send the whole program. Errors of reused ops come back as before. For an `import`, the comparison also includes the file's size and modification time, so editing the STEP file reruns the import.
- An op is equal when its numbers are: an edit that moves nothing (a parameter set to the same value) reruns nothing, and any change upstream reruns everything after it.
- The desktop app keeps one executor in Tauri state behind a mutex, so reopening a timeline after an edit reruns only from the changed feature. `lt cad` is one-shot and starts empty.
- Test: change only the last op (one rerun), then the first sketch (no reuse). A failing op's error comes back unchanged when it is reused. Rewriting an imported file reruns the import, and the volumes match a fresh executor.

Deviations:
- The key is the op's position and content, not `(feature_id, input_hash)`. A feature inserted early reruns everything after it, even ops whose inputs did not change.
- One snapshot per op: cheap in handles, but memory grows with ops × bodies. `shortcut:` comment in `run`.
- The 2 s regeneration budget is not measured yet; the test models regenerate in milliseconds.

**CAD reference corpus** done (`tests/cad-corpus`, M1b criterion "edit early feature → no lost references"):
- `scripts/gen-cad-corpus.py` writes 30 timelines and `expected.json`. Each part's volume is computed by hand: boxes, holes, revolves, (r² − πr²/4)·L per fillet and d²/2·L per chamfer. The script also writes one edit of an early feature and the volume after it.
- Each part has parameters. The first sketch's sizes are `distance`/`radius` constraints bound to them through `dims`, and so is the first extrude's distance or a revolve's angle. An edit changes one of these parameters, which moves or resizes what later features build on.
- The parts cover:
  - plain, symmetric and negative extrudes;
  - through and blind holes, holes in a linear row and on a circle;
  - pockets and bosses on a datum plane;
  - full, quarter and parametric-angle revolves, and a revolved groove cut;
  - mirrored bosses and holes;
  - fused disjoint and overlapping bodies, and a body cut by another;
  - parameter expressions, and an island in a hole;
  - fillets on one and four vertical edges and on a top edge, chamfers on top, bottom and vertical edges, a fillet after a hole, a fillet on a cap edge split by a slot, and a fillet beside a chamfer.
- `occt-bridge/tests/corpus.rs` regenerates every part against its volume (1e-6 relative). It then applies the edit and regenerates twice, on the same executor (through the shape cache) and on a fresh one. Both must finish with no error, so no reference is lost, and match the edited volume.
- The corpus lives in `tests/`, not `examples/`: the web build and the determinism check treat every `examples/*` folder as a circuit project.
- Writing it found a `cad-kernel` bug. Inside `Feature`'s flattened kind, serde no longer read the JSON keys of a sketch's `dims` as numbers, so a timeline with dims did not load from JSON. The keys are now parsed as text, and the round-trip test covers dims.

Deviations:
- Edits change sizes, not topology: no edit adds or removes a sketch curve, which would renumber curves and shift `lateral`/`cap_edge` references. That needs stable curve ids in sketches.
- The fillets have closed-form volumes only on straight edges that meet nothing else filleted: no corner blends.
- Native only until the web executor exists; the corpus is ready for the native-vs-web comparison.
- Nothing checks that the committed files match the generator's output.

**Wires on the circuit canvas** done:
- Wires are drawn as 3.5-unit ribbons with an outline in the canvas colour, instead of 1 px lines. A dot marks every wired pin, and a bigger one marks a pin where several wires meet.
- Colour comes from the net unless the user picks one: grey for ground, red for supply, and the theme's other colours for signal nets. Hovering a wire or pin haloes its whole net and dims the others.
- A wire's first leg leaves its pin the way the pin faces (vertically from top and bottom headers), so wires from one header fan out instead of overlapping.
- Clicking a wire selects it, outside part bodies: inside a part the part wins, so buttons stay pressable. Del deletes it.
- The selected wire shows handles. Drag an end onto another pin to reconnect it. Drag a leg's midpoint, or press anywhere on any wire and drag, to add a bend there (snapped to a 5-unit grid); double-clicking a wire adds one where it was clicked. The new bend goes into the leg nearest the click, so the route keeps its order. Every corner of the drawn route is a bend, the automatic right-angle elbows included: drag it to move it (it snaps level with its neighbours, else to the grid); double-click it to remove it, and its neighbours are joined by one straight segment, slanted if need be.
- The first edit of a wire's corners turns its whole drawn route into `points` with `free` set, so it looks the same and from then on its points are joined by straight segments. A wire without `free` keeps automatic elbows between its points, so projects saved earlier draw as before. "Straighten" clears both.
- The inspector shows the wire's net and pins, colour swatches plus a custom colour, and "Straighten".
- Every edit is one undoable `updateWire` command. `Wire` gains optional `points` (bend points), `free` and `color`; none is written when empty or false, so older projects save unchanged.

Deviations: nets for colouring are computed from wires only, so pins a part ties together internally are separate nets on the canvas; a wire whose whole route lies over part bodies (e.g. between two pins of one board) cannot be clicked yet.

**Multimeter** done: part `core/multimeter` (builtin `multimeter`, pack `core` 1.22.0, 152 parts) is wired to pins like any part, instead of being a probe in the Analysis tab. It has three jacks, as a bench meter does:
- V–COM is the voltmeter input, `r_in` = 10 MΩ.
- A–COM is the current shunt, `r_shunt` = 0.1 Ω. It is always in the circuit, so it must go in series; across a supply it is a near short and the supply's own checks flag it.
- `mode` selects the reading: 0 = DC volts (V − COM), 1 = DC amps (the shunt current A → COM). The inspector's "Measure (live)" selector changes it during a run, as a live value (the saved `mode` is the start mode).
- The reading goes into `RunReport.displays` as a one-row text display with 4 significant digits and an SI prefix ("2.500 mA", "4.200 µA"). It is drawn on the meter's screen on the canvas and in the inspector.

Deviations: DC only, averaged like the operating point (no AC/RMS, no min/max hold); no ohms, diode or continuity mode; no fuse or range limits on the A jack.

**SVG part artwork** started (lifts "`visual` names a Canvas2D layout"): a part may name `visual.svg`, a file in the pack's `svg/` folder. The canvas reads the part's size from the viewBox, its pins from `pin-<id>` elements and its LED glows from `led`/`led-<suffix>` elements. It fills `{token}` colours from the active theme, so dark themes restyle parts too, and rasterizes the result in place of the Canvas2D layout. `lt pack validate` checks that the file exists and names every pin. Style rules and the token list: [PART_STYLE.md](PART_STYLE.md). Pack `core` 1.23.0 draws the UNO-compatible board, every resistor and every LED this way; pin positions are unchanged. Since 1.25.0 the artwork has no drop shadow: it covered the breadboard holes under a part and stayed on the wrong side of turned or mirrored parts. Pack 1.26.0 draws every other part without a live screen the same way (boards, modules, packages, axial parts, switches, pot, battery, RGB LED, 7-segment), generated by `scripts/gen-part-art.py`. Live values reach the artwork through tokens (`{p-<param>}`, `{mpn}`, `{on}`/`{off}`, `{knob}`), and a glow anchor may set its colour with `data-glow`. Pins and sizes are unchanged (checked against the Canvas2D layouts); the RGB LED, 7-segment, battery and ESP32 keep their off-pitch pins. Pack 1.27.0 checks the drawings against the real parts and moves pins where the old layout was wrong: the ESP32 DevKit has its real top-view pin order on the 16-unit pitch (rows 0.9" apart); the Nano's D12…D1 row runs in the real order; the 7-segment digit has its ten pins 0.1"/0.6" apart, with COM in both rows; the RGB LED is on the 16-unit pitch; the MCP3008 and 74HC595 are DIP-16 packages that straddle the breadboard trench; the L298N has its motor and power terminals and the ENA IN1…IN4 ENB header; the relay module has COM/NO/NC on its terminal block. A part may now have pins its builtin model does not name when `buses` join them to the model's pins: the tactile buttons have four legs (1/1b, 2/2b) and the 7-segment a second COM. Saved projects keep their wires, which follow the moved pins. Header pins a model does not use (EN, RST, the second GND) are drawn but take no wire. Other variants now look like their real part: glass and DO-41 diodes, 12 mm button, rotary pot, toggle switch, microswitch, battery holders, 9 V, coin and LiPo cells, DHT11/DHT22. USB and barrel jacks stick out past the board edge, and the LED's anode leg is bent. Pack 1.28.0 draws the rest from SVG: the parts with a live screen (OLED, LCD, TM1637, MAX7219, multimeter, servo, stepper, motor, buzzer) mark the window with `<rect id="screen">`, and the app paints the Canvas2D layout's screen there. The keypad is a 4×4 membrane with its ribbon along the bottom, as on the real part (its pins moved from the top), and the pressed key lights up through `{p-key=<n>}`. The battery's + pin moved to x 70, four breadboard steps from −. Pack 1.29.0 gives the bench power supply its own front panel (set voltage and current limit from `{p-v}` and `{p-i_lim}`, binding posts − and + two steps apart) in place of the battery layout it borrowed. Since 1.30.0, while a run is going, its displays show the measured output voltage and current (`RunReport.displays`, like the multimeter), so constant-current mode shows the real, lower voltage; before the run they show the set-points. Since 1.31.0 the tactile buttons' legs are tabs that leave the body on its top and bottom edges and point outward, as on the real part, so the drawing shows which legs are one strip inside (1/1b and 2/2b, top to bottom); pins are unchanged. In 1.32.0 the LED and RGB LED highlights sit inside the lens instead of crossing its outline. Artwork is rasterized at 3 texture pixels per unit, and at 6 once the view is zoomed past 3 screen pixels per unit (redrawn off screen when the zoom settles, one part per frame, then swapped in a single frame, so the parts keep their current sharpness until the sharper textures are ready; textures capped at 4096 px). An e2e test (`web/e2e/part-art.spec.ts`) checks that every SVG part has the size, pins, glows and screen of its Canvas2D fallback. Text labels and live screens stay readable on mirrored or upside-down parts (`uprightText` in `web/src/svgParts.ts`; quarter turns stay sideways). The parts palette shows each part's artwork as a thumbnail, and a larger card with its pin count and categories on hover or keyboard focus (`thumbOf` in `web/src/parts.ts`, redrawn when the theme changes). A selected part gets a rounded frame with corner handles in the selection colour; a diagnostic colours the same frame. Project components may carry inline SVG artwork in `visual.art` (checked like pack artwork: every pin needs an `id="pin-<id>"`; pack parts must use `svg` files); without it they keep the generic box. The `user-component` example draws its blinker that way.

**Canvas editing tools and breadboards** done. The parts panel and the inspector fold away with the tabs at the canvas edges; the choice is remembered. A toolbar on the canvas copies, cuts, pastes, deletes, turns and mirrors the selection (Ctrl+C/X/V, Del, R, F). Shift+click toggles a part in the selection, and Shift+drag on empty bench draws a selection rectangle. Dragging any selected part moves them all in one undoable step.
- **Turn and mirror:** `Part` has `rot` (clockwise quarter turns, 0/90/180/270) and `flip` (left–right before the turn), both drawing only. `MovePart` takes optional `rot`/`flip`, so a move, turn and mirror are one undoable command. A turn keeps the part's centre; a mirror keeps its box.
- **Breadboards:** pack `core` 1.24.0 (155 parts) adds `core/breadboard-mini` (170 holes), `-half` (400) and `-full` (830). A part definition may declare `buses`, groups of pins joined inside the part (a breadboard's five-hole strips and its rails). The netlist joins them like wires, and builtin model `breadboard` stamps no elements. The parts and their artwork are generated by `scripts/gen-breadboards.py`. Holes sit on the 16-unit pitch (0.1"), so the leads of resistors, LEDs, axial and TO-92/TO-220 parts, buttons, switches, pots and module headers were moved onto that pitch. This moves the ends of existing wires by a few units.
- **Insertion:** geometry stays on the canvas side (`web/src/breadboard.ts`). When parts are added, moved, turned or pasted, they shift together so that the pin nearest a hole (within 8 units) sits in it. Every pin on a hole becomes a hidden wire with `contact: true`, added or removed in the same command. The core treats it as any wire, so the CLI runs saved projects unchanged. The canvas does not draw contact wires and does not pick them. Moving a breadboard carries the parts seated in it, and the inspector lists a part's seated holes.
- Deviations: turning or mirroring a breadboard does not carry its parts (they lose their contacts); mirrored artwork mirrors its labels too; there is no drag preview of the snap; copies keep the wires between copied parts but not their links to the rest of the circuit.
