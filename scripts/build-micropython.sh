#!/usr/bin/env bash
# Builds the MicroPython fast-mode firmware (toolchain/micropython/micropython.wasm, not in git):
# MicroPython (MIT) + toolchain/micropython, wasm32 with wasi-libc (no WASI imports used),
# then Binaryen: --spill-pointers (GC roots) and --asyncify (setjmp/longjmp, see lt_sjlj.c).
# Needs: clang + wasm-ld, wasi-libc sysroot, libclang-rt wasm32 builtins, Node (for Binaryen), python3, make.
set -euo pipefail
cd "$(dirname "$0")/.."
MP_REV=52a96d352d6e8ff8a50bca72203e54b404bf6bbe
OUT=$PWD/target/micropython
SRC=$OUT/src
SYSROOT=${WASI_SYSROOT:-/usr}
# --spill-pointers needs a recent Binaryen; the npm build is pinned and runs anywhere Node does.
WASM_OPT=${WASM_OPT:-npx -y --package=binaryen@132 wasm-opt}
# Source tarball of the pinned commit: avoids `git fetch <sha>`, which GitHub can refuse ("not our ref").
if [ "$(cat "$SRC/.lt-rev" 2>/dev/null || true)" != "$MP_REV" ]; then
  rm -rf "$SRC" && mkdir -p "$SRC"
  curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -o "$OUT/micropython.tar.gz" \
    "https://github.com/micropython/micropython/archive/$MP_REV.tar.gz"
  tar xzf "$OUT/micropython.tar.gz" -C "$SRC" --strip-components=1
  echo "$MP_REV" > "$SRC/.lt-rev"
fi
rm -rf "$OUT/gen" "$OUT/embed" # generated headers depend on mpconfigport.h
make -s -C toolchain/micropython -f embed.mk MICROPYTHON_TOP="$SRC" PACKAGE_DIR="$OUT/embed" BUILD="$OUT/gen" >/dev/null

PORT=$PWD/toolchain/micropython
CFLAGS=(--target=wasm32-wasi -isystem "$SYSROOT/include/wasm32-wasi" -O2 -std=c99 -DNDEBUG
  -I "$PORT/include" -I "$PORT" -I "$OUT/embed" -I "$OUT/embed/port" -Wno-unused-command-line-argument)
mkdir -p "$OUT/obj" && rm -f "$OUT"/obj/*.o
srcs=("$OUT"/embed/py/*.c "$PORT"/lt_port.c "$PORT"/lt_sjlj.c "$PORT"/lt_sp.S)
for f in "${srcs[@]}"; do
  echo "clang ${CFLAGS[*]} -c $f -o $OUT/obj/$(basename "$f").o"
done | xargs -P "$(nproc)" -I{} sh -c '{}'
BUILTINS=$(clang --target=wasm32-wasi -print-libgcc-file-name)
# shortcut: linking with wasm-ld directly, because clang runs (and strips names with) any wasm-opt in PATH.
wasm-ld --no-entry --gc-sections --export=lt_script --export=lt_script_cap -z stack-size=65536 --stack-first \
  -L "$SYSROOT/lib/wasm32-wasi" "$OUT"/obj/*.o -lc -lm "$BUILTINS" -o "$OUT/mp.linked.wasm"
$WASM_OPT "$OUT/mp.linked.wasm" --spill-pointers --asyncify \
  --pass-arg=asyncify-imports@hal.none --pass-arg=asyncify-removelist@lt_run \
  -O2 --strip-debug -o "$PORT/micropython.wasm"
echo "micropython.wasm: $(wc -c < "$PORT/micropython.wasm") bytes"
