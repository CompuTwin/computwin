# Scope publication freshness

M05 provides a [publication coordinator](../../packages/extension/src/requests/publication.ts)
and a [current-source adapter](../../packages/extension/src/requests/sourcePublication.ts)
for resolved code-to-machine roles. They retain current scope context only after
the result matches the submitted identity and a final, independent capture of
the current identity. [Workspace targets](workspace-targets.md),
[native dependency watches](dependency-watching.md) and
[owned machine sessions](machine-resolution.md) supply saved selection,
input invalidation and native ownership. Diagnostic collections, the AI context
tool and actual editor-host acceptance remain separate pending assignments.

## Current source adapter

Extension activation exposes `targets.sourcePublications`. Its `publish()` takes
an explicit open workspace folder URI, source file URI, disk language and optional
exact scope. The workspace must already have a selected, resolved machine; this
adapter never starts a process or resolves a profile implicitly.

```ts
const outcome = await targets.sourcePublications.publish({
  folderUri,
  sourceUri,
  language: "c",
  scope: { kind: "file" },
});
```

An open buffer supplies its actual text, version and language, including unsaved
edits. Otherwise a bounded regular-file read captures exact UTF-8 text, preserving
BOMs and line endings. Invalid UTF-8, unpaired editor surrogates and files outside
the selected allowed roots are rejected. Canonical aliases are checked; multiple
open aliases of the same source fail instead of selecting an arbitrary buffer.
If buffers open or close during capture, the adapter retries once with the current
inventory. Repeated changes leave no current result.

The default extraction state is `unavailable`. Manifest file hints work for every
explicit language. An injected `SourceExtractor` consumes immutable captured text
and returns the existing core extraction type; the production Python parser is
still pending. Symbol and parameter requests must match the current extraction's
exact inventory and span. Parse errors clear current publications and return
`SourcePublicationError` with code `PARSE_ERROR` and immutable normalized bindings,
including the current source diagnostic. Old annotation scopes are never reused.

The adapter composes normalization, core intent merging, native role resolution
and `publishScopeRoles`, retaining the original client-owned handle. Before
publication it queries the native dependency guard, verifies saved selection and
dirty machine buffers, repeats canonical binding matching, and recaptures source
text. This catches source, model and binding-alias changes even when an event is
missed. Returned `published` outcomes include the normalized bindings for later
diagnostics and context consumers. Returned publications become historical after
an edit; request another publication to establish current context.

Document and literal file-watch events clear their root's current state. Target,
profile, session and workspace changes cancel pending work. Trust is checked at
admission and asynchronous boundaries. Disposal clears publications, removes
listeners and watches, and awaits actual extractor/query cleanup. It leaves the
shared coordinator and native session under their existing owners.

Ceilings are eight pending jobs, 1 MiB source text, 128 watched paths across roots,
32 roots and 256 open file documents for alias checks. Producer JSON is bounded
by the existing decoder. Callers may lower the configurable pending, source-byte
and watched-path ceilings. Watches remain bounded until root removal or disposal;
this slice adds no background scanning or automatic eviction policy.

E03 passes 25 adapter tests and the 392-case combined editor/C-view lane on Node
26.8.1 and 22.19.0. A real native-stdio scenario passes on each version, exercising
disk C hints, unsaved Python file hints, missed source/model edits and owned-session
recovery. Each version records 78 frames, 34 matched tool calls, 250,456 wire bytes
and two reaped children. These are `protocol_fixture` results under controlled
editor APIs, with diagnostic-only authority and unobserved runtime coverage.
The production server and actual editor host are not accepted by this evidence.

The checkpoint is `build/delegation/E03/run-r4uf1p12/handoff.json`. It preserves
the compiling failure that published disk context after a missed buffer-open
event, followed by the corrected final suite. Six package typechecks and contract
checks pass; schemas, dependencies and native inputs are unchanged.

```sh
npm run build:extension
node --test tests/unit/freshness/source-publication.test.mjs tests/unit/freshness/publication.test.mjs
cargo build -p fabric-cli
MEMDEV_SOURCE_PUBLICATION_TRACE_DIR="$(mktemp -d)" \
node --test tests/integration/freshness/native-source-publication.test.mjs
```

