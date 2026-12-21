# Explicit C demonstration runner

The [runner](../../scripts/run_c_demo.py) compiles the ordinary C11
[example](../../examples/workloads/c-layout/src/capture.c), executes it explicitly and
publishes three validated observation records: one compiler layout, selected
initialized `tag`/`delta` bytes, then all three initialized members. It shares
the capture build path with the [independent native checker](c-capture.md).
Observation import does not invoke this command or execute recorded programs.

## Run the example

Use Python 3, Clang with C11 support and Node 22.19.0 or later. Build the installed
local TypeScript workspaces first:

```sh
npm run build:core
python3 scripts/run_c_demo.py
python3 scripts/run_c_demo.py --variant reordered
python3 scripts/run_c_demo.py --sanitizers
python3 scripts/run_c_demo.py --unbound
```

Each invocation prints a fresh directory under `build/c-demo/`. Use `--output`
to choose a new directory; an existing directory is rejected without changing
it. `--compiler` and `--node` select executables explicitly. `--optimization`
accepts `0`, `1`, `2`, `3` or `s`; the default is `2`, or `1` with sanitizers.
`--project` accepts a copy of this example containing `src/capture.c` and
`src/packet.h`. It is a fixed demonstration build, not a general C build system.

The default profile is `synthetic`. `--profile` selects another saved profile;
`--unbound` skips manifest/model preparation. Without `--unbound`, the runner
requires exactly one matching manifest file binding, a target role, and an
existing selected model file. Binding errors stop before compiler execution.

A successful directory contains:

| Artifact | Meaning |
| --- | --- |
| `inputs/`, `inputs.json` | Captured producer bytes, original canonical URIs and hashes |
| `build.json`, `capture-demo` | Build identity and the actual compiled executable |
| `commands.json`, `*.stdout`, `*.stderr` | Literal arguments, launch time/PID, exits, direct-child reaping and output hashes |
| `context.json` | Declared file intent or explicit unbound state |
| `memdev.json`, `machine.input` | Exact declaration/model sidecars for a declared run |
| `observations.jsonl` | The three envelopes accepted by the production decoder/store |
| `run.json` | Completed-run receipt tying source, build, context and records together |

Compilation and producer failures retain diagnostics in their owned directory
and write `failure.json`. Producer output is considered only after successful
exit. Candidate envelopes are written to `observations.pending.jsonl`; the
production core must import the entire run before that file is renamed to
`observations.jsonl`. A validation failure retains the pending file for diagnosis.
Treat a run as successful only when its completed `run.json` and corresponding
observation file are present. The validation receipt records the pending path
that was actually read, plus its content hash, before publication.

## Source, build and declaration identity

[Shared build code](../../scripts/c_demo_build.py) captures seven named
source/header files before compilation. Each is a regular file of at most 1 MiB
under its allowed project/library root. It compiles those captured copies with
literal arguments and no shell. The fingerprint is SHA-256 of sorted, compact
UTF-8 JSON containing the variant, flags, sanitizer mode, original input
identities, compiler command hash/version, compiled Clang identity, target triple,
resource directory, selected environment settings and resulting binary hash.
Captured inputs and executable bytes are checked again before publication.
Output paths and toolchains can affect binary bytes; this is provenance, not a
claim of reproducible binaries across directories or hosts.

The actual producer PID and launch timestamp accompany all three records in a
unique run. The optional address is scoped to that process's virtual address
space. Source/header/flag changes produce distinct builds; importing them keeps
earlier records intact and classifies them against the selected current revision.
Unknown build identity remains unknown, rather than selecting a convenient layout.

The [manifest](../../examples/workloads/c-layout/memdev.json) binds the C file to role
`worker`, with `memory_role: memory` and `access: sequential`. Those roles name
`Lab/A/machine/host` and its internal `memory` component in the
[synthetic two-host target](../../examples/designs/c-layout-machine/design.v).
The core configuration, normalization and intent-merging APIs prepare this context
without a C parser. Exact manifest/model bytes and hashes accompany the run.

The runner does not resolve a native model snapshot. Its context therefore says
`entity_membership: "not_checked"`, and records retain null machine fingerprint
and runtime binding. A binding is labeled `declared`, or `unbound` when explicitly
requested. The target definition describes intended architecture; it does not
measure the computer that executed the example.

