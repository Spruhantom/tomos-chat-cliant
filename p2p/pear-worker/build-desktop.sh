#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
WORKER="$ROOT/p2p/pear-worker"
OUT="$WORKER/dist"
command -v node >/dev/null || { echo "Node.js 22+ is required." >&2; exit 1; }
command -v npm >/dev/null || { echo "npm is required." >&2; exit 1; }

mkdir -p "$OUT"
cd "$WORKER"
npm install --no-audit --no-fund
npx --no-install bare-pack --out "$OUT/pear-worker.bundle" index.js
test -s "$OUT/pear-worker.bundle"
echo "Built host-native Pear worker bundle: $OUT/pear-worker.bundle"
