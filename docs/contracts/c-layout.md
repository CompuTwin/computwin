# Actual C11 compiler layout

C01 now builds an ordinary `struct Packet` with Clang and imports its measured
layout through the [observation store](observation-store.md). The
[header](../../native/memdev_observe/include/memdev_observe.h) and
[layout writer](../../native/memdev_observe/src/layout.c) use C11 `sizeof`,
`_Alignof`, `offsetof` and `_Generic`. The source has unsigned `tag`/`count`
members and a signed `delta` member. `MEMDEV_REORDERED` selects a second field
order in the same captured [example header](../../examples/workloads/c-layout/src/packet.h).

The independent [probe](../../native/memdev_observe/tests/layout/probe.c) includes
only that ordinary example header and standard headers. It does not use the
observation registration macros, descriptors, library or writer. Both executables
report their actual target ABI; the checker compares every member offset, width,
signedness and bit width, plus struct size/alignment, `CHAR_BIT` and endianness.
It does not assume x86 offsets.

## Running the checks

From this repository, with Python 3 and Clang available:

```sh
python3 scripts/check_c_layout.py --compiler clang --variant baseline
python3 scripts/check_c_layout.py --compiler clang --variant reordered
```

Each command prints a fresh evidence directory under `build/c-layout/`. An
explicit `--output` path must not exist, so previous evidence is preserved.
Compilation uses `-std=c11 -Wall -Wextra -Werror -pedantic-errors -O2`. Missing
Clang fails the gate; there is no fixture substitution or silent skip.

To import the two generated records, build the core and provide their absolute
evidence directories:

```sh
npm run build:core
MEMDEV_C_LAYOUT_BASELINE=/absolute/path/to/baseline-output \
MEMDEV_C_LAYOUT_REORDERED=/absolute/path/to/reordered-output \
node --test tests/integration/observations/c-layout.test.mjs
```

This import lane reads artifacts and calls the production core importer. It does
not compile or execute the recorded producer. Four checks validate the artifact
hashes and ABI data, current selection, old-build history, changed source and
unknown current builds. Choosing a machine leaves these observations unbound.

## Native API and provenance

`MEMDEV_FIELD` registers a direct member of a named struct. `_Generic` matches
types compatible with the exact-width signed/unsigned integer types, including
const members. Volatile/atomic members, arrays, pointers and floating types are
unsupported; bitfields and tagged unions fail compilation through these macros.
The required representation has eight-bit bytes, exact 8/16/32/64-bit integers,
two's-complement signed values and consistent little or big endian integer order.
Unsupported platforms fail compile-time or runtime checks.

`MEMDEV_LAYOUT` takes an actual descriptor array in increasing offset order.
Validation rejects zero/invalid sizes and alignment, overflow, out-of-bounds or
overlapping ranges, duplicate/invalid names, unsupported kinds and mismatched
scalar widths. Complete member coverage is a caller assertion: standard C macros
cannot discover omitted members or verify forged hand-written metadata. Caller
storage and NUL-terminated strings must remain valid throughout the call.

`memdev_write_layout` prepares a bounded JSON payload before writing it. Invalid
metadata or an oversized payload produces no output; an I/O error can leave a
partial write. It caps fields at 1,024 and names at 256 ASCII bytes, escapes JSON
strings and uses a 128 KiB payload buffer including its terminator. No application
struct object or padding is read by layout reporting. The header also defines
the selected initialized-field capture API, implemented in the subsequent
[C02 capture slice](c-capture.md).

The Python checker captures six producer source/header inputs before
compiling, as well as the four independent test inputs. `inputs.json` records
their original URIs and exact byte hashes. `build.json` fingerprints the producer
inputs, compiler command identity/hash, compiled Clang identity, target/resource
directory, flags, relevant environment and built binary. It rechecks captured
inputs and the producer binary after execution. System SDK headers and libraries
are not fully captured, so this is not a hermetic or reproducible-build claim.

`observations.jsonl` wraps the actual native payload with the build identity,
captured `main.c` revision, a unique run ID, actual child PID and runner launch
timestamp. Machine fingerprint and runtime binding are null. The timestamp is
the launch time, not a separately measured memory acquisition time. `commands.json`
records arguments, exit status, child reaping and exact stdout/stderr hashes.
The explicit checker runs trusted local sources with per-command timeouts; it
does not sandbox the compiler or enforce descendant resource limits. Its 8 MiB
command-output check happens after termination; it is not a streaming disk cap.

## Verified result and remaining scope

Apple Clang 21.0.0 on `arm64-apple-darwin25.6.0` produced:

| Variant | Size | Alignment | `tag` offset | `count` offset | `delta` offset | Layout gaps |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Baseline | 12 | 4 | 0 | 4 | 8 | bytes 1–3 and 10–11 |
| Reordered | 8 | 4 | 6 | 0 | 4 | byte 7 |

Both are little endian; member widths are respectively 1, 4 and 2 bytes. Gaps
describe layout only. There are no byte samples or padding contents in these runs.
Both variants pass the native descriptor/output checks and the two deliberate
compile failures. Four integration tests and all 51 existing observation tests
pass on Node 26.8.1 and 22.19.0. Generated contract drift/type checks also pass;
schemas, dependency files and generated types are unchanged.

Final evidence is under `build/c-layout/final-baseline/` and
`build/c-layout/final-reordered/`, with root check logs, `handoff.json` and
`final-audit.json`. A disposable compiling control deliberately overreports
struct size; the independent checker rejects it with `compiler byte_size
mismatch`. The earlier missing-file baseline only showed absent implementation.
Initial import assertions were corrected for the strict decoder's null-prototype
objects; those assertion failures were not product defects.

C01 is complete for this verified target. The subsequent C02 slice shares the
JSON writer between layout and capture, adding two producer inputs; the original
C01 evidence captured four inputs. Rechecks in `build/c-capture/layout-baseline/`
and `layout-reordered/` pass both compiler variants and four import tests on each
Node version. Initialized field-byte capture and sanitizers now pass. The
[explicit runner](c-demo-runner.md) adds declared hardware file binding and
source/header/flag provenance checks; both layout variants and imports pass
again after factoring common command helpers into `scripts/c_toolchain.py`.
Editor/AI presentation and the combined native MCP flow remain
O03/G04 work. M4 and the full project are not complete; RackTwin source was not
changed by this slice.
