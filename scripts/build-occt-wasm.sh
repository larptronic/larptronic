#!/usr/bin/env bash
# Builds OCCT (static, the modelling and STEP toolkits only) with Emscripten for the web
# CAD executor. Same OCCT version as CI's native build, so native and web run the same
# kernel. Needs emsdk activated (emcmake on PATH). Output: $OUT/{include,lib}.
set -euo pipefail
VER=${OCCT_VER:-7_6_3}
WORK=${WORK:-$HOME/wasm-deps}
OUT=${OUT:-$WORK/occt-wasm}
mkdir -p "$WORK" && cd "$WORK"
if [ ! -d occt-src ]; then
  curl -fsSL -o occt.tar.gz "https://github.com/Open-Cascade-SAS/OCCT/archive/refs/tags/V$VER.tar.gz"
  # The build ships in the Pages app: pin the sources (V7_6_3; update with OCCT_VER).
  echo "${OCCT_SHA256:-3f95808e2c5060c5b5001770b5e42c7d9a849b23d925272bc70a5a2377413aa9}  occt.tar.gz" | sha256sum -c -
  mkdir occt-src && tar xzf occt.tar.gz -C occt-src --strip-components=1
fi
# Wasm exceptions: OCCT reports modelling failures as C++ exceptions the executor catches.
# OCC_CONVERT_SIGNALS (set by OCCT's CMake on Unix) wraps algorithms in setjmp inside try
# blocks, which this Emscripten compiles to a module wasm-opt rejects ("popping from empty
# stack"); there are no POSIX signals in wasm to convert anyway. CXX_FLAGS follow the
# definitions on the command line, so -U wins.
FLAGS="-O2 -fwasm-exceptions -UOCC_CONVERT_SIGNALS"
emcmake cmake -S occt-src -B occt-build -G "Unix Makefiles" \
  -DCMAKE_BUILD_TYPE=Release -DBUILD_LIBRARY_TYPE=Static -DINSTALL_DIR="$OUT" \
  -DCMAKE_C_FLAGS="$FLAGS" -DCMAKE_CXX_FLAGS="$FLAGS" \
  -DBUILD_MODULE_Draw=OFF -DBUILD_MODULE_Visualization=OFF \
  -DBUILD_MODULE_ApplicationFramework=OFF -DBUILD_MODULE_DataExchange=ON \
  -DUSE_FREETYPE=OFF -DUSE_TK=OFF -DUSE_XLIB=OFF -DUSE_OPENGL=OFF -DUSE_GLES2=OFF \
  -DUSE_RAPIDJSON=OFF -DUSE_DRACO=OFF -DUSE_TBB=OFF -DUSE_VTK=OFF -DUSE_FREEIMAGE=OFF \
  -DBUILD_DOC_Overview=OFF -DBUILD_SAMPLES_QT=OFF > "$WORK/occt-configure.log"
# The toolkits the executor links (crates/occt-bridge/build.rs) and what they need, from
# each toolkit's EXTERNLIB: static libraries do not pull their dependencies in.
TARGETS="TKernel TKMath TKG2d TKG3d TKGeomBase TKBRep TKGeomAlgo TKTopAlgo TKFillet TKBool
  TKPrim TKShHealing TKBO TKMesh TKXSBase TKSTEPBase TKSTEPAttr TKSTEP209 TKSTEP"
cmake --build occt-build -j"$(nproc)" --target $TARGETS
mkdir -p "$OUT/lib" "$OUT/include"
find occt-build -name 'libTK*.a' -exec cp {} "$OUT/lib/" \;
# The headers themselves: CMake's include folder only holds one-line forwards to them.
find occt-src/src -type f \( -name '*.hxx' -o -name '*.lxx' -o -name '*.gxx' -o -name '*.h' \) \
  -exec cp {} "$OUT/include/" \;
du -sh "$OUT/lib"
