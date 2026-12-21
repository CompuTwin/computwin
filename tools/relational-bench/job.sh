#!/usr/bin/env bash
# Runs inside a deploy/diag/run-k8s-job.sh pod (RT-ARCH-815): build the CLI and the exporter, then
# run the named cases from cases.txt. Results land in $OUT (copied back by the runner).
#
#   deploy/diag/run-k8s-job.sh --cpu 16 --memory 96Gi --node epyc --out /tmp/rt815 -- \
#     'bash $SRC_1/tools/relational-bench/job.sh 2gw-1hall 200mw'
#
# Cases whose build fails (the full 2GW does not build today) record the failure and the next case
# runs. EMBED=1 also measures the embedding cost of rusqlite and duckdb-rs.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
cd "$root"
mkdir -p "$OUT"
export TARGET="$root/target"
cargo build --release --locked -p fabric-cli
cargo build --release --locked -p fabric-dev-context --example relational_export
python3 -m venv /work/venv
/work/venv/bin/pip install --quiet -r "$here/requirements.txt"
export PY=/work/venv/bin/python OUT SCRATCH="${SCRATCH:-/work/scratch}"
python3 -c 'import sqlite3;print("sqlite", sqlite3.sqlite_version)'
$PY -c 'import duckdb;print("duckdb", duckdb.__version__)'
for want in "$@"; do
  line="$(grep -E "^$want[[:space:]]" "$here/cases.txt" || true)"
  [[ -n "$line" ]] || { echo "no case $want" >&2; continue; }
  read -r name design params <<<"$line"
  # shellcheck disable=SC2086
  "$here/run-case.sh" "$name" "$design" $params
done
if [[ "${EMBED:-0}" == 1 ]]; then
  EMBED_WORK=/work/embed "$here/embed-cost.sh" "$OUT/embed-cost.json"
fi
