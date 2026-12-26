#!/usr/bin/env bash
# Builds everything the static web app needs: sim-wasm bindings, precompiled example firmware
# and the MicroPython interpreter (run scripts/build-micropython.sh first).
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build -p sim-wasm --target wasm32-unknown-unknown --release
wasm-bindgen --target web --out-dir web/src/pkg target/wasm32-unknown-unknown/release/sim_wasm.wasm
cargo build -p lt-cli --release
out=web/public/examples
rm -rf "$out" && mkdir -p "$out"
names=()
for dir in examples/*/; do
  name=$(basename "$dir")
  mkdir -p "$out/$name"
  cp "$dir/project.json" "$out/$name/"
  for script in "$dir"firmware/*/main.py; do
    [ -e "$script" ] || continue
    cp "$script" "$out/$name/$(basename "$(dirname "$script")").py"
  done
  for hex in "$dir"firmware/*/firmware.hex; do
    [ -e "$hex" ] || continue
    cp "$hex" "$out/$name/$(basename "$(dirname "$hex")").hex"
  done
  for sketch in "$dir"firmware/*/sketch.ino; do
    [ -e "$sketch" ] || continue
    board=$(basename "$(dirname "$sketch")")
    cp "$sketch" "$out/$name/$board.ino"
    kind=$(node -p "require('./${dir}project.json').parts.find((p) => p.id === '$board').kind")
    target/release/lt build "$sketch" --board "$kind" -o "$out/$name/$board.wasm" >/dev/null
  done
  names+=("\"$name\"")
done
(IFS=,; echo "[${names[*]}]") > "$out/index.json"
# MicroPython interpreter for Python boards (scripts/build-micropython.sh).
cp toolchain/micropython/micropython.wasm web/public/micropython.wasm
# The web CAD module (scripts/build-cad-wasm.sh), when built: without it the CAD view
# says the web build cannot regenerate.
rm -rf web/public/cad
if [ -f target/cad-wasm/cad.wasm ]; then cp -r target/cad-wasm web/public/cad; fi
echo "web assets ready: $(cat "$out/index.json")"
