# Native relation browsing

Open a current [entity detail document](machine-details.md), then run
**CompuTwin: Browse Relations**. The read-only relation report shows one native
page at a time. **CompuTwin: Next Relation Page** replaces that page in the same
document. The report includes its subject, direction filter, record range,
inspected incident count and whether another page exists.

Use **CompuTwin: Open Related Entity** to select an identity referenced by the
current page and open its native detail report. **[CompuTwin: Open Source
Reference](machine-sources.md)** opens the current page's verified evidence
references within the selected roots. These commands are available from the
corresponding editor title and command palette.

Relation reports, related detail reports and source navigation use pinned editor
tabs. Opening a source does not replace the report whose retained context
authorizes navigation.

## Explicit model facts

The report preserves all seven native relation kinds:

| Kind | Displayed facts |
| --- | --- |
| `internal_link` | Owner, exact internal endpoints, direction, medium and service resources |
| `fabric_binding` | Exact internal port and fabric port, with their explicit owner |
| `fabric_link` | Fabric endpoints, direction, medium, resources and explicit physical segment IDs |
| `fabric_transit` | Explicit modeled transit endpoints and resources |
| `physical_cable` | Cable identity, connector identifiers and each mapped port or explicit unmapped state |
| `logical_internal_link` | Link identity, the two fabric-port endpoints, direction and service resources |
| `cable_assembly` | Assembly identity, each terminal's role and state, the authored bind and lane port paths of mated terminals with each mapped port or explicit unmapped state, segment cables of spliced terminals, member cable IDs and medium |

Every record retains its canonical identity, modeled or derived evidence,
derivation method when present, and native source references. Report metadata
includes source hash, session/snapshot identity, fingerprint, authority, policy
satisfaction and model/runtime coverage.

The related-entity picker uses exact native endpoint identities, link/transit
resources, physical cable identities and explicitly named logical-link segments.
It deduplicates identities and excludes the page's subject. A connector without
a mapped port remains unmapped; its spelling does not become an invented port.
Native inspection can open a referenced entity even when its tree page has not
been loaded.

A logical link may name a segment that has no materialized cable entity. Native
`ENTITY_NOT_FOUND` then produces one error and no fabricated detail report. The
relation page remains available only after another native freshness check
succeeds. Other stale or invalid query failures make the page unavailable.

An empty native result is shown as no explicit incident relations. Neither
adjacency, a fabric binding nor a cable establishes forwarding reachability,
measured bandwidth or observed runtime placement.

## Ownership and publication

[MachineRelations](../../packages/extension/src/machineDetails/relations.ts)
uses the existing extension-owned machine lease and the original client-owned
snapshot handle. Opening a relation report requires a current retained detail;
arbitrary objects, copied picker items, foreign documents and obsolete reports
cannot authorize a query. Picker display mutations cannot redirect the selected
native identity.

Queries request both incident directions. Responses must match the subject,
snapshot, source, authority and coverage. Each page is validated against the
contract and native limits. The controller reconciles all pages with the
inspection's incident count and rejects duplicated or backward identities,
repeated cursors, count disagreements and incomplete terminal pages.

Only a loading message is visible while a page is fetched and its virtual
document opens. Final native dependency and selected-input checks precede
publishing relation records. Related navigation checks freshness before and
after the picker, then uses the normal verified detail publication path.

A relation report retains its own context after its originating detail closes.
Changing the owning target, machine session or consumed inputs invalidates it.
Closing the relation report cancels its requests and releases its retained page.
Picker cancellation leaves an otherwise current page intact. Disposal cancels
pending work and waits for actual settlement.

These are bounded request-time checks. Already-open reports rely on the existing
input/session invalidation events; their content provider does not run a native
query on every text read.

## Limits

| Resource | Ceiling |
| --- | --- |
| Native page size | 50 records, lowered to the server's advertised maximum |
| Traversal | 64 pages and 4,096 records |
| Cumulative response bytes per traversal | 4 MiB |
| Open relation documents | 20 |
| Rendered text per document | 512 KiB |
| Total retained relation report text | 4 MiB |
| Pending relation requests | 8, with one per report |
| Related identities per picker | 256 |

The report retains the current page plus bounded traversal metadata. A failed
continuation clears the old records instead of presenting a partial catalog as
complete. Reopen relations from current details to retry. Cancelled native work
keeps its admission slot until it settles. These limits do not claim a complete
heap or native-process memory bound.

## Verification

From the editor repository, with the existing restricted native fixture:

```sh
npm test -- machine-view
COMPUTWIN_NATIVE_FIXTURE_REPO=/private/tmp/memdev-native-uri-e1uikn8m/racktwin \
MEMDEV_MACHINE_RELATIONS_TRACE_DIR="$PWD/build/machine-relations/new-native-run" \
node --test tests/integration/machine-view/native-relations.test.mjs
npm run typecheck
npm run contracts:check
python3 scripts/check_design_plan.py
```

Use a new trace destination. The completed chunk adds 32 relation tests and one
source preview-tab regression, bringing tree/detail/source/relation coverage to
110 tests. The combined editor lane, including actual C artifact views, passes
**367 tests on Node 26.8.1 and 22.19.0**. All six package typechecks and the
generated-contract check pass.

Four new real-stdio fixture scenarios cover 24 hand-authored incidence cases,
14 unique relations across 33 catalog pages, exact scoped related inspection and
source navigation. Actual model edits during report opening or the related
picker are rejected without a watcher event. The missing-segment case preserves
the valid relation and its provenance.

The final combined native lane passes **19 scenarios per Node version**. Relation
scenarios instantiate the production controllers and client under controlled
editor APIs; they do not call actual extension activation. Other existing
scenarios cover activation under those controlled APIs. None establishes real
VS Code host interaction.

Local V01 and V02 handoff records covered focused verification and the four
native relation scenarios; they, the complete checkpoint and its commands and
transcripts were local and were not kept.

M04 remains in progress. The [external generated-artifact policy](machine-sources.md)
and actual VS Code host acceptance remain open. The native executable used here
admits only its two embedded model fixtures and retains diagnostic-only authority
with runtime `not_observed`. Production R07, native main integration, full native
gates, current diagnostics/AI context and local packaging retain their own
acceptance requirements.
