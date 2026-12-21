# Workspace target selection and editor invalidation

The extension now contributes **CompuTwin: Select Target**. In a filesystem
workspace, choose a folder and a profile from its saved `memdev.json`. Each folder
retains its own choice in VS Code workspace state. Opening a workspace containing
`memdev.json`, or invoking a contributed command, activates the extension.

A status-bar item follows the active editor's workspace. It names the selected
profile and shows loading, error or unapplied-input state when appropriate.
Clicking it opens the target picker. The selection resolves the configured file
path through the existing [configuration loader](core-configuration.md). It does
not parse the machine, start a native process or establish native model validity.
The tooltip explicitly distinguishes selection from native resolution.

Build with `npm run build:extension` and launch the repository's
development configuration. Actual host acceptance is
still unverified because the installed VS Code application aborts during startup.
The command can also take an explicit choice:

```ts
await vscode.commands.executeCommand("memdev.selectTarget", {
  workspaceUri: folder.uri.toString(),
  profile: "primary",
});
```

The URI must identify an open filesystem workspace. Untrusted workspaces create
no target watchers and cannot select a target. Virtual workspaces are unsupported.
The core's strict manifest parsing, root confinement and symlink-base rules still
apply; this slice introduces no implicit symlink-base preference. An absent saved
profile produces an error instead of falling back to another target.

## Events and current context

The [workspace controller](../../packages/extension/src/configuration.ts) owns
target state and the [publication coordinator](publication-freshness.md).
Source document open/change/save/close events invalidate published context in
the affected root, regardless of language. Unsaved source remains eligible for
future editor-buffer capture. This slice does not extract those hints itself.

Changes to the manifest or selected machine entry immediately clear target
access and current publication, then debounce saved configuration reloads by
100 ms. Dirty manifest/machine documents produce an **unapplied** state; the
extension does not save them. Save or document disposal rechecks saved inputs.
Dirty symlink aliases are checked against canonical paths. Unknown aliases are
resolved asynchronously; consumers must still recheck current editor inputs
before native resolution and final publication.

Invalid saved manifests, missing profile paths and removed profiles clear
selection. Repair reloads the explicit profile. A manifest changed while a picker
is open also clears known-stale context, even without a filesystem notification.
Request epochs reject obsolete reloads and late picker results. Persistence
writes are serialized so an older delayed write cannot overwrite the latest
choice. Loading state contains no old machine URI paired with a new profile.

`selected(folderUri)` returns a captured configuration, owned profile selection
and canonical machine URI only in selected state. This is cached selection, not
a freshness proof. Native composition must recapture dirty inputs, revalidate
the full native dependency closure and perform the publication coordinator's
final identity check. No current `CodeContext` tool is exposed yet.

## Watching and cleanup

The [input watcher set](../../packages/extension/src/watchers/inputs.ts) groups
literal file URIs by parent directory and uses a simple `*` pattern. Event paths
are filtered against the intended inputs, so punctuation in a filename never
becomes a glob. It also supports direct directory-membership events, including
new and deleted entries. The controller initially supplies the manifest and
machine entry paths. Its [dependency installation method](dependency-watching.md)
now collects all native pages and installs consumed file/directory watches for
the exact current selection, after confinement and native freshness checks.
Retained dependency paths survive reloads of the same manifest/profile/machine;
dirty consumed dependencies and their aliases gate selection. Directory members
without consumed-file records do not become machine content merely by membership.

Watcher replacement is transactional: a failed candidate is disposed and the
previous subscriptions survive. Every candidate has a distinct identity, so a
queued event from a failed or superseded set cannot affect a later replacement.
Workspace removal disposes its watchers and timer before retiring publication
state. Extension disposal removes document/workspace listeners and status UI,
prevents late work from committing, and closes publication admission.

The controller admits 32 roots, eight concurrent selection operations and 32
saved configuration reloads overall. Each root coalesces reload requests while
one read is pending, retaining only the newest requested epoch. Alias probes are
deduplicated and limited to 256 concurrent paths; dirty-input checks examine at
most 256 dirty documents. A watcher set admits at most 128 input paths and 128
base directories. Eight dependency installations may be pending; cancelled
callbacks retain admission until actual cleanup finishes. Limits fail visibly
instead of silently omitting an input.

