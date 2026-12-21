#!/usr/bin/env bash
# Clean-build time and stripped binary size of the scratch crate per engine (RT-ARCH-815).
#   embed-cost.sh OUT_JSON
# Dependencies are fetched first so the timed build excludes the download. Each build gets its own
# target directory and `--jobs` equal to the CPUs, so the numbers are comparable.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
out="${1:?output json}"
work="${EMBED_WORK:-/tmp/embed-cost-work}"
mkdir -p "$work"
cd "$here/embed"
cargo fetch --quiet
rows=()
for feature in baseline sqlite duckdb; do
  export CARGO_TARGET_DIR="$work/target-$feature"
  rm -rf "$CARGO_TARGET_DIR"
  args=(--release --quiet)
  [[ $feature == baseline ]] || args+=(--features "$feature")
  start=$(date +%s.%N)
  cargo build "${args[@]}"
  end=$(date +%s.%N)
  size=$(stat -c %s "$CARGO_TARGET_DIR/release/embed-cost" 2>/dev/null || stat -f %z "$CARGO_TARGET_DIR/release/embed-cost")
  "$CARGO_TARGET_DIR/release/embed-cost"
  rows+=("{\"feature\":\"$feature\",\"build_seconds\":$(python3 -c "print(round($end - $start, 1))"),\"binary_bytes\":$size}")
done
printf '[%s]\n' "$(IFS=,; echo "${rows[*]}")" >"$out"
cat "$out"
