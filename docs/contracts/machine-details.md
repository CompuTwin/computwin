# Native entity detail documents

Select an entity in **[CompuTwin Hardware](machine-tree.md)** to open its native
detail report in a read-only editor preview. Resolve the selected workspace's
machine first using **[CompuTwin: Resolve Machine](machine-resolution.md)**.

The report shows the exact scoped entity, native label, source revision,
snapshot/session identity, authority, policy satisfaction and model/runtime
coverage. Known properties preserve their exact values and units, including
unsigned 64-bit decimal strings. A known `0` or `false` stays known. Unknown
properties show the native reason, such as `unknown (not_modeled)`; missing RAM
capacity is never formatted as zero.

A detail states each of its evidence entries once; each known property names
its modeled or derived evidence (source references and any derivation method)
by index, and the report prints that entry under the property. Entity references retain native selectors
and optional UTF-16 spans as data. Related relation counts are labeled as not
loaded. [Open Source Reference](machine-sources.md) now navigates to verified
referenced files within the selected roots. [Browse Relations](machine-relations.md)
loads bounded native relation pages and supports exact related-entity navigation.
The report does not invent line mappings or interpret physical cables as forwarding paths.
Text is escaped and rendered as plain text, without executable Markdown.

## Ownership and publication

[MachineDetails](../../packages/extension/src/machineDetails/documents.ts) accepts
current entity nodes issued by the tree, or verified related identities from a
retained [relation page](machine-relations.md). Copied nodes, group nodes, arbitrary
workspace/entity objects and obsolete selections cannot authorize inspection.
The internal `memdev.openMachineDetails` command is invoked by the tree and hidden
from the command palette. Native snapshot objects stay inside the original
extension-owned client; serialized command receipts are not native handles.

The controller verifies selected saved inputs, calls native inspection, checks
the returned entity and all machine metadata, then opens a virtual document
containing only a loading message. After that asynchronous open, it rechecks
native dependencies and the selected inputs. Only then does it publish the
properties and show the document. Reentrant content-change callbacks and changes
during the editor's show operation cannot return a successful obsolete receipt.

Machine/target changes, dirty consumed inputs, root removal and session closure
replace open reports with an unavailable message. Old properties are removed;
reopen the entity from the refreshed tree for new evidence. Ordinary program
source edits preserve the machine report. Freshness is bounded request-time
evidence, not an atomic filesystem snapshot. Already open reports use registered
input/session events for invalidation; their content provider does not issue a
native query for each text read.

At most 20 documents or pending document reservations, eight pending inspections,
512 KiB per report and 4 MiB of retained content are admitted. Closing a document
releases its content and cancels its pending request. Failed open/show operations
drop their retention so invisible failed documents cannot exhaust capacity.
Cancelled promises retain admission until they actually settle. Deactivation
clears the reports and awaits pending work alongside tree and machine cleanup.

## Verification

```sh
npm test -- machine-view
npm run typecheck
npm run contracts:check
COMPUTWIN_NATIVE_FIXTURE_REPO=/private/tmp/memdev-native-uri-e1uikn8m/racktwin \
MEMDEV_MACHINE_DETAILS_TRACE_DIR="$PWD/build/machine-details/new-native-run" \
node --test tests/integration/machine-view/native-details.test.mjs
python3 scripts/check_design_plan.py
```

Use a new trace directory. The built native executable is the existing restricted
query fixture, with diagnostic-only authority and runtime `not_observed`. It does
not establish production R07 support for arbitrary machines.

At the detail checkpoint, 21 new tests joined 28 tree tests. The combined editor lane passed
**306 tests on Node 26.8.1 and 22.19.0**. The six workspace typechecks and generated
contract check pass. The initial build required an explicit missing-property
guard for the generated optional property type; final evidence uses the corrected
successful build. No contract shapes, generated metadata, dependencies, lockfile,
native sources or native binary changed.

Two new scenarios exercise actual activation, tree commands, the detail provider
and real native MCP subprocesses under controlled VS Code APIs. The
[hand-authored detail expectations](../../tests/integration/machine-view/details.expectations.json)
pin the native fixture revision and independently specify unknown RAM, scoped
identities, PCIe generation/lanes, maximum unsigned 64-bit service capacity and
an unknown fabric resource. Native replies and displayed reports match these
facts. Actual saved-byte changes clear old documents and refresh the machine
after the old child is reaped.

A second scenario changes actual model bytes during document opening without
delivering a watcher event. The native final query rejects `STALE_SNAPSHOT`, no
properties are published or shown, and fresh resolution recovers. Exact document
content changes are recorded alongside the wire frames.

Together with the previous 11 native scenarios, each final Node run passes
**13 scenarios**, records **543 complete frames, 214 tool calls and 2,548,129 wire
bytes**, and verifies all **23 children reaped**. Test commands, failures, final
results and hashed artifacts are retained in `build/machine-details/handoff.json`.

The subsequent [source-navigation slice](machine-sources.md) brought the combined
runs to 334 editor tests and 15 native scenarios per Node version. The
[relation slice](machine-relations.md) now adds paging, related inspection and
pinned navigation, with 367 editor tests and 19 native scenarios per version.
M04 remains in progress. External artifact navigation and actual VS Code host
interaction still need acceptance. The installed host's
earlier startup abort remains unresolved and was not retried here. Production
R07, current diagnostics/AI tools, native main integration, full native gates and
local packaging remain open.

## Native package core quantities

An internal CPU package may expose `core_count` as a known nonnegative integer
quantity from its captured component specification, with source evidence. An
absent count remains unknown. A count does not create CPU/core/thread identities,
NUMA memberships, OS processor numbers, affinity or observed runtime capability.
Clients needing individually addressable processors require those exact modeled
identities separately.
