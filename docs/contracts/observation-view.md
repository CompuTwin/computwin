# Captured C observation history in the extension

The first O03 slice adds a development extension with the command **CompuTwin:
Open Observation History**. Choose a completed JSONL file, a recorded run/source,
then its layout or byte sample. A read-only text report shows original provenance,
field offsets, captured bytes and exact integer values. The command is implemented
and tested through a controlled API; actual VS Code host acceptance remains unrun
because the installed application aborted during startup.

Build with `npm run build:extension`, then launch **CompuTwin extension development**
from the repository's debug configuration. The
[C runner](c-demo-runner.md) produces suitable input. The extension currently
requires a trusted filesystem workspace. It uses the
[read-only document provider API](https://code.visualstudio.com/api/extension-guides/virtual-documents)
and no webview, source execution, compiler invocation or process memory access.

## Recorded evidence, not inferred freshness

This command explicitly browses history. Every report says **Historical capture —
current source, build and machine are not verified**. A source hash or build ID
in an imported record is not evidence of the editor's current revision. The
command neither opens source paths embedded in records nor guesses the current
build. It retains recorded run, sequence, source/build hashes, compiler/target,
adapter, PID, optional process-virtual address and model identity.

Bindings remain `unbound`, `declared`, or an `unverified` producer assertion with
its evidence reference. A declared binding does not prove runtime placement.
Importing a different build cannot overwrite an already opened report's text.
The command selects runs within the chosen file. It now remembers the exact
file/run/source/sample and original record hash for each open source workspace.
An explicit import is still required after reload. Available prior choices are
placed first in the pickers; the user can choose a different record explicitly.
Missing runs, samples or changed record bytes cannot silently restore another
selection. Histories outside the open source workspaces remain transient.
Merging multiple imports, current-context publication and live tailing remain
integration work.
The [scope publication coordinator](publication-freshness.md) supplies generation
and revision checks for code roles, and [workspace targets](workspace-targets.md)
now route editor/input events into it. These checks are not yet connected to this
historical observation command.

## Persistent selection and classification

[`ObservationSelections`](../../packages/extension/src/observations/selection.ts)
owns one explicitly imported store and bookmark per workspace. It persists only
file URI, run ID, source URI, sequence and record JSON hash, with a format version.
It never persists native handles, inferred current fingerprints or observation
payloads. Malformed stored preferences are inert. Reimport restores a selection
only when the original record is available with its exact hash.

The controller accepts independently captured source/build/machine identities
when classifying a selected record through the core store. A null build identity
produces `build_unknown`; source, build and recorded-machine mismatches remain
historical. An unbound capture stays unbound after a machine change. Classification
returns an immutable revision receipt and does not establish future freshness.
The command continues to render historical reports only.

The controller retains at most 32 workspace identities, 10,000 imported records
and 64 MiB of original record JSON across their stores. Import mutation ownership
is transferred to the controller; external appends are not part of this API.
Persistence is serialized with at most 64 admitted selection writes; removal can
add up to 32 final clears. Root admission also bounds failed-clear guards.
Removal frees the root's store and queues a preference clear. Closing the
extension awaits pending writes and preserves bookmarks for reload. An obsolete
write or older removal cannot restore a superseded selection.

These are partial OB01 checkpoints. Build verification is described below;
current-build selection and editor-buffer integration remain before acceptance.

The command can also be invoked with explicit arguments:

```ts
await vscode.commands.executeCommand("memdev.openObservationHistory", {
  file: vscode.Uri.file(absoluteJsonlPath),
  runId: recordedRunId,
  sourceUri: recordedSourceUri,
  sequence: "1",
});
```

These arguments must name an actual imported record. The return value is the
report URI; omitting arguments opens the pickers. No record-provided path is
used as a command or executable.

## Verifying a completed C build

[`RunnerBuildVerifier`](../../packages/extension/src/observations/runnerBuild.ts)
accepts an explicitly selected completed runner directory, source URI, allowed
original-input roots and independently supplied expected build recipe. It checks
the completed receipt, recomputes the build fingerprint, compares seven captured
and current source/header inputs, verifies compiler and executable bytes, and
validates the three observation records and their field references. Declared
manifest/machine sidecars retain their recorded meaning; their embedded paths
are not opened. Verification launches no compiler or producer.

Reads require bounded regular files, canonical paths, stable file identity and
unchanged versions through consumption. At most four verifications run at once,
each with a 64 MiB total input budget. Cancellation and shutdown wait for actual
file cleanup before releasing admission. Returned provenance is immutable.
`filesCurrent(expectedRecipe)` checks saved file versions and the supplied recipe;
changing a source, header, compiler, binary or recipe invalidates that proof.

This API does not yet choose the editor's current build. D09 asks whether users
should select a verified build separately or select it when opening its history.
The answer is pending. A caller must also compose workspace/build ownership and
current editor-buffer checks before publishing current observations. Artifact
integrity does not establish producer honesty, physical placement or a complete
SDK dependency closure. Historical reports retain their existing labels.

## Layout and scalar interpretation

The [projection](../../packages/extension/src/nativeLayout/layout.ts) validates
the complete layout envelope and sample membership through the production
contract decoder before interpreting bytes. Run, sequence, adapter, process,
source revision, build, model and layout identity must match.

Field and gap extents use exact decimal strings and `BigInt`. A field's byte list
has at most eight entries; gaps are intervals, never allocations sized to the
struct. A synthetic layout near the unsigned 64-bit limit still produces only
two segments. Complete registration permits labeling gaps as padding. Partial
registration labels gaps **unregistered storage**, since those gaps might contain
unregistered members.

Each absent field byte is `??`. Partial fields retain their known bytes but have
no decoded value. Only fully captured scalars are decoded, using the layout's
little/big byte order and exact signed/unsigned width. Decimal strings preserve
64-bit extrema and values beyond JavaScript's exact-number range. Padding and
unregistered storage have no captured bytes or values.

For the actual baseline C capture, the selected sample displays:

```text
Offset | Width | Field or storage | Captured bytes | Decimal value
0 | 1 | tag (u8) | a5 | 165
1 | 3 | padding | unavailable | unavailable
4 | 4 | count (u32) | ?? ?? ?? ?? | unavailable
8 | 2 | delta (i16) | 2e fb | -1234
10 | 2 | padding | unavailable | unavailable
```

## Import and document lifecycle

The command imports into a private candidate store with the existing bounded
file reader. A malformed later record prevents any report from that import,
even if its prefix contains valid records. Only one import/picker workflow runs
at a time. Picker cancellation and extension disposal stop subsequent stages;
an already running bounded read finishes and closes through the core reader.
After a source is chosen, a completed candidate can become that workspace's
retained store. A workspace removed while its report is opening cannot publish
a late display. Previously opened historical reports keep their original text.

Reports are immutable text snapshots, limited to 1 MiB each, 20 retained documents
and 4 MiB total retained text. Closing a document releases its cache entry. Failed
opens release their entry, and extension disposal clears retained text. Reopening
a closed report requires importing its history again. This is a development
package, not a packaged or installed VSIX.

## Verification

```sh
npm test -- observation-view
MEMDEV_C_DEMO_RUNS=/absolute/path/to/completed-runner-check \
node --test tests/integration/observations/c-view.test.mjs
MEMDEV_C_DEMO_RUNS=/absolute/path/to/completed-runner-check \
node --test tests/integration/observations/runner-build.test.mjs
```

Fourteen unit tests cover independent field/gap expectations, 24 signed/unsigned
byte-order cases, partial coverage, exact large offsets, provenance mismatches,
immutable projection, explicit command selection, malformed input, trust,
cancellation, disposal and report capacity/cleanup. The command tests use a
controlled VS Code API and prohibit child-process APIs during import. Three
integration tests render actual baseline, source/header-edit, reordered and
unbound C runner evidence. These are native-artifact tests, not GUI tests.

The OB01 selection slice adds 24 persistence, history-classification and activation
cases, bringing this unit lane to 38 tests on Node 26.8.1 and 22.19.0. The shared
freshness/machine-view/observation-view regression lane passes 343 tests per
version; the three existing real C artifact report tests and all six package
typechecks also pass. A compiling race regression showed an older queued removal
discarding a newer removal guard; identity-owned guards now prevent that stale
selection from returning. Evidence is retained under
`build/delegation/OB01/run-c30pswph/selection-handoff.json`.

The build verifier adds 23 cases, bringing the observation-view lane to 61 tests
on each Node version. One integration test checks six existing real C runner
variants per version: baseline, changed flags, reordered and unbound builds
verify; source/header-edit captures fail against the restored saved inputs.
The tests prohibit child-process APIs. All six package typechecks pass. Evidence
is retained in `build/delegation/OB01/build-hyzqn0o7/build-handoff.json`.
The earlier 343 shared regressions and three C report cases were not repeated for
this standalone verifier. Editor-buffer and current-build selection integration
remain unfinished; OB01 is not accepted.

The earlier combined regression lane passed all 161 tests on Node 26.8.1 and
22.19.0: the 17 view tests, 51 existing observation tests, 82 binding tests and
11 contract tests. All six workspaces typecheck. A clean offline install passes
the 14 view tests. The lockfile changes only for the local extension workspace;
contract shapes, schemas and core production source remain unchanged. Contract
generation metadata is refreshed for the changed root package/lock inputs.

A real compiling regression exposed a picker completing after disposal and
opening its selected path. Lifecycle checks now stop before that read. A separate
deliberately faulty projection decodes partially captured fields; its compiling
control fails two independent coverage/report tests. The accepted code passes.

The [actual host lane](../../scripts/test_extension.mjs) follows VS Code's
[extension-test entry point](https://code.visualstudio.com/api/working-with-extensions/testing-extension)
and uses an explicitly installed executable, isolated user data and an empty
extensions directory. It does not download VS Code or install the extension into
the user's profile:

```sh
MEMDEV_VSCODE_EXECUTABLE="/Applications/Visual Studio Code.app/Contents/MacOS/Code" \
MEMDEV_C_DEMO_RUNS=/absolute/path/to/completed-runner-check \
npm run test:extension -- observations
```

The required host assertions cover extension discovery/activation, five actual
C reports, displayed document identity, rejected edits and retained history. A
zero exit without that assertion receipt is a failure. The local attempt with
VS Code 1.135.0 (commit `08d4889f9ec4a1685d257b9b95de036c8e1ce1e5`)
terminated with SIGABRT during macOS `_RegisterApplication`; no test receipt was
produced. This does not establish whether the extension works in a running host.
E08 subsequently found denied Launch Services and WindowServer lookups (`1100`)
in this execution environment. The installed Code binary runs in Node mode;
that control does not activate the extension. The evidence strongly supports an
environment startup blocker. The diagnostic evidence was a local record and
was not kept.
Real-host acceptance remains blocked until a permitted desktop host is available.

Logs, the matching process crash summary, example report, source hashes and
`handoff.json`/`final-audit.json` live under `build/observation-view/`. Host launch
arguments are in `build/extension-host/observations-1yqj8e/launch.json`.
M03/O03 remain in progress. Target/profile selection, MCP provider registration,
source/hardware navigation, current-context publication, observation tool
pagination and the combined G04 walkthrough remain pending. No editor milestone
or full-project completion is claimed.
