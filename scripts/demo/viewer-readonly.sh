#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

INPUT="${INPUT:-$ROOT/examples/designs/minimal-leaf-spine/design.v}"
PORT="${PORT:-3001}"
OUTPUT_DIR="${OUTPUT_DIR:-}"

if [[ ! -f "$INPUT" ]]; then
  printf 'error: viewer input not found: %s\n' "$INPUT" >&2
  printf 'hint: set INPUT=<design.v|design.json>\n' >&2
  exit 1
fi

cd "$ROOT"

printf 'Read-only viewer source: %s\n' "$INPUT"
printf 'Launching the native Godot viewer with its loopback API on port %s.\n' "$PORT"

COMMAND=(cargo run -q -p fabric-cli -- view "$INPUT" --port "$PORT")
if [[ -n "$OUTPUT_DIR" ]]; then
  COMMAND+=(--output-dir "$OUTPUT_DIR")
fi

exec "${COMMAND[@]}"
