#!/usr/bin/env bash
# One benchmark case, end to end: build the model, export it, load both engines, run the suite.
#   run-case.sh NAME DESIGN_DIR [KEY=VALUE ...]       (RT-ARCH-815)
# DESIGN_DIR holds design.json (relative to the source tree, or absolute). KEY=VALUE pairs override
# population parameters only. Needs: target/release/computwin and the relational_export example
# already built in $TARGET (default $SRC_1/target), a Python with duckdb installed ($PY), and
# $OUT for results. Intermediate graph, CSV and databases are removed unless KEEP=1.
set -euo pipefail
name="$1"; design="$2"; shift 2
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
TARGET="${TARGET:-$root/target}"
PY="${PY:-python3}"
OUT="${OUT:-/tmp/relational-bench-out}"
SCRATCH="${SCRATCH:-/work/scratch}"
THREADS="${THREADS:-$(python3 -c '
import os
try:
    quota, period = open("/sys/fs/cgroup/cpu.max").read().split()
    print(max(1, int(int(quota) / int(period))))
except (OSError, ValueError):
    print(os.cpu_count())')}"
ENGINES="${ENGINES:-sqlite duckdb duckdb_idx}"
res="$OUT/$name"; work="$SCRATCH/$name"
rm -rf "$work"; mkdir -p "$res" "$work"
cd "$here"

[[ "$design" = /* ]] || design="$root/$design"
$PY -B mkdesign.py "$design" "$work/design" "$@"
manifest="$work/design/design.json"

echo "== $name: build ($*)"
$PY -B timed.py "$res/build.json" --extra "parameters=$*" -- \
  "$TARGET/release/computwin" build "$manifest" -o "$work/graph" 2> >(tee "$res/build.err" >&2) || {
  echo "== $name: build failed"; exit 0; }
$PY -B - "$res/build.json" "$work/graph" <<'EOF'
import json, os, sys
p, g = sys.argv[1:]
d = json.load(open(p))
d["graph_bytes"] = sum(os.path.getsize(os.path.join(a, f)) for a, _, fs in os.walk(g) for f in fs)
json.dump(d, open(p, "w"))
EOF

echo "== $name: export"
$PY -B timed.py "$res/export-wrapper.json" -- \
  "$TARGET/release/examples/relational_export" "$work/graph" "$work/csv" --threads "$THREADS" \
  --capture-bytes 68719476736
cp "$work/csv/export.json" "$res/export.json"
$PY -B - "$res/export.json" "$res/export-wrapper.json" <<'EOF'
import json, sys
e = json.load(open(sys.argv[1])); w = json.load(open(sys.argv[2]))
e["peak_bytes"] = w["peak_bytes"]
json.dump(e, open(sys.argv[1], "w"), indent=1)
EOF
rm -rf "$work/graph"

for engine in $ENGINES; do
  echo "== $name: load $engine"
  ext=duckdb; [[ $engine == sqlite ]] && ext=sqlite
  $PY -B load.py --engine "$engine" --csv "$work/csv" --db "$work/$engine.$ext" \
    --threads "$THREADS" >"$res/load_$engine.json"
done
[[ -z "${KEEP_CSV:-}" ]] && rm -rf "$work/csv"
for engine in $ENGINES; do
  echo "== $name: bench $engine"
  ext=duckdb; [[ $engine == sqlite ]] && ext=sqlite
  $PY -B bench.py --engine "$engine" --db "$work/$engine.$ext" --threads "$THREADS" \
    --out "$res/bench_$engine.json"
done
[[ -z "${KEEP:-}" ]] && rm -rf "$work"
echo "== $name: done"