Use a fresh trace destination for each native run. The earlier coordinator-only
verification below remains historical evidence for that separate slice.

## Identity and publication

`publishScopeRoles(coordinator, input, verify)` composes the coordinator with the
production [core role resolver](core-roles.md). `input` is the existing
`ResolveScopeRolesInput`. Its configuration and selection retain their ownership;
its intent and machine metadata are copied before deferred execution. Query
method references are bound at submission. Native requests retain the original
client-owned snapshot object. A copied publication snapshot is provenance, not
a usable target-session handle.

`verify(signal)` must recapture the current workspace, profile, manifest revision,
source revision and native identity immediately before publication. Returning
the submitted identity without checking current state does not prove freshness.
It must reject on parse failure, unapplied machine edits or unavailable current
identity. General native verification includes the full dependency closure;
checking only the top-level design manifest or Verilog file is insufficient.

Identity comparison includes every source document field (URI, hash, origin,
document version, language and UTF-16 length), manifest URI/hash, workspace URI,
selected profile, native source URI/hash/kind/version, and snapshot
session/ID/fingerprint. The resolved scope must match the requested file, symbol
or parameter and its captured span. Output context, authority and coverage use
the pinned contract validators. Returned publications and their identities are
owned, deeply immutable copies.

Outcomes are `published`, `superseded`, or `failed`. Obsolete success and failure
both become `superseded`, with no current publication. A current resolver or
verification failure returns `failed` with its original error. Invalid input,
closed admission and exhausted pending/root capacity can throw synchronously.
These are scope results, not paginated `CodeContext` tool replies.

## Generations and lifecycle

Each root has a monotonic generation and independent entries keyed by source URI
and complete scope identity. Submitting replacement work clears that entry and
aborts its prior request. `invalidate(workspaceUri, reason)` advances the root's
generation and clears every retained entry before notifying pending work. Reasons
cover source, manifest, profile, machine, workspace, parser and unapplied-machine
events. Final identity mismatch also invalidates the root, even without an event.
Other roots retain their context.

Each asynchronous boundary checks cancellation, root identity, generation and
latest request ownership. A late result or error cannot overwrite or clear newer
context. Removing and reopening a root cannot revive its old requests. Abort
listeners may synchronously start replacement work; invalidation only cancels
the jobs it originally identified.

`current(currentIdentity, scope)` requires a newly captured identity. Passing an
old identity cannot establish that the external editor or filesystem is current.
Previously returned immutable publications may be retained as explicitly
historical values; invalidation removes them from the coordinator's current set.
The host must route events and stop submitting context while parsing or machine
state is unavailable. The coordinator does not infer those conditions itself.

Default ceilings are 32 roots, eight pending requests, 128 retained scopes,
256 KiB per publication and 4 MiB retained publication bytes. Bounded JSON
capture also applies the contract decoder's limits. Callers can lower ceilings,
not raise them. Rejection does not evict unrelated retained contexts. Removal
and close release retained capacity.

`close()` is idempotent, rejects admission, clears context, aborts pending work
and waits for its promises, including callback cleanup, to settle. Cancellation
alone does not count as settlement. Callback owners must bound their I/O and
honor cancellation; a callback that never settles keeps close pending. The
caller owns the native session. Cancelling an active request closes the
[CLI target client](../../packages/core/src/targetClient.ts). Open a new
session and resolve its handles to resume querying.

## Verification

```sh
npm test -- freshness
cargo build -p fabric-cli
MEMDEV_PUBLICATION_TRACE_DIR="$(mktemp -d)" \
node --test tests/integration/freshness/native-publication.test.mjs
npm run typecheck
npm run contracts:check
```

Choose a new trace directory for each run. The explicit integration lane fails if
the native fixture is absent; it never skips or substitutes canned replies.
`COMPUTWIN_BINARY` can override the default `target/debug/computwin` path.

