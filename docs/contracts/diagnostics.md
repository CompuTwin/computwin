# Diagnostics

The [pure projection](../../packages/extension/src/diagnostics/projection.ts)
converts captured binding and native findings into immutable diagnostic data and
a plain-text report. It does not register VS Code Problems, open source files or
start a native process. E10 covers this conversion. E11 supplies the
collection/report sink below; E04 connects activation, current source publication
and bounded native validation refresh.

## Input and output

| Function | Input | Result |
| --- | --- | --- |
| `bindingDiagnosticFindings` | Contracted binding diagnostics and referenced declarations | Findings retaining every available declaration origin, conflict field and original severity/code |
| `nativeDiagnosticFindings` | Contracted native diagnostics | Findings retaining the native source location; unrelated additive fields are omitted |
| `validationDiagnosticFindings` | One contracted native validation reply | Failed findings with source references, stage and occurrence count; passed checks are omitted |
| `projectDiagnostics` | Findings, a report URI/caption and optional captured URI/text pairs | Immutable report text and diagnostic targets with exact ranges and related locations |

The validation mapper throws `UNAVAILABLE` for error replies and unsupported
verdicts. An empty finding array does not establish an overall valid verdict:
the caller must preserve the reply's verdict, authority and coverage. One page
does not establish complete traversal, stable totals or current snapshot
ownership. Those checks belong to the refresh controller.

Duplicate finding IDs collapse only when their contracted contents match.
Conflicting IDs, duplicate declaration IDs and missing referenced declarations
are rejected. Outputs are detached from producer objects and deeply frozen.

## Location rules

A source target requires an exact URI match, a SHA-256 match against the supplied
text, and a representable UTF-16 span. Positions preserve LF, CRLF, lone CR,
surrogate pairs and zero-width EOF spans. An offset inside CRLF or beyond the
captured text is not clamped to an editor position.

If no usable source target exists, the diagnostic points to the actual summary
line in the generated report. That report retains each source URI, hash, selector
and supplied span. A record selector never becomes a guessed source line. Where
multiple valid source origins exist, the first is primary and the others become
related locations; a related report link retains the full finding details.

Report strings are JSON-quoted to keep producer newlines and control characters
inert. The report is plain text, with no executable commands or navigation policy.
Checking the `memdev-diagnostics:` URI's syntax does not establish ownership.

The caller must authorize source reads, own the report URI, and establish current
source, target and machine identities before publication. Matching captured
bytes are evidence of a revision, not proof that it is still current or within
allowed roots. The projection performs no filesystem access or canonical alias
resolution.

## Bounds

| Bound | Maximum |
| --- | --- |
| Findings per projection or mapper input | 512 |
| Binding declarations | 4,096 |
| Captured documents | 128 |
| UTF-8 bytes per captured document | 1 MiB |
| Total captured source bytes | 4 MiB |
| Report bytes | 256 KiB |
| Locations per projected finding | 128 |
| Detail strings per projected finding | 16 |

Projection count/byte limits can be lowered, never raised. Invalid limits,
duplicate document URIs, malformed contracts and non-lossless Unicode text are
rejected. A capacity failure rejects the whole projection instead of returning
partial Problems. These are input/output bounds, not an operating-system memory
containment claim.

## Verification

The [16 focused cases](../../tests/unit/freshness/diagnostic-projection.test.mjs)
pass on Node 26.8.1 and 22.19.0. They cover Unicode/line endings, source/report
ranges, unavailable text, conflicts and role origins, native diagnostics and
validation, immutable output, inert report text, capacity and invalid identities.

```sh
npm run build:extension
node --test tests/unit/freshness/diagnostic-projection.test.mjs
npm run typecheck:extension
```

