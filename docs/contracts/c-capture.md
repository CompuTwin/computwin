# Selected initialized C field bytes

The first C02 slice implements the C11
[`memdev_write_field_bytes` API](../../native/memdev_observe/include/memdev_observe.h)
reserved by [C01](c-layout.md). It captures whole selected scalar members of a
caller-owned live object. The [example](../../examples/workloads/c-layout/src/capture.c)
emits a layout, initializes `tag` and `delta`, captures only those members, then
initializes `count` and captures all three. Padding is never initialized or read
by the helper. The first sample omits the still-uninitialized `count` member.

## Capture boundary

The caller supplies valid, stable descriptor/selection/string storage, the live
object and its available size. Selected fields must be initialized and stable
throughout the synchronous call. These are caller assertions; the C API cannot
prove initialization, lifetime, actual allocation extent or metadata authenticity.

The helper validates the entire layout and selection before reading selected
object values. Selection indices must be nonempty, strictly increasing and within
the descriptor array. It checks the supplied object extent and bounds sample
size. It then builds a complete bounded JSON skeleton and reserves hex positions.
Only after output capacity has also passed does it `memcpy` each selected scalar
into an eight-byte temporary buffer and fill its hex range. It never copies the
whole struct or the span between members. Invalid metadata, selections or output
size produce no output and no field-byte reads. I/O failure can leave partial
output; callers must reject failed producer runs, and readers validate each
complete JSONL record.

The shared private [writer](../../native/memdev_observe/src/writer.c) handles
bounded JSON and string escaping for both layouts and samples. Names/labels are
limited to 256 non-space printable ASCII bytes; field names remain C identifiers.
The existing 1,024-field, 64 KiB sample and 128 KiB JSON-buffer ceilings apply.
In practice the supported scalar widths limit a sample to at most 8,192 bytes,
and long field names may reach the output ceiling earlier.

An optional address is labeled `process_virtual`, is emitted only when requested,
and requires a pointer-to-integer representation that fits the contract. It is a
capture-time address in that process, not a hardware identity or future read target.
All current example records retain null machine fingerprint and runtime binding.

## Explicit checks and import

```sh
python3 scripts/check_c_capture.py --compiler clang
python3 scripts/check_c_capture.py --compiler clang --sanitizers
```

Each command creates a fresh directory under `build/c-capture/`, containing
`baseline/` and `reordered/` runs. `--output` accepts a new explicit directory.
The checker compiles captured copies of seven producer files and four verifier
files. It fingerprints project inputs, compiler identity, flags, target, relevant
environment and binary, and records actual PIDs, launch time, child reaping and
stdout/stderr hashes. Each run emits three versioned observation envelopes with
one source/build/run identity and sequences 0–2. The timestamp is the runner's
launch time; individual capture-point timestamps are not measured separately.

Independent C probes include only the ordinary `Packet` header and standard
headers. One checks compiler layout; the other reads the individual initialized
members directly and reports their bytes and values. Python additionally decodes
the captured bytes using the reported endianness and signedness. System SDK inputs
are not fully captured; this does not claim a hermetic build. The trusted local
checker has per-command timeouts and post-exit output checks, not a compiler
sandbox or descendant resource ceiling.

The native unit checks use POSIX protected pages on the verified target. Bad
selections, descriptor ranges and oversized output are tested against an unreadable
object. Another real C struct has widely aligned members: protected pages cover
padding and an omitted scalar while selected members remain accessible. Capture
succeeds without reading those pages. Exact `UINT64_MAX`/`INT64_MIN` byte strings,
const members, escaping and address opt-in are checked as well.

The sanitizer lane compiles with [AddressSanitizer](https://clang.llvm.org/docs/AddressSanitizer.html)
and [UndefinedBehaviorSanitizer](https://clang.llvm.org/docs/UndefinedBehaviorSanitizer.html),
using `-fsanitize=address,undefined -fno-sanitize-recover=all`. The unit source
requires both instrumentation features. Separate, deliberately faulty processes
must produce the expected heap-overflow and signed-overflow diagnostics. The
actual helper, examples and probes must exit successfully without sanitizer
diagnostics. Leak detection is explicitly disabled. These checks do not infer
initialization of arbitrary caller data.

Import a completed checker directory with the production core:

```sh
npm run build:core
MEMDEV_C_CAPTURE_DIR=/absolute/path/to/completed-check \
node --test tests/integration/observations/c-capture.test.mjs
```

The four tests read the generated artifacts without executing any recorded
program. They verify captured input/binary/log hashes, import all three records,
compare exact values and coverage, preserve old-build history, and reject samples
without a matching layout or from another build. The test's scalar decoding is
an independent assertion. The subsequent [O03 view slice](observation-view.md)
adds production scalar decoding and a historical report; actual host acceptance
and current-context integration remain pending.

## Verified evidence and remaining C02 work

Apple Clang 21.0.0 on `arm64-apple-darwin25.6.0` passes both field orders in ordinary
and ASan/UBSan modes. The little-endian bytes are `a5` for `tag = 165`, `78563412`
for `count = 305419896`, and `2efb` for `delta = -1234`. The first sample contains
three bytes, and the full member sample contains seven; remaining layout bytes
are unavailable. Reordering changes offsets, while the scalar values remain the
same. Neither case establishes physical placement.

All four capture integration tests pass on Node 26.8.1 and 22.19.0 for both native
and sanitized artifacts. Both C01 compiler checks and their four import tests on
each Node version pass after sharing the writer. All 51 observation tests pass
again on Node 26; generated-contract drift/type checks also pass. Schemas, core
production source, npm manifests/lockfile and generated types remain unchanged.

Evidence is under `build/c-capture/verified-native/` and `verified-sanitizers/`,
with root logs, `handoff.json` and `final-audit.json`. Two disposable compiling
negative controls are preserved in `early-read/` and `gap-read/`. Each introduces
a forbidden read and fails the native unit with SIGBUS on this host. These are
deliberate controls, not defects found in the accepted implementation.

The subsequent [runner slice](c-demo-runner.md) adds `run_c_demo.py`, shared
build/capture code, source/header/flag mutation checks, a synthetic machine and
declared file-level hardware binding. Both native/sanitized variants and their
imports pass again against that shared backend. C02 remains in progress for live
MCP role resolution; editor/AI presentation and the combined production MCP
scenario remain O03/G04 work. M4 and the full project are not complete. No
RackTwin source changed in these slices.
