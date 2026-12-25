# larptronic

Client-side electronics + mechanics simulation workbench (desktop via Tauri, web via GitHub Pages).
Architecture and roadmap: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Status

M0 done, M1a in progress (see "Implementation status" in the architecture document).

## Develop

Requirements: Rust (stable, `wasm32-unknown-unknown` target), clang + lld (wasm32 support),
`wasm-bindgen-cli` 0.2.130, Node 22 + pnpm.

```bash
cargo test --workspace
```

```bash
cargo run -p lt-cli --bin lt -- run examples/button --for 2s
```

```bash
./scripts/build-web.sh && cd web && pnpm install && pnpm dev
```

Parts live in `packs/core/` (`pack.json` + `parts/*.json`, schema v1, ARCHITECTURE.md §8.2).
After editing a pack, validate it; after changing the schema types, regenerate the JSON Schema:

```bash
cargo run -p lt-cli --bin lt -- pack validate packs/core
```

```bash
cargo run -p lt-cli --bin lt -- pack schema > packs/part.schema.json
```

Desktop app (needs the Tauri Linux libraries on Linux, see `.github/workflows/release.yml`):

```bash
TAURI_APP_PATH=$PWD/src-tauri pnpm --dir web tauri dev
```

Installers (in `target/release/bundle/`):

```bash
TAURI_APP_PATH=$PWD/src-tauri pnpm --dir web tauri build
```

Tauri runs `beforeDevCommand`/`beforeBuildCommand` in the frontend directory (`web/`, the one with
`package.json`), wherever the CLI is started from, so they are plain `pnpm dev`/`pnpm build`.

The desktop "Build & run" button compiles sketches with the system `clang++` (wasm32 target + `lld`);
set `LT_CLANG` to use another compiler. Downloading the toolchain on demand comes later (ADR-014).
On the web the same button downloads clang/lld compiled to WebAssembly once (~27 MB) and compiles in a worker.

Projects: desktop saves to a folder; the web build saves in browser storage (OPFS) and exports/imports
`.ltp` files (a zip of the project folder). Browser storage can be cleared: export what you want to keep.

MicroPython firmware for the ESP32 board (needs `wasi-libc`, `libclang-rt-18-dev-wasm32`, Node;
required before `scripts/build-web.sh` and the tests):

```bash
./scripts/build-micropython.sh   # -> toolchain/micropython/micropython.wasm
```

Example projects live in `examples/<name>/` (`project.json`, `firmware/<board>/sketch.ino` or
`main.py`, optional `stimuli/default.json`). Stimuli are `press`/`release`, `set` (live
parameters) and `serial` (text typed into a board's serial monitor), each at a `t_ms`.