Filesystem notifications are an invalidation aid. They are not a replacement
for request-time freshness. The implementation uses the pinned VS Code 1.102
declarations; API behavior was checked against the official
[watcher and document API](https://code.visualstudio.com/api/references/vscode-api#workspace.createFileSystemWatcher)
and [workspace trust guide](https://code.visualstudio.com/api/extension-guides/workspace-trust).

## Evidence and remaining integration

```sh
npm test -- freshness
npm run typecheck
npm run contracts:check
cargo build -p fabric-cli
MEMDEV_PUBLICATION_TRACE_DIR="$(mktemp -d)" \
node --test tests/integration/freshness/native-publication.test.mjs
MEMDEV_VSCODE_EXECUTABLE='/Applications/Visual Studio Code.app/Contents/MacOS/Code' \
npm run test:extension -- targets
```

The original 30-test freshness lane includes 17 target/event/watcher tests and the
previous 13 publication tests. Tests operate on real temporary files through a
controlled VS Code API. They cover multi-root persistence, source and machine
buffer policy, symlink aliases, manifest failure/repair, late picker and write
races, disposal, literal path matching and queued watcher events. A delayed
actual manifest-open call verifies reload coalescing.

The original **191 tests** in the combined freshness, binding, observation, history-view,
contract and actual C-view lane pass on Node **26.8.1** and **22.19.0**. All six
workspace typechecks and generated-contract checks pass. Five native integration
tests pass separately on both versions. The added scenario composes this
controller with the CLI target client (`computwin target session`) and controlled native-query fixture:
source edits clear context, machine edits gate selection, and saved model changes
reject an old native snapshot before fresh resolution recovers.

Each final native run retains 131 base64 frames, 53 calls and 573,578 wire bytes,
plus input/oracle/binary hashes, outcomes, target-state notes and child-reaping
checks in `build/workspace-targets/native-node26` and `native-node22`. These remain
`protocol_fixture` evidence, with controlled editor events and diagnostic-only
native authority. They do not establish production-server or real-host behavior.

Tests found and fixed five failures: unrelated-root invalidation; an old machine
URI displayed under a pending new profile; queued events from failed watcher
candidates; known-stale context surviving a picker-time manifest change; and
overlapping configuration reads after repeated events. Compiling baselines,
failing assertions and final evidence are retained in `build/workspace-targets/`.

The real `targets` host lane now requires six completed assertions and a
receipt. Its attempt exited with `SIGABRT`, PID 60553, during macOS
`_RegisterApplication`, before the receipt. Launch evidence is in
`build/extension-host/targets-GqGhgr/`; the matching crash summary is in
`build/workspace-targets/host-crash-summary.json`. E08 subsequently verified that
Launch Services and WindowServer lookups are denied (`1100`) in this execution
environment, while the same Code binary runs in Node mode. This strongly supports
an environment startup blocker before activation. The diagnostic evidence was
a local record and was not kept.
Real-host acceptance remains blocked; the unchanged GUI launch was not repeated.

The subsequent [dependency slice](dependency-watching.md) raises the freshness
lane to 59 tests and the combined lane to 220 on each Node version. Six native
target-session scenarios pass on each version, including dependency installation and native
stale checks during collection and final verification. Its separate transcripts
and checks live in `build/dependency-watching/`. This host was not relaunched.

The subsequent server-provider slice (historical `server-provider.md`, since superseded by
direct `computwin target session` CLI launches) added explicit native
launch settings and host target registration. It brought freshness to 74 tests and
the combined lane to 235 on each Node version, with seven native scenarios.
The [owned resolution slice](machine-resolution.md) then connects the command,
re-resolution, disconnect handling and awaited child cleanup. M03/M05 still
require production native integration, diagnostic collections, current AI context
and real editor-host acceptance.
Historical C observation reports retain their original evidence labels. This
target-selection slice changed no dependencies, lockfile, contract shapes, C
producers or native source files; the later provider slice records its separate
native URI fix.
