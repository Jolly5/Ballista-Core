#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$SCRIPT_DIR"

ARCH="$(uname -m)"
PLATFORM="linux-${ARCH}"
VERSION="$(python3 -c "import json; print(json.load(open('manifest.json'))['version'])")"

echo "[Ballista Core] Building release binary for ${PLATFORM}..."
cargo build --release

mkdir -p "bin/${PLATFORM}" dist assets
cp "target/release/ballista-core" "bin/${PLATFORM}/ballista-core"
chmod +x "bin/${PLATFORM}/ballista-core"

STAGE_DIR="$(mktemp -d)"
trap 'rm -rf "$STAGE_DIR"' EXIT
PKG_ROOT="${STAGE_DIR}/com_oparada_BallistaCore"
mkdir -p "${PKG_ROOT}/bin/${PLATFORM}" "${PKG_ROOT}/assets"

cp manifest.json LICENSE README.md "${PKG_ROOT}/"
cp "bin/${PLATFORM}/ballista-core" "${PKG_ROOT}/bin/${PLATFORM}/ballista-core"
if compgen -G "assets/*.png" > /dev/null || compgen -G "assets/*.svg" > /dev/null; then
  cp assets/*.png assets/*.svg "${PKG_ROOT}/assets/" 2>/dev/null || true
fi

OUT_ZIP="${SCRIPT_DIR}/dist/Ballista-Core-v${VERSION}-${PLATFORM}.zip"
rm -f "$OUT_ZIP"
(cd "$STAGE_DIR" && zip -qr "$OUT_ZIP" "com_oparada_BallistaCore")

echo "[Ballista Core] Built package: ${OUT_ZIP}"
