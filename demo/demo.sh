#!/usr/bin/env bash
# Demo script for subkit — run from the repo root, no network needed.
# Checks the sample file (3 errors, 3 warnings), fixes it from the
# spec, and checks the fixed file again.
set -e
cd "$(dirname "$0")/.."
# Resolve the binary to an absolute path BEFORE cd-ing to the temp dir.
if [ -n "${SUBKIT_BIN:-}" ]; then
  BIN="$SUBKIT_BIN"
else
  BIN="$(pwd)/target/release/subkit"
fi
if [ ! -x "$BIN" ]; then
  echo "building release binary first (one time, ~1 min)..."
  cargo build --release --quiet
fi
WORK="$(mktemp -d)"
cp examples/sample.srt "$WORK/sample.srt"
cp examples/fix.json "$WORK/fix.json"
cd "$WORK"
echo "== subkit — subtitle timing & QC =="
echo
echo "\$ subkit check sample.srt"
"$BIN" check sample.srt || true
echo
echo "\$ subkit fix fix.json"
"$BIN" fix fix.json
echo
echo "\$ subkit check fixed.srt"
"$BIN" check fixed.srt || true
echo
echo "\$ subkit convert sample.srt -o sample.vtt --format vtt"
"$BIN" convert sample.srt -o sample.vtt --format vtt
echo
echo "\$ subkit benchmark"
"$BIN" benchmark
echo
echo "Demo done — fixed.srt and sample.vtt are in $WORK."
