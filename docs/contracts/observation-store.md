# Observation ingestion and history

O01 now imports the [C observation contract](observation-records.md) through a
bounded UTF-8 JSON Lines reader and keeps immutable run history. The core exposes
`ObservationStore`, `ObservationJsonlReader`, `ObservationFile` and
`importObservationFile`. No program runs during import. Record-supplied source,
evidence and memory addresses are never opened or dereferenced.

## File and stream APIs

```ts
import { importObservationFile, ObservationStore } from "@memdev/core";

const store = new ObservationStore();
const receipt = await importObservationFile({
  path: absoluteRunOutputPath,
  store,
});
```

The finite importer consumes a captured file prefix and closes its handle. Its
receipt identifies the canonical file URI, captured byte count and SHA-256, plus
accepted-record and pending-byte counts. The file may change after capture; the
receipt describes the captured bytes, not perpetual filesystem currentness.

For a live append-only file, call `ObservationFile.open(...)`, explicitly call
`poll()` as needed, then await `close()`. There is no automatic watcher or hidden
task. Only one poll can run at a time; closing waits for it. `close()` leaves a
partial final record uncommitted. `close({finish: true})` declares EOF, checks
that no unread bytes remain, verifies the captured prefix and validates the
pending record. A valid final JSON record may omit LF at explicit EOF. Regular
polling waits for LF, including across partial JSON and multibyte UTF-8 writes.
CRLF works; blank lines, BOMs and malformed UTF-8 do not.

Paths must be explicit, absolute, literal regular files. Symlinks are resolved
and their target identity is rechecked. An owned descriptor, device/inode
comparison, size checks and prefix hashes detect replacement, truncation and
rewrites before further records are accepted. Polls reread the consumed prefix
when new bytes or changed metadata are detected; explicit EOF always verifies it.
The file adapter reads no other paths from the observation body. The host remains
responsible for selecting an authorized input path and its workspace policy.

Transport-independent callers can feed byte chunks to
`new ObservationJsonlReader(store)`. It copies pending bytes and validates UTF-8
only when a line completes or `finish()` declares EOF. A malformed complete record
terminates that reader. Already accepted records remain; subsequent bytes cannot
resume the failed stream. Commits are atomic per record, not per file or chunk.
The file adapter closes on import errors. A receipt's captured bytes can include
a rejected line; its accepted-record count distinguishes that from stored data.

## Limits and identities

| Bound | Default | Configurable ceiling |
| --- | --- | --- |
| JSON record bytes, including CR but excluding delimiter LF | 256 KiB | 256 KiB |
| Retained records | 10,000 | 100,000 |
| Retained runs | 100 | 10,000 |
| Retained original JSON bytes | 64 MiB | 1 GiB |
| Total bytes per reader/file | 64 MiB | 1 GiB |
| Incoming byte chunk | 64 KiB | 1 MiB |
| Newly captured file bytes per poll | 256 KiB | 1 MiB |

Prefix verification uses a separate 64 KiB buffer and may reread the bounded
captured prefix. These are byte/count limits, not OS read deadlines or exact JS
heap accounting. A store at capacity rejects the next record without evicting
history. `deleteRun(id)` explicitly forgets a run and frees its retained budget;
existing immutable query results remain intact. A new import must register its
layout again before samples from a deleted run can be accepted.

Every stored record retains its exact original JSON byte count and SHA-256.
Sequences must strictly increase within each run; gaps are allowed and comparisons
retain all 64 bits. Interleaved runs have independent sequences. Adapter,
process/host context, build and machine identity cannot change inside a run.
One source or referenced header URI cannot have conflicting captured hashes.
JSON property order does not change identity.

Layouts are indexed by run, source URI/hash, build fingerprint and layout ID.
A layout identity is registered once. A sample must reference a prior layout in
that namespace and pass the contract's exact provenance and field-boundary checks.
The store never guesses a layout from a struct name or the newest imported record.

## Current and historical selection

