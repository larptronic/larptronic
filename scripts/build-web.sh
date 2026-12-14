#!/usr/bin/env bash
# Builds everything the static web app needs: sim-wasm bindings and precompiled example firmware.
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
  for sketch in "$dir"firmware/*/sketch.ino; do
    [ -e "$sketch" ] || continue
    board=$(basename "$(dirname "$sketch")")
    cp "$sketch" "$out/$name/$board.ino"
    target/release/lt build "$sketch" -o "$out/$name/$board.wasm" >/dev/null
  done
  names+=("\"$name\"")
done
(IFS=,; echo "[${names[*]}]") > "$out/index.json"
echo "web assets ready: $(cat "$out/index.json")"