The checkpoint is `build/delegation/E10/run-nkmv6bro/handoff.json`. Its initial
14/16 result reproduced two fixture/assertion errors: native ledger totals count
occurrences rather than rows, and reversed spans already fail semantic contract
validation. Both tests were corrected without weakening the decoder or changing
the projection. This lane uses captured fixtures and performs no live native
call. Collection lifecycle, current refresh and actual VS Code host acceptance
remain unverified by E10.

## Diagnostic collections and report lifecycle

The [collection sink](../../packages/extension/src/diagnostics/collections.ts)
registers a read-only `memdev-diagnostics` content provider and creates one VS Code
`DiagnosticCollection` per retained root. It has no source watchers, native client,
commands or automatic refresh. The E04 controller connects it to extension
activation and verified current publications.

| Method | Behavior |
| --- | --- |
| `begin(owner)` | Captures a folder URI plus a machine channel or source channel/source URI; clears that owner's previous findings and returns a frozen ticket with a new report URI |
| `publish(ticket, projection)` | Validates and captures the E10 projection, consumes the ticket, and publishes exact Problems and related locations; returns false for a replaced, copied, consumed or cleared ticket |
| `clearOwner(owner)` | Removes only that owner's bucket; disposes the root collection when its last bucket is removed |
| `clearRoot(folderUri)` | Clears all that root's tickets, findings and reports and disposes its collection |
| `dispose()` | Clears every owner and unregisters the provider; repeated disposal is safe |

Tickets establish ownership, not current source/model identity or filesystem
authorization. The caller must finish those checks immediately before the
synchronous `publish` call. The sink neither opens a source file nor decides
whether an external path is allowed.

E12 now supplies `SourcePublications.publish(..., { consume })` for that final
verified turn and `onDidInvalidate` for immediate clearing. Parse-error
invalidation clears old views before final verification; the consumer can mint
its new display ticket synchronously. It must return `undefined` and perform no
deferred writes. E04 uses these hooks directly.

Multiple source owners and the machine owner share a root collection without
overwriting each other's diagnostics. A different root has a separate collection,
even when it diagnoses the same URI. Each update supplies explicit deletions for
URIs that disappeared, since `DiagnosticCollection.set(entries)` updates only the
listed URIs. API diagnostic objects are rebuilt from private captured data;
mutating an earlier object cannot change the next rebuild.

Only the exact ticket's report URI can receive a projected report target.
Unknown or invalidated report URIs return an unavailable message, and change
events refresh displayed reports after publication or clearing. Pending reports
show a pending message. Old report text is released rather than presented as
current. Reentrant report-change callbacks can replace a request; the original
publish then returns false and cannot overwrite the replacement.

Limits are 32 roots, 128 owner buckets total and 8 MiB of retained report text;
callers can lower them. Each projection also retains E10's 512-diagnostic,
128-related-location and 256-KiB report ceilings, with a 4-MiB encoded payload
ceiling. These count/byte limits do not claim OS memory containment. Capacity or
input validation failure occurs before a candidate is published and leaves other
owners intact. A host diagnostic API failure clears the affected root; other
roots remain available.

The [16 collection cases](../../tests/unit/freshness/diagnostic-collections.test.mjs)
cover location conversion, actual report lines, root/source isolation, stale
tickets, replacement URI deletion, immutable capture, capacity/retry, reentrant
replacement and cleanup. Together with E10, source-publication and observation
activation regressions, 64 tests pass on each of Node 26.8.1 and 22.19.0. The
extension build/typecheck pass. These are controlled-host tests, with no native
subprocess or actual VS Code host acceptance.

```sh
npm run build:extension
node --test tests/unit/freshness/diagnostic-projection.test.mjs tests/unit/freshness/diagnostic-collections.test.mjs tests/unit/freshness/source-publication.test.mjs tests/unit/observation-view/extension.test.mjs
```

E11's checkpoint is `build/delegation/E11/run-qklr_2v3/handoff.json`. Its evidence
covers the display sink; actual product-host acceptance remains E09.

## Current diagnostic refresh

