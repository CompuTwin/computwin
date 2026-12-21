# Native dependency collection and editor watches

The M05 dependency slice connects complete native dependency discovery to the
[workspace target controller](workspace-targets.md). It watches consumed files
and captured directory membership, including catalog additions and deletions.
Dirty consumed files gate target access; a dirty directory member whose contents
were not consumed remains an ordinary source buffer.

## Collection contract

The core exports `collectMachineDependencies(input)` and
`recheckMachineDependencies(input, collection)` from
[config/dependencies.ts](../../packages/core/src/config/dependencies.ts).
The input supplies a successful resolve response, advertised native limits, a
`listDependencies(request, { signal })` callback, optional lower traversal limits
and cancellation. Each request retains the original client-owned snapshot object.
Returned collection metadata is detached and immutable; it cannot replace that
handle in later client calls.

Collection validates each page against the pinned v1 contract, request and
advertised limits. Every page must identify the same source, snapshot, authority
and coverage. Strict canonical ordering, unique identities and nonrepeating
cursors apply across pages. The terminal record count must equal the resolve
response's exact dependency count, even when page totals are omitted. Failure
returns no partial collection.

A complete ledger must include the resolved source file with the same digest
and an `entry` role. Directory entries require a matching directory summary,
membership digest and exact entry count. File and directory identities cannot
conflict. The collector checks consistency; the native service owns capture,
content digests and freshness.

Traversal admits at most 64 pages, 8,192 records and 8 MiB of decoded response
JSON. Page size defaults to the smaller native default or 500, capped by the
advertised maximum. Callers may lower the traversal ceilings. Recheck accepts
only an original collection returned by the collector, makes one page-size-one
native query, and compares the known fields of its first record and continuation
with the collected ledger. Additive output fields are tolerated. Native stale
errors retain their frozen error payload. This small query invokes native
freshness validation; it does not locally recalculate the dependency closure.

## Installation and invalidation

The production composition method is:

```ts
const target = targets.selected(folderUri);
if (!target) throw new Error("Select and save the target first.");
const dependencies = await targets.trackMachineDependencies(folderUri, target, {
  machine, // successful resolution with this client's original snapshot handle
  nativeLimits: client.capabilities.limits,
  queries: {
    listDependencies: (request, options) =>
      client.call("computwin_list_dependencies", request, options),
  },
  signal,
});
```

The exact current target object is required. Copied or obsolete targets and a
different native source URI are rejected before querying. Installation captures
caller values and callback references before waiting, gates target access and
clears current publication. It canonicalizes all file/directory paths, checks
their filesystem kind and confines them to the selected configuration's allowed
roots. A symlink alias cannot silently replace a canonical dependency URI.
The manifest and selected machine path are revalidated before candidate watches
are created; both are checked again after the final native query.

Candidate watches are active during the final query. Matching filesystem or
document events invalidate the root and abort installation. Existing watches
stay active until success. Cancellation disposes candidates immediately, even
if a query takes longer to finish; failed or obsolete work cannot replace the
prior subscriptions. Final dirty-buffer checks keep the target unapplied when
necessary. A returned collection means installation completed, not that the
editor has a current native model or publishable code context.

Successful file/directory watch knowledge survives saved configuration reloads
for the same workspace, manifest revision, profile and canonical machine URI.
Changing that scope drops the old dependency set. Retained paths are only
invalidation knowledge; they retain neither query callbacks nor native handles.
Shared catalog events invalidate each consuming root. The later
[owned resolution slice](machine-resolution.md) connects native re-resolution
and reconnect ownership, and adds a native recheck after final launch recapture.

At most eight dependency installations may be pending. Cancelled callbacks
continue occupying their slots until their actual promises finish.
`settled()` includes that cleanup. The complete watch set, including manifest,
entry, aliases and membership directories, must fit the existing 128-input and
128-base ceilings. It is never truncated to fit. Filesystem notifications do
not replace native request-time checks or final editor/source verification, and
installation does not promise an atomic filesystem snapshot.

## Verification and limits

The freshness lane has **59 tests**: 13 collector tests, 16 dependency-installation
tests and the prior 30 publication/target tests. The new cases use hand-enumerated
dependency pages, real temporary files and a controlled VS Code API. They cover
malformed/incomplete pages, directory ledgers, immutable metadata, original
handles, dirty consumed files and aliases, shared catalogs, profile changes,
late queries, cancellation, admission limits, confinement and failed watchers.

The combined binding/observation/history/contracts/C-view regression lane passes
**220 tests** on each of Node **26.8.1** and **22.19.0**. Six native MCP scenarios
also pass separately on each version. The new native scenario installs the real
fixture's one-file dependency ledger, rejects an old snapshot, rejects a model
change between collection and final query, then recovers after fresh resolution.
It exercises the production collector, controller and typed stdio client.
Directory and multipage installation are covered by controlled replies; this
native fixture has no imported catalog directory.

```sh
npm test -- freshness
npm run typecheck
npm run contracts:check
COMPUTWIN_NATIVE_FIXTURE_REPO=/private/tmp/memdev-worker-observation-2e5ubui3/racktwin \
MEMDEV_PUBLICATION_TRACE_DIR="$PWD/build/dependency-watching/new-native-run" \
node --test tests/integration/freshness/native-publication.test.mjs
```

Each final native run records 170 base64 frames, 70 tool calls and 696,157 wire
bytes in `build/dependency-watching/native-final-node26` or `native-final-node22`, with input,
oracle and binary hashes, outcomes and reaped children. Evidence remains
`protocol_fixture`, `diagnostic_only` and `runtime: not_observed`.

The compiling collector baseline passed 11 tests and failed one: a changed
membership digest under an unchanged record identity escaped final recheck.
The fix compares known record contents. A second compiling regression found
that retargeting the configured machine symlink during the final query admitted
the old canonical source. Re-resolving the configured path after that query now
rejects the mismatch even without a watcher event. Initial compilation and malformed test
fixtures are recorded separately and are not behavioral evidence. Checks,
baseline source, transcripts and hashes are retained in
`build/dependency-watching/handoff.json`. All six workspace typechecks and
generated-contract checks pass.

M05 remains in progress for native re-resolution/reconnect, diagnostics and
current AI context. Native launch/settings/provider composition and production
service integration are still pending. Actual VS Code host acceptance remains
unverified after the prior macOS startup abort; it was not relaunched for this
slice. No native source, contract shapes, npm dependencies, lockfile or C producer
changed, and no milestone completion is claimed.