Thirteen controlled tests cover out-of-order completion, all identity fields,
independent roots, pre-execution cancellation, final verification races,
reentrant invalidation, admission/retention bounds and actual callback cleanup.
Four native integration tests exercise exact compute/memory roles, handle
ownership, a source edit during final verification without a watcher event,
native stale-snapshot rejection and recovery, and input/callback capture before
deferred work. The source/model mutations touch only owned scratch copies.
Every native child is closed and its reaping checked.

All **174 tests** in the combined freshness, binding, observation, history-view,
contract and actual C-view lane pass on Node **26.8.1** and **22.19.0**. The four
native tests pass separately on both versions; all six workspace typechecks and
contract generation checks pass. No dependencies, lockfile, wire schemas,
generated shapes or native code changed. Only generated provenance metadata
needed refreshing for the new root test script.

Each Node version's native evidence contains 100 exact base64 frames, 40 tool
calls and 454,903 wire bytes. The traces retain initial/final inputs, the
independent entity oracle, outcomes, binary hash and cleanup receipts in
`build/publication-freshness/native-node26` and `native-node22`. These are marked
`evidence_kind: protocol_fixture`: they use the real typed client and
controlled native query fixture, not the unfinished
production server. Diagnostic-only authority and unobserved runtime coverage
remain unchanged.

Tests exposed pending-slot leakage on pre-execution cancellation, replaceable
limits, acceptance of an inherited-property configuration name, and cancellation
of work created by an abort listener. A further native regression published a
mutated hint under the original source/manifest identity; capturing inputs before
deferral fixes it. The compiling baseline and failing native transcript are
retained alongside the final checks in `build/publication-freshness/`. Initial
test-harness PID capture and invalid fixture-version mistakes are recorded
separately from product failures.

M05 remains in progress. The subsequent workspace-target slice adds selected
entry/manifest event routing, debounce, configuration reload and unapplied-edit
state; the dependency slice installs complete native file/directory watches.
Owned native re-resolution, machine views and E03 source publication are now
composed. Diagnostic collections and the bounded AI context tool still require
integration. The [historical C view](observation-view.md)
retains its explicit historical label. The prior installed VS Code host startup
abort remains unresolved; this slice does not establish real-host acceptance
or any complete milestone.

## Verified synchronous consumers (E12)

`SourcePublications.publish(request, { consume })` captures the callback before
deferral. It invokes that trusted synchronous callback inside the final verified
publication turn, with immutable captured text/source metadata, normalized
bindings and the retained scope publication. The callback must return `undefined`
and perform no asynchronous or deferred writes. Retaining its event does not
retain currentness after a source/model change.

`onDidInvalidate` reports the folder URI, selected workspace URI and reason.
It fires after the scope cache is cleared and before obsolete cancellation
callbacks run. This lets displays clear old findings without accidentally clearing
a replacement created by an old job's abort listener. The coordinator's internal
`onCleared` hook also fires when no scope entry exists yet, so the first parser
failure can invalidate a display.

For a parse error, old scopes/views are cleared first. Only that request stays
eligible for independent final source/native verification; a reentrant replacement
can still supersede it. The consumer then receives `kind: "parse_error"`, its
current identity and exact diagnostics. The promise retains its existing
`failed`/`PARSE_ERROR` outcome and no successful scope is cached. A display can
mint its replacement ticket synchronously in this callback after invalidation
clears the earlier pending ticket.

A throwing consumer removes only its own coordinator entry and triggers source
invalidation. Reentrant replacement survives; an obsolete request returns
`superseded`. Clearing observers run before cancellation, with cancellation in a
`finally` block so an observer exception cannot strand obsolete work.

Ten new cases bring the focused coordinator/source/projection/collection/
observation-activation lane to 87 passes on Node 26.8.1 and 22.19.0. The extended
native stdio workflow passes on both versions: four current consumer deliveries,
two withheld missed-edit results, 78 frames, 250,456 wire bytes and two reaped
children per version. Its fixture binary, model and independent oracle are
unchanged. Six package typechecks pass. This is controlled-host/native-fixture
evidence; diagnostic refresh, validation paging, activation and actual host
acceptance remain pending. Checkpoint:
`build/delegation/E12/run-ca5xwyfd/handoff.json`.