The [controller](../../packages/extension/src/diagnostics/controller.ts) is owned
by extension activation and awaited during deactivation. It uses only an already
resolved `WorkspaceMachines` lease. Selecting a profile, opening a source or
requesting diagnostics does not resolve a machine or start a native process.

Resolution triggers native validation and file context for open source documents.
Source open/change/save/close and watched-file changes clear the affected root
immediately, then coalesce its refresh for 30 milliseconds. Explicit source
refresh clears only that source owner and can request an extracted symbol or
parameter scope. Closed requested files refresh from disk. Automatic file context
works without a language adapter; the Python packets supply actual extraction.

Source findings are projected inside `SourcePublications.publish`'s synchronous
verified consumer. Captured text, current normalized declarations and role
diagnostics determine their locations. No promise continuation writes those
Problems. A preserved parse-error invalidation supplies its `sourceUri`; only
that source's display bucket is cleared and reminted after final verification.
Other source owners remain independent. Parse failure never schedules itself.
Other invalidations remain conservative at workspace scope.

Target/profile changes, dirty native inputs, connection loss, root removal and
disposal revoke reports and cancel requests. Requests started by a synchronous
abort callback remain newer than the request that triggered cancellation.
Old requests cannot clear or overwrite replacement findings. Failed freshness
checks withhold results instead of retaining the old Problems.

Admission is bounded to 32 roots and 96 source owners. At most four jobs run,
with one active job per root; queued requests coalesce by owner. Cancellation
does not release a running slot until the underlying operation settles. Disposal
clears views immediately, and `close()` waits for pending work. The source
publisher and collection sink retain their own independent bounds.

## Complete native validation

The [validation walker](../../packages/extension/src/diagnostics/validation.ts)
uses the original native snapshot handle and its selected authority policy. It
does not choose new raw-input validation semantics. The walk permits at most
64 pages, 8,192 finding rows and 8 MiB of encoded replies, with page size bounded
by the native limit and 500 rows. Callers can lower these limits.

Every page must retain snapshot/source identity, policy, evidence, coverage,
verdict, row total and occurrence totals. Sequence numbers must be contiguous
from zero and cursors unique. Terminal row and occurrence counts must reconcile
with the complete ledger. Passed checks are counted without becoming Problems;
a clean first page cannot hide later failures. Unsupported, malformed,
incomplete, over-limit or failed validation yields an explicit
`VALIDATION_UNAVAILABLE` finding after final freshness checks. A report exceeding
display capacity also becomes unavailable instead of a clipped success.

Native source spans reuse the canonical, allowed-root and hash-verified reader
from [source navigation](../../packages/extension/src/machineDetails/sources.ts).
Reads are bounded to 1 MiB per document and 4 MiB total. Ambiguous aliases, dirty
or differing buffers, missing text and stripped BOMs prevent exact source ranges.
External references remain inert report evidence pending D06/E07; diagnostics
never opens an editor. Native dependencies and the selected target are checked
again before publication, followed by synchronous source-file identity and actual
editor text/version/inventory checks. Retained reference watches clear affected
machine diagnostics on subsequent edits.

The [controller cases](../../tests/unit/freshness/diagnostics.test.mjs) use
controlled editor APIs, native replies and temporary files. The
[native workflow](../../tests/integration/freshness/native-diagnostics.test.mjs)
uses the real native query fixture through stdio, including an independently
enumerated role-kind mismatch, withheld missed source/model edits, session
replacement and process reaping. Raw fixture validation stays explicitly
unavailable. This evidence does not establish production server or actual VS Code
host acceptance; T01/E09 retain those gates.

```sh
npm run build:extension
node --test tests/unit/freshness/*.test.mjs tests/unit/machine-view/*.test.mjs tests/unit/observation-view/*.test.mjs
COMPUTWIN_NATIVE_FIXTURE_REPO="$MEMDEV_NATIVE_CANDIDATE" node --test tests/integration/freshness/native-diagnostics.test.mjs
npm run typecheck
```
