#!/usr/bin/env bash
#
# Benchmark the fabric pipeline at multiple scales.
# Measures Verilog build, saved SQLite size, and the first scoped viewer response.
#
# RT-ARCH-051: fails closed. Any build failure, viewer crash, or viewer
# readiness timeout is reported in the table and makes the script exit 1.
# COMPUTWIN_BIN selects a prebuilt executable; HALL_SCALES overrides the
# measured hall counts (default "1 4 16 64"). A passing run retains a
# computwin.scale-result/v1 record (scripts/scale_profile.py) with every raw
# sample, the generated inputs' digests, and machine, toolchain, source and
# executable identity at RESULT_FILE; a failing run removes it.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CLI="${COMPUTWIN_BIN:-$ROOT/target/release/computwin}"
HALL_SCALES="${HALL_SCALES:-1 4 16 64}"
VIEWER_READY_POLLS="${VIEWER_READY_POLLS:-240}"
REQUEST_TIMEOUT_S="${REQUEST_TIMEOUT_S:-600}"
FAILED=0
RESULT_FILE="${RESULT_FILE:-$ROOT/target/benchmark_scale.result.json}"
STARTED_AT="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
RECORD_ARGS=()
# Generated inputs are retained beside the result so their digests stay checkable.
RESULT_INPUTS="${RESULT_FILE%.json}.inputs"
rm -rf "$RESULT_FILE" "$RESULT_INPUTS"
SCRATCH="$(mktemp -d)"
VPID=""
# Stop only the viewer this script started, never unrelated racktwin processes.
trap 'if [ -n "$VPID" ]; then kill -9 "$VPID" 2>/dev/null || true; fi; rm -rf "$SCRATCH"' EXIT

if [ ! -x "$CLI" ]; then
    echo "Building release binary..."
    cargo build -p fabric-cli --release 2>&1 | tail -1
fi

printf "\n%-20s %8s %10s %10s %10s %10s %10s\n" \
    "SCALE" "HALLS" "GPU_RACKS" "GPUs" "BUILD(s)" "DB_SIZE" "VIEWER(s)"
printf "%-20s %8s %10s %10s %10s %10s %10s\n" \
    "----" "----" "----" "----" "----" "----" "----"

# Test multiple scales by varying hall count (1, 4, 16, 64)
for HALLS in $HALL_SCALES; do
    GPU_RACKS=$((HALLS * 32))
    GPUS=$((GPU_RACKS * 72))
    LABEL="${HALLS}hall"
    PROJECT="$RESULT_INPUTS/$LABEL"
    ARCHIVE="$SCRATCH/$LABEL.model"
    FIXTURE="$ROOT/tests/fixtures/verilog/hyperscale-2gw"
    mkdir -p "$PROJECT"
    cp "$FIXTURE"/{design.v,components.v,specifications.json,constraints.tcl,design.json} "$PROJECT/"
    python3 - "$PROJECT/design.json" "$HALLS" <<'PYMANIFEST'
import json
import sys
from pathlib import Path

path = Path(sys.argv[1])
halls = int(sys.argv[2])
if halls < 1:
    raise SystemExit("hall count must be positive")
floors = next(n for n in range(1, halls + 1) if halls % n == 0 and halls // n <= 16)
manifest = json.loads(path.read_text())
manifest["parameters"].update(HALLS=halls, FLOORS=floors, SPINE_HALLS=1,
                              ROWS_PER_HALL=8, RACKS_PER_ROW=4)
path.write_text(json.dumps(manifest, indent=2) + "\n")
PYMANIFEST

    T0=$(python3 -c 'import time; print(int(time.time()*1000))')
    if "$CLI" build "$PROJECT/design.json" -o "$ARCHIVE" > "$SCRATCH/build.log" 2>&1 &&
        [[ -f "$ARCHIVE/model.sqlite" && -f "$ARCHIVE/trust/model.sqlite.json" ]]; then
        T1=$(python3 -c 'import time; print(int(time.time()*1000))')
        BUILD_MS=$((T1 - T0))
        BUILD_S=$(awk "BEGIN {printf \"%.1f\", $BUILD_MS / 1000}")
        DB_SIZE=$(ls -lh "$ARCHIVE/model.sqlite" | awk '{print $5}')
        for input in "$PROJECT"/*; do
            RECORD_ARGS+=(--input "$input")
        done
        RECORD_ARGS+=(--sample "$LABEL/build:$BUILD_MS")
    else
        BUILD_S="FAIL"
        DB_SIZE="-"
        FAILED=1
        cat "$SCRATCH/build.log"
        printf "%-20s %8d %10d %10d %10s %10s %10s\n" \
            "$LABEL" "$HALLS" "$GPU_RACKS" "$GPUS" "$BUILD_S" "$DB_SIZE" "-"
        continue
    fi

    # Phase 2: Viewer load test (parse + serve)
    PORT=$((19400 + HALLS))
    "$CLI" view "$ARCHIVE/model.sqlite" --no-open --port "$PORT" \
        > "$SCRATCH/viewer.log" 2>&1 &
    VPID=$!
    VIEWER_S="-"
    T0=$(python3 -c 'import time; print(int(time.time()*1000))')
    for i in $(seq 1 "$VIEWER_READY_POLLS"); do
        if RESPONSE=$(curl -s --max-time "$REQUEST_TIMEOUT_S" -o /dev/null \
                -w "%{http_code}:%{size_download}" "http://localhost:$PORT/api/fabric/base?limit=1" 2>/dev/null) \
            && [[ "$RESPONSE" =~ ^2[0-9][0-9]:[0-9]+$ ]]; then
            T1=$(python3 -c 'import time; print(int(time.time()*1000))')
            VMS=$((T1 - T0))
            VIEWER_S=$(awk "BEGIN {printf \"%.1f\", $VMS / 1000}")
            RECORD_ARGS+=(--sample "$LABEL/viewer:$VMS:$RESPONSE")
            break
        fi
        if ! kill -0 "$VPID" 2>/dev/null; then
            VIEWER_S="CRASH"
            break
        fi
        sleep 0.5
    done
    if [ "$VIEWER_S" = "-" ]; then
        VIEWER_S="TIMEOUT"
    fi
    case "$VIEWER_S" in CRASH|TIMEOUT) FAILED=1 ;; esac
    kill -9 "$VPID" 2>/dev/null || true
    wait "$VPID" 2>/dev/null || true
    sleep 0.3

    printf "%-20s %8d %10d %10d %10s %10s %10s\n" \
        "$LABEL" "$HALLS" "$GPU_RACKS" "$GPUS" "$BUILD_S" "$DB_SIZE" "$VIEWER_S"
done

echo ""
if [ "$FAILED" -ne 0 ]; then
    rm -rf "$RESULT_INPUTS"
    echo "benchmark_scale: FAIL: at least one scale failed to build or serve" >&2
    exit 1
fi
mkdir -p "$(dirname "$RESULT_FILE")"
if ! python3 "$ROOT/scripts/scale_profile.py" --record-harness benchmark_scale \
    --out "$RESULT_FILE.tmp" --executable "$CLI" --started-at "$STARTED_AT" "${RECORD_ARGS[@]}"; then
    echo "benchmark_scale: FAIL: result record could not bind its provenance" >&2
    exit 1
fi
mv "$RESULT_FILE.tmp" "$RESULT_FILE"
echo "Result: $RESULT_FILE"
echo "Done."
