# CompuTwin hardware tree

The Explorer now includes **CompuTwin Hardware**. Select a saved target, configure
the explicit CLI target launch, then run
**[CompuTwin: Resolve Machine](machine-resolution.md)**. Expand a workspace and an
entity kind to browse the resolved model. Merely opening the view or choosing a
target starts no process.

The first view groups devices, fabric ports, internal components, internal ports,
physical cables and service resources. These are catalog groups, not inferred
hardware containment. No `owner_path` filter or path-prefix inference is used.
Internal entities remain visible independently of other CompuTwin viewers.
Unsupported kinds and unmodeled internal topology have explicit labels.

Entity labels come from native replies. Their descriptions show exact structured
identities, including owner and resource scope. Tree keys combine workspace,
profile and canonical native identity, so two components named `memory` in
different owners remain distinct. Keys survive a same-profile refresh; old node
objects lose access as soon as the session changes.

Plain-text tooltips retain native authority, policy satisfaction, internal and
runtime coverage, source revision, snapshot fingerprint and source references.
The view does not interpret a physical cable as forwarding reachability or
invent unknown capacities. Selecting an entity now opens its
[read-only detail document](machine-details.md) with exact properties and evidence.
[Source navigation](machine-sources.md) and [relation browsing](machine-relations.md)
use retained current reports. Reference text is not executable Markdown.

## Paging and freshness

[MachineTree](../../packages/extension/src/machineTree/tree.ts) consumes sessions
owned by [WorkspaceMachines](../../packages/extension/src/machines.ts). It never
resolves or replaces a native process itself. Workspace, selected-target and
machine-session changes clear the affected root's pages. Ordinary code edits do
not invalidate a machine catalog. Untrusted and virtual workspaces cannot browse.

Each kind loads lazily. Expand **Next page** for a continuation; native opaque
cursors stay private to the provider. Page requests preserve the original
client-owned snapshot object. Replies must match the resolved source, snapshot,
authority and coverage, as well as the requested kind and page size. Cross-page
ordering, duplicate entities, repeated cursors and changing totals are rejected.
Missing pages or exhausted limits never become a complete empty catalog.

Before returning a new or cached page, the provider checks the selected saved
inputs, performs a final native dependency query and checks the selected inputs
again. Actual source changes missed by watcher events therefore cannot pass the
tested final-query boundary. This is bounded request-time evidence, not an atomic
filesystem snapshot. A tree already on screen refreshes on the registered input
events; reopening a cached page rechecks native freshness.

Pages retain at most 50 entries per request, further bounded by the native
advertisement. Each workspace retains at most 64 pages, 4,096 entities and 4 MiB
of entity replies. There are at most 32 roots and eight pending page reads.
Cancelled work retains admission until its promise finishes. Limits are explicit
in the view; no silent eviction or invented counts occurs.

Errors clear accepted pages and ask for a fresh machine resolution. Cancelling
an in-flight target-session request can close the shared owned connection; the provider
rechecks identity after cancellation and reentrant event listeners before
publishing an error row. It cannot attach an old failure to a new session. The
extension's deactivation hook disposes the view and awaits pending work alongside
owned-client cleanup.

## Verification

```sh
npm test -- machine-view
npm run typecheck
npm run contracts:check
COMPUTWIN_NATIVE_FIXTURE_REPO=/private/tmp/memdev-native-uri-e1uikn8m/computwin \
MEMDEV_MACHINE_TREE_TRACE_DIR="$PWD/build/machine-tree/new-native-run" \
node --test tests/integration/machine-view/*.test.mjs
python3 scripts/check_design_plan.py
```

Use a new trace directory. The native executable is the existing restricted query
fixture, with two embedded models and diagnostic-only authority. It is not the
production R07 service. No native code, executable, model or oracle changed here.

Twenty-eight controlled view tests pass, including concurrent cancellation and a
reentrant error listener. They join the previous 257 editor regressions for
**285 passing tests on Node 26.8.1 and 22.19.0**. The six workspace typechecks and
generated-contract check pass. Contract generation changes only the root
`package.json` provenance hash for the added test command; the lockfile and all
generated type/schema outputs remain unchanged.

Two new native scenarios use production target, owner, tree and client classes
under controlled VS Code APIs. A two-entry page ceiling exercises real native
cursors across 12 catalog pages. All 21 entities match the independent oracle,
including four internal components and separately scoped resources. Actual saved
byte changes refresh the tree after the old child exits. A second scenario edits
native input bytes after a list reply without a watcher event: the final check
returns `STALE_SNAPSHOT`, the page is withheld and explicit resolution recovers.

Together with the previous nine native scenarios, each Node version passes
**11 scenarios**, records **425 complete frames, 165 tool calls and 2,081,931 wire
bytes**, and verifies all **19 children reaped**. Evidence, baseline failures,
final results and source/artifact hashes are in `build/machine-tree/handoff.json`.
The initial native test harness read a PID getter after closure had cleared it;
final runs capture PIDs at launch and verify them at replacement and cleanup.

M04 remains in progress. [Native relation browsing](machine-relations.md) now
pages explicit records and opens verified related entities. Detail
documents and property rendering are covered by the [detail slice](machine-details.md);
[source navigation](machine-sources.md) now opens verified referenced files within
the selected roots. External artifact policy remains pending. Actual VS Code
host rendering and interaction remain unverified: the prior host launch aborted
before its receipt and was not relaunched here. Production R07 integration,
current diagnostics/AI tools, packaging and full native acceptance remain open.
