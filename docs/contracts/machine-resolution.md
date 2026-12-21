# Extension-owned machine resolution

The extension now contributes **CompuTwin: Resolve Machine**. Select a saved
profile with **CompuTwin: Select Target**, configure the explicit CLI executable and
arguments (originally documented in the retired `server-provider.md`, now configured for `computwin target session`), then
resolve. The command uses the active editor's filesystem workspace, the only
open root, or an explicit workspace picker. It shows cancellable progress.

```ts
const receipt = await vscode.commands.executeCommand("memdev.resolveMachine", {
  workspaceUri: folder.uri.toString(),
});
```

The receipt includes the profile, native resolution, server identity and feature
flags. Its snapshot is detached data, not a handle usable by another target client.
Native authority and runtime coverage retain their original values. This command
does not perform code extraction or claim runtime memory observation.

Activation, launch-setting changes and target selection remain idle until an
explicit resolve first activates that root's machine session. After that, saved
machine/dependency changes, profile changes and relevant launch-setting changes
refresh it automatically. Ordinary source edits invalidate source context without
restarting the native machine. Dirty machine inputs remain unapplied; no input is
automatically saved. Untrusted and virtual workspaces cannot resolve.

Status tooltips describe resolution, native evidence, unavailable connections and
refresh failures. Unexpected child exit immediately clears retained ownership
and current publication; the next explicit resolve reconnects. There is no
unbounded automatic restart loop. Saved-input changes can also trigger recovery.

## Ownership and freshness

[WorkspaceMachines](../../packages/extension/src/machines.ts) owns one native
connection per explicitly activated root. Every refresh clears the old result,
cancels superseded work, waits for child cleanup, then starts a replacement using
the [shared launch descriptor](../../packages/extension/src/serverLaunch.ts).
The provider's host-managed definitions and processes have independent ownership.
An extension-owned connection never accepts another client's snapshot objects.

Resolution rechecks the exact selected profile, saved manifest, canonical machine
path and dirty consumed inputs before launch. It calls the native resolve tool,
collects the complete dependency ledger and installs its confined watchers through
[WorkspaceTargets](workspace-targets.md). The original client-owned snapshot is
preserved across every query.

Launch recapture awaits filesystem work. After it finishes, the owner performs
another native dependency recheck and a final selected-target/dirty-input check.
A model changed during that interval cannot be retained just because a watcher
event was missed. The saved path, settings generation and root lifetime must
still match. These checks establish bounded request-time evidence, not an atomic
filesystem snapshot or a promise that a later query is current.

`current(folderUri)` exposes cached ownership to future tree/context consumers.
They must still query native freshness and verify actual source revisions before
publication. It is not a replacement for the publication coordinator's final
identity checks. The [hardware catalog tree](machine-tree.md) now consumes these
leases with its own final checks, as do the [native detail documents](machine-details.md)
and [source navigation](machine-sources.md). Opening a clean canonical machine
input preserves its owned session; navigation still rechecks native freshness.
Diagnostic collections and current AI context are still pending.

At most 32 roots and eight pending resolutions are retained. Cancelled requests
occupy admission until their real promises and cleanup finish. Reentrant state
listeners cannot overwrite newer work or bypass cleanup. A close failure is
reported and prevents another process from starting in that root. Existing
dependency page/byte/watch limits remain in force.

`CompuTwinClient.onDidClose` observes logical closure and handle invalidation once;
its notification can precede child exit. The owner separately awaits `close()`.
Observers can unsubscribe, and a throwing synchronous observer cannot interrupt
shutdown. VS Code's exported `deactivate()` hook awaits all owned sessions; the
CommonJS bootstrap forwards that promise. Synchronous disposable callbacks also
start cleanup, which remains included in the awaited hook.

## Verification

```sh
npm test -- freshness
npm run typecheck
npm run contracts:check
COMPUTWIN_NATIVE_FIXTURE_REPO=/private/tmp/memdev-native-uri-e1uikn8m/computwin \
MEMDEV_PUBLICATION_TRACE_DIR="$PWD/build/machine-resolution/new-native-run" \
node --test tests/integration/freshness/*.test.mjs
python3 scripts/check_design_plan.py
```

The native command requires the existing built query fixture and a new trace
directory. It admits its two embedded models and advertises `test_fixture` with
diagnostic-only authority; it is not the production R07 executable.

Twenty-two controlled owner tests join the previous 74 freshness cases. The
combined editor/bindings/observations/contracts/C-view lane passes **257 tests**
on both **Node 26.8.1 and 22.19.0**. Each version also passes **44 client/adapter
and native-fixture tests**, **55 dogfooding tests** and **nine native integration
scenarios**. All six workspace typechecks and generated-contract checks pass.

The new native scenarios use actual activation and command code with controlled
VS Code APIs and real `computwin target session` subprocesses. They resolve two independent roots,
inspect the hand-authored `alpha.host` oracle, reject a detached command handle,
refresh actual saved bytes, kill only the captured owned child to test unexpected
exit, reconnect and verify deactivation cleanup. An independent definition
consumer remains usable after extension deactivation.

A second scenario edits actual machine bytes during final launch verification
without delivering a watcher event. The compiling baseline incorrectly accepted
the old snapshot. The final native recheck now returns `STALE_SNAPSHOT`; the old
child is reaped and fresh resolution recovers. A separate controlled regression
covers a buffer becoming dirty at the same boundary. Another regression fixes
automatic refresh failures leaving only a generic settings-change message.

Each final native run records **299 complete frames, 112 tool calls and 1,614,392
wire bytes**, with all **15 children reaped**. Exact frames, source/oracle/binary
hashes, command outcomes, compiling baselines and final results live under
`build/machine-resolution/`; `handoff.json` verifies their hashes.

The extension consumes the workspace CLI target client (`@memdev/core` `targetClient`). The
lockfile changes only that workspace entry. Contract regeneration updates only
root manifest/lockfile provenance hashes; types, schema registry, fixture shapes,
bundle identities and native sources are unchanged.

## Remaining acceptance

M02/M03/M05 remain in progress. Production R07 composition, verified confinement
arguments and external reference-root configuration still need integration.
Current source publication, diagnostics and AI tools remain separate work.
[Related-entity navigation](machine-relations.md) now uses the owned session.
Actual editor-host trust, provider discovery and remote/multi-root
behavior require receipt-checked host tests. The installed host previously
aborted before its receipt and was not relaunched here.

The native candidate, binary, fixture and oracle retain the prior
file-URI slice identities. No Rust code changed. Its
main-tree integration and full native gates remain pending; the recorded cluster
DNS and TLC socket restrictions are not converted into passes by these tests.
