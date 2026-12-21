#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

INPUT="${INPUT:-$ROOT/examples/designs/minimal-leaf-spine/design.v}"
OUTDIR="${OUTDIR:-/tmp/computwin-demo}"
GRAPH_PATH="${GRAPH_PATH:-$OUTDIR/example.graph}"

die() {
  printf 'error: %s\n' "$*" >&2
  exit 1
}

run() {
  printf '\n$'
  printf ' %q' "$@"
  printf '\n'
  "$@"
}

[[ -f "$INPUT" ]] || die "INPUT does not exist: $INPUT"

mkdir -p "$OUTDIR"
cd "$ROOT"

CLI=(cargo run -q -p fabric-cli --)

printf 'Input: %s\n' "$INPUT"
printf 'Output: %s\n' "$OUTDIR"

printf '\n== 1. Build graph and intermediate artifacts ==\n'
run "${CLI[@]}" build "$INPUT" --emit-intermediates -o "$GRAPH_PATH"

printf '\n== 2. Inspect graph ==\n'
run "${CLI[@]}" info "$GRAPH_PATH"
run "${CLI[@]}" inspect "$GRAPH_PATH"

printf '\n== 3. Check compute reachability ==\n'
run "${CLI[@]}" analyze "$GRAPH_PATH" --reachability

printf '\nGenerated artifacts:\n'
printf '  Graph:               %s\n' "$GRAPH_PATH"
printf '  System model:        %s\n' "$GRAPH_PATH/model.sqlite"
printf '  Integrity sidecar:   %s\n' "$GRAPH_PATH/trust/model.sqlite.json"
printf '  Elaboration evidence: %s\n' "$GRAPH_PATH/elaboration-evidence.json"

printf '\nReadonly viewer command:\n'
printf '  computwin view %q\n' "$INPUT"