## Native model and runner checks

Validate the synthetic target independently with an explicit local `computwin`
executable:

```sh
python3 scripts/check_c_demo_machine.py \
  --computwin target/debug/computwin \
  --output build/c-demo-machine-check
python3 scripts/check_c_demo_runner.py \
  --computwin target/debug/computwin \
  --machine-report build/c-demo-machine-check/report.json \
  --output build/c-demo-runner-check
MEMDEV_C_DEMO_RUNS="$PWD/build/c-demo-runner-check" \
MEMDEV_C_DEMO_MACHINE_REPORT="$PWD/build/c-demo-machine-check/report.json" \
node --test tests/integration/observations/c-demo-runner.test.mjs
```

Use new output paths on later runs. The checker builds the target into a fresh
temporary directory. The
[hand-authored expectations](../../examples/workloads/c-layout/machine.expectations.json)
check three devices, two cables, two owned CPU/memory/NIC topologies, the explicit
memory-service capacity, unknown NIC-service capacity and the declared role
identities. The checker reopens the sealed SQLite model after removing its
staged source and compares the full saved report with source validation. It
requires the explicit cable reach warning and the informational count of two
single-homed attachments. Grouped and omitted findings must stay empty. The
checker rejects a duplicate authored cell. The Rust service-resources test
independently re-seals a model with a duplicate internal CPU identity and
requires the semantic duplicate diagnostic. The report pins the executable,
model and seal hashes and retains `diagnostic_only` authority.

Pass `--machine-report` to reuse that exact sealed model and verify its hashes
before the runner captures it. The Node observation integration checks the
captured model bytes against the independent native receipt.

The runner checker copies the project into its own directory with spaces and
performs six actual builds: baseline, changed source value, widened header member,
changed optimization flag, reordered fields and unbound execution. It independently
recomputes build fingerprints, verifies exact captured inputs and binaries, and
decodes known scalar values. Nine failure cases cover missing compiler/Node,
invalid profile/manifest, compiler failure, producer failure after valid output,
invalid layout membership, an existing output directory and a source symlink
outside the project. Original example files remain unchanged.

The four integration tests import all 18 records, preserve history after source,
header and flag changes, compare the declared roles/model hash with the independent
native report, and prohibit child-process APIs while importing actual records.
No test promotes the declared target into measured runtime placement.

## Verified evidence and remaining integration

On Apple Clang 21.0.0, `arm64-apple-darwin25.6.0`, all six runner variants and
nine failure guards pass. Node 26.8.1 and 22.19.0 both pass the four runner
integration tests. A declared sanitizer run also executes through Node 22.
The shared backend retains both native field orders, ASan/UBSan controls and
protected-page checks; C01 layout and capture imports pass on both Node versions.

Evidence lives under `build/c-demo-runner/`: `final-runs/`, `final-machine2/`,
`native-captures/`, `sanitized-captures/`, compiler/import logs, `handoff.json`
and `final-audit.json`. A disposable compiling control substitutes a constant
build fingerprint. Its producer and production decoder accept the consistent
records, but the independent provenance assertion fails with `build identity
is not the hash of actual provenance`. This deliberate control verifies the
checker; it is not a discovered product defect.

The initial one-host target failed native validation because it lacked connected
fabric. The accepted two-host target passes all ten checks without warnings.
An intermediate checker incorrectly treated normal CLI INFO tracing on stderr
as failure; the corrected check uses structured findings and retains both streams.

The runner executes trusted local source with per-command timeouts and direct
child reaping. It does not sandbox compiler descendants or provide cancellation
containment. Its 8 MiB output check happens after exit. Only the named project
inputs are captured; system SDK dependencies are not a hermetic closure. Host
checks do not establish Linux or big-endian execution, leak detection or the
initialization of arbitrary caller data.

C02 remains in progress for the previously planned native MCP role-resolution
step. The production service must first support this authored model; the current
controlled native-query fixture accepts only its embedded inputs. O03/G04 still
own source/hardware navigation, AI observation context and the combined live MCP
walkthrough. The subsequent [O03 view slice](observation-view.md) implements
historical byte reports and exact decoding; its real editor-host gate remains
unverified. M4 and the full project remain incomplete.
No RackTwin source changed in this slice.
