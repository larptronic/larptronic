#!/usr/bin/env bash
# Builds the web CAD module (crates/cad-wasm) against the Emscripten OCCT from
# scripts/build-occt-wasm.sh: target/cad-wasm/cad.{mjs,wasm}. Needs emsdk activated.
set -euo pipefail
cd "$(dirname "$0")/.."
OCCT=${OCCT:-$HOME/wasm-deps/occt-wasm}
OCCT_INCLUDE_DIR="$OCCT/include" OCCT_LIB_DIR="$OCCT/lib" LT_REQUIRE_OCCT=1 \
  cargo build -p cad-wasm --target wasm32-unknown-emscripten --release
out=target/cad-wasm
mkdir -p "$out"
rel=target/wasm32-unknown-emscripten/release
sed 's/cad_wasm\.wasm/cad.wasm/g' "$rel/cad-wasm.js" > "$out/cad.mjs"
cp "$rel/cad_wasm.wasm" "$out/cad.wasm"
ls -la "$out"