```ts
const selected = store.select({
  source: capturedEditorRevision,
  buildFingerprint: currentBuildFingerprint, // null if unknown or invalidated
  machineFingerprint: selectedMachineFingerprint,
  // runId: explicitRunId,
  // includeHistorical: true,
});
```

The host supplies captured current identities. It must invalidate the build
identity when source/header/compiler/flag inputs change and guard asynchronous
editor publication against later edits. The store performs no source/build
filesystem reads. Query results retain their supplied current context so they
cannot silently acquire a later revision.

Source, build or recorded machine mismatches produce historical records with
explicit reasons. An unknown current build also prevents a C record from being
current. A record without a modeled-machine fingerprint remains a logical unbound
observation across machine selections; no selected hardware is attached to it.

Without a run ID, selection prefers the newest matching run. Newest means its
first recorded timestamp, with later first import breaking equal timestamps.
Importing an older file later does not override a newer run. These timestamps
remain producer claims; sequence order controls records within a run. With
`includeHistorical: true`, the newest historical run is returned when no current
run matches; an explicit run ID selects older history directly. `listRuns()`
provides the run inventory. Queries are immutable core snapshots bounded by the
store, not yet paginated MCP replies.

Binding state is `unbound`, `declared`, or `unverified` for a producer hardware
assertion. The complete assertion and evidence reference are retained. This
slice never emits `observed`: independent evidence verification and the
editor/tool presentation of verified bindings remain integration work.

## Verification and remaining scope

```sh
npm test -- observations
npm test -- contracts
npm test -- bindings
npm run contracts:check
npm run typecheck
python3 scripts/check_design_plan.py
```

All 51 observation tests pass on Node 26.8.1 and 22.19.0: ten record-contract,
15 store, 11 stream and 15 actual-file tests. Stream checks exercise every possible
two-part split across two records and one-byte Unicode chunks. File tests verify
ordinary appends, partial writes, replacement, symlink retargeting, in-place
rewrites, truncation, bounded progress and EOF behavior. Real `FileHandle.stat()`
calls fail with `EBADF` after successful imports and both line/EOF failures.

The 11 existing contract and 82 binding tests pass, as do all five workspace type
checks. Seven new negative API type checks preserve immutable records, limits,
selection provenance and byte-stream input. Generated shapes/registry/fixture
assignments and all contract bundles are unchanged. Only generator metadata
changed to record the observation suite's new core-build command; dependencies
and lockfile remain unchanged.

Actual compiling failures are retained in `build/observations-store/store-red.log`
and `file-red.log`. Fixes cover JSON key-order identity, replaceable public limit
properties, null flags, EOF after file failure and EOF over unread/rewritten data.
One initial test expectation omitted an explicit run ID while two timestamps tied;
that test was corrected to inspect the intended run. A local metadata probe also
confirmed that file birth time changed after `utimes` while the held descriptor's
device/inode stayed the same. It is therefore excluded from file identity, in
line with Node's documented [stat time behavior](https://nodejs.org/download/release/latest-jod/docs/api/fs.html#stat-time-values).

Logs, commands, exit statuses and source hashes are in
`build/observations-store/`, with `handoff.json` and `final-audit.json` recording
the final verification inventory. Tests use synthetic observation records and
actual temporary files. No C program was compiled and no RackTwin source changed.
The subsequent [C01 slice](c-layout.md) now supplies an actual C11 producer,
independent Clang layout checks and native-record imports. The [C02 capture slice](c-capture.md)
also imports actual selected field bytes with sanitizer evidence. The
[explicit runner](c-demo-runner.md) now adds declared hardware file binding,
source/header/flag rebuilds and import tests that prohibit process execution.
The [O03 view slice](observation-view.md) now renders historical layout/byte
reports; actual editor-host acceptance is unverified. Trusted runtime-binding
verification, current editor/AI publication, bounded MCP
pagination and the optional NumPy variant remain pending; O01/M4 are not complete.
