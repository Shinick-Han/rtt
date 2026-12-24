#!/usr/bin/env bash
# Build the static site: bash build.sh [outdir]
# PAGES_BUILD=1 ships only the gzipped wasm.
set -euo pipefail
cd "$(dirname "$0")"
out="${1:-dist}"

[ -f go.sum ] || go mod tidy

rm -rf "$out"
mkdir -p "$out"
GOOS=js GOARCH=wasm go build -trimpath -ldflags="-s -w" -o "$out/main.wasm" .
gzip -9 -c "$out/main.wasm" > "$out/main.wasm.gz"
if [ "${PAGES_BUILD:-}" = 1 ]; then
  rm "$out/main.wasm"
fi
cp "$(go env GOROOT)/lib/wasm/wasm_exec.js" "$out/"
cp web/* LICENSE-TAILCAT "$out/"
touch "$out/.nojekyll"
