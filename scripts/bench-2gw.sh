#!/bin/bash
# Benchmark script: profiles the public 2GW readonly viewer loading path.
# Usage: ./scripts/bench-2gw.sh [--build]
#
# RT-ARCH-051: this harness fails closed. It exits nonzero when the build
# fails, the server exits or never becomes ready, any request times out or
# hits a transport error, or any phase returns a non-2xx HTTP status. A
# successful run prints a provenance block binding the result to the exact
# source revision, working-tree diff, input, and executable digests, and
# retains a computwin.scale-result/v1 record (scripts/scale_profile.py) with
# every raw sample plus machine and toolchain identity at RESULT_FILE. A
# failed run removes any earlier RESULT_FILE and writes none.
#
# Environment:
#   INPUT            viewer input (default: the reference 2GW Verilog project)
#   OUTDIR           viewer output directory
#   PORT             viewer port (default 3099)
#   COMPUTWIN_BIN     prebuilt executable; disables the implicit cargo build
#   READY_TIMEOUT_S  readiness deadline in seconds (default 600)
#   REQUEST_TIMEOUT_S per-request deadline in seconds (default 600)
#   RESULT_FILE      retained result record (default: $OUTDIR.result.json)
set -euo pipefail

PORT="${PORT:-3099}"
INPUT="${INPUT:-tests/fixtures/verilog/hyperscale-2gw/design.json}"
OUTDIR="${OUTDIR:-/tmp/computwin-2gw-view}"
LOG="${LOG:-/tmp/computwin-viewer-stderr.log}"
READY_TIMEOUT_S="${READY_TIMEOUT_S:-600}"
REQUEST_TIMEOUT_S="${REQUEST_TIMEOUT_S:-600}"
RESULT_FILE="${RESULT_FILE:-$OUTDIR.result.json}"
SCALE_PROFILE="$(cd "$(dirname "$0")" && pwd)/scale_profile.py"
STARTED_AT="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
SAMPLES=()
rm -f "$RESULT_FILE"

fail() {
  echo "bench-2gw: FAIL: $*" >&2
  exit 1
}

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  else
    shasum -a 256 "$1" | awk '{print $1}'
  fi
}

[[ -f "$INPUT" ]] || fail "input '$INPUT' does not exist"

if [[ -n "${COMPUTWIN_BIN:-}" ]]; then
  BIN="$COMPUTWIN_BIN"
  [[ "${1:-}" != "--build" ]] || fail "--build cannot be combined with COMPUTWIN_BIN"
else
  BIN=target/release/computwin
  if [[ "${1:-}" == "--build" || ! -x "$BIN" ]]; then
    echo "=== Building release ==="
    cargo build --locked -p fabric-cli --release || fail "release build failed"
  fi
fi
[[ -x "$BIN" ]] || fail "executable '$BIN' is missing"

rm -rf "$OUTDIR"

echo "=== Starting readonly viewer (port $PORT) ==="
echo "    input: $INPUT"
: > "$LOG"
"$BIN" view "$INPUT" --no-open --port "$PORT" --output-dir "$OUTDIR" >"$LOG" 2>&1 &
SERVER_PID=$!

cleanup() {
  kill "$SERVER_PID" 2>/dev/null || true
  wait "$SERVER_PID" 2>/dev/null || true
}
trap cleanup EXIT

echo "=== Waiting for server readiness ==="
READY=0
DEADLINE=$(( $(date +%s) + READY_TIMEOUT_S ))
while (( $(date +%s) < DEADLINE )); do
  if ! kill -0 "$SERVER_PID" 2>/dev/null; then
    cat "$LOG" >&2
    fail "server exited before readiness"
  fi
  if curl -sf --max-time 5 "http://localhost:$PORT/healthz" >/dev/null 2>&1; then
    READY=1
    break
  fi
  sleep 0.5
done
if [[ "$READY" != "1" ]]; then
  cat "$LOG" >&2
  fail "server did not become ready within ${READY_TIMEOUT_S}s"
fi

now_ms() {
  python3 -c 'import time; print(int(time.time() * 1000))'
}

# fetch_phase <label> <path>: requires a completed transfer and a 2xx status.
fetch_phase() {
  local label="$1" path="$2" result status bytes start end
  start=$(now_ms)
  if ! result=$(curl -sS --compressed -o /dev/null -w "%{http_code} %{size_download}" \
    --max-time "$REQUEST_TIMEOUT_S" "http://localhost:$PORT$path"); then
    fail "$label request failed (transport error or timeout)"
  fi
  end=$(now_ms)
  status="${result%% *}"
  bytes="${result##* }"
  [[ "$status" =~ ^2[0-9][0-9]$ ]] || fail "$label returned HTTP $status"
  echo "  $label: $status | $bytes bytes | $(( end - start ))ms"
  SAMPLES+=(--sample "$label:$(( end - start )):$status:$bytes")
}

echo ""
echo "=== Phase 1: Layout ==="
fetch_phase Layout /api/layout

echo ""
echo "=== Phase 2: Fabric Base (racks/panels/devices only) ==="
fetch_phase Base /api/fabric/base

echo ""
echo "=== Phase 3: Fabric Cables (connectors + cables) ==="
fetch_phase Cables /api/fabric/cables

kill -0 "$SERVER_PID" 2>/dev/null || fail "server exited during measurement"

echo ""
echo "=========================================="
echo "  PROVENANCE"
echo "=========================================="
echo "  source_revision: $(git rev-parse HEAD 2>/dev/null || echo unavailable)"
if git rev-parse HEAD >/dev/null 2>&1; then
  echo "  worktree_diff_sha256: $(git diff HEAD --binary | { sha256sum 2>/dev/null || shasum -a 256; } | awk '{print $1}')"
fi
echo "  input: $INPUT"
echo "  input_sha256: $(sha256_of "$INPUT")"
echo "  executable: $BIN"
echo "  executable_sha256: $(sha256_of "$BIN")"
python3 "$SCALE_PROFILE" --record-harness bench-2gw --out "$RESULT_FILE.tmp" \
  --input "$INPUT" --executable "$BIN" --started-at "$STARTED_AT" "${SAMPLES[@]}" \
  || fail "result record could not bind its provenance"
mv "$RESULT_FILE.tmp" "$RESULT_FILE"
echo "  result: $RESULT_FILE"
echo "=========================================="
echo "  VIEWER SERVER LOG"
echo "=========================================="
grep 'INFO\|WARN\|ERROR' "$LOG" | sed 's/\x1b\[[0-9;]*m//g' | head -40 || true
echo "=========================================="
echo "bench-2gw: PASS"
