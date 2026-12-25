#!/usr/bin/env bash
# Installs OpenCascade for the CAD executor (crates/occt-bridge) on Ubuntu 24.04.
# Ubuntu's 7.6.3 packages leave out NCollection_AliasedArray.hxx, which
# Poly_Triangulation.hxx needs; fetch it from the same OCCT tag into target/.
set -euo pipefail
cd "$(dirname "$0")/.."
sudo apt-get install -y -q libocct-modeling-algorithms-dev libocct-modeling-data-dev libocct-foundation-dev libocct-data-exchange-dev
if [ ! -e /usr/include/opencascade/NCollection_AliasedArray.hxx ]; then
  mkdir -p target/occt-compat
  f=target/occt-compat/NCollection_AliasedArray.hxx
  curl -fsSL https://raw.githubusercontent.com/Open-Cascade-SAS/OCCT/V7_6_3/src/NCollection/NCollection_AliasedArray.hxx -o "$f"
  echo "f3a4f8ec0cb0292ad8538fb5714fdf90149a989fb47e14383a1205a0c4889d59  $f" | sha256sum -c -
fi
