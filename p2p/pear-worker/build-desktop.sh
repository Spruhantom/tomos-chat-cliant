#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
WORKER="$ROOT/p2p/pear-worker"
OUT="$WORKER/dist"
HOSTS=(--host linux-x64 --host linux-arm64 --host win32-x64)

command -v node >/dev/null || { echo "Node.js 22+ is required." >&2; exit 1; }
command -v npm >/dev/null || { echo "npm is required." >&2; exit 1; }

mkdir -p "$OUT"
cd "$WORKER"
npm install --no-audit --no-fund

# The C host loads the same bundle on Linux and Windows. Native addons are
# linked separately for each target platform and shipped beside the runtime.
npx --no-install bare-pack "${HOSTS[@]}" --linked \
  --out "$OUT/pear-worker.bundle" index.js

npx --no-install bare-link "${HOSTS[@]}" \
  --out "$OUT/addons" index.js

test -s "$OUT/pear-worker.bundle"
test -d "$OUT/addons"
find "$OUT/addons" -type f -print -quit | grep -q .
echo "Built Pear worker bundle and linked Linux/Windows addon sets in $OUT"
echo "Package a compatible Bare Kit 3.x runtime with the matching addon set for each target."
