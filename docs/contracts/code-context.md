# Language-neutral code context

Current policy (2026-10-11): resource admission and retention ceilings described in the original checkpoint below are retired. Complete scopes paginate without clipping or resource rejection. Page size remains request batching; source/range correctness and cursor identity remain validated. No resource advisories were added. The gate audit was a local record and was not kept.

Current implementation: the registered editor tool uses the production static
Python adapter. Annotation hover, exact go-to-hardware and reverse references
for open Python documents are connected to the same current context.
The E05 checkpoint below is historical; its parser/tool pending statements and
unanswered D08 statement do not describe the current implementation. D08 was
accepted for M2: select and resolve a requested profile before invoking context.


E05 supplies a current-source context builder and a pure bounded pager. File
bindings work for C and other languages without a parser. A static adapter can
add complete symbol and parameter scopes through the same normalized interface.
The production Python parser and VS Code tool registration remain separate work.

## Caller boundary

[`CodeContexts`](../../packages/extension/src/codeContext/context.ts) accepts a
v1 request and an explicit `{ folderUri, language }` route. Its constructor uses
the existing source publisher and machine owner. A matching owned machine lease
must already exist for that route and requested profile. The builder does not
select profiles or start native processes.

E06 owns session routing for the tool. Approved D08 policy requires selecting
and resolving the requested profile first. A mismatched profile returns an
explicit unavailable outcome; the tool does not change selection or launch an
independent native session.
The user has not answered; E05's lease requirement does not choose that policy.

```ts
const contexts = new CodeContexts(sourcePublications, workspaceMachines);
const response = await contexts.request(
  { contract_version: 1, source_uri: sourceUri, page_size: 16 },
  { folderUri, language },
  { signal, consume(page) { /* synchronous use of a verified current page */ } },
);
// During extension shutdown, await contexts.close() before closing its owners.
```

The consumer must return `undefined` synchronously. Promise results and retained
responses identify the captured revision; after an edit they are historical
receipts, not authorization to publish current hints. Cancellation clears work
ownership immediately and keeps its admission slot until actual cleanup settles.

## Current evidence and scopes

The builder captures current source and normalized bindings through
[`SourcePublications`](publication-freshness.md#verified-synchronous-consumers-e12). It resolves
each complete scope against the original native handle, preserving exact entity
identities, authority, coverage and source references. A final source publication
rechecks native dependencies, selected inputs and actual source text. Its
synchronous consumer compares the complete extraction and file context before
publishing a page. A source, profile, manifest or machine change cannot combine
scope bundles from different revisions.

Every page repeats the full file context and global diagnostics. Symbol and
parameter bundles retain inherited declarations and per-field provenance.
Conflicts omit the affected effective field; missing or incompatible roles stay
unresolved. Raw fixture evidence remains diagnostic-only with runtime coverage
`not_observed`.

Ranges use UTF-16 code units and select whole intersecting scopes. A collapsed
range selects scopes containing that position with an exclusive end. The file
context is always present. A current parse failure clears prior annotations and
cursors while returning current manifest file hints and its parse diagnostic.
Unsupported languages explicitly report unavailable extraction.

## Bounds and cursor ownership

[`CodeContextPages`](../../packages/extension/src/codeContext/pages.ts) validates
the closed request and complete response schemas. Its defaults are ceilings;
callers may lower them.

| Resource | Limit |
| --- | ---: |
| Default / maximum scope page size | 16 / 64 |
| Serialized response bytes | 262,144 |
| Complete non-file scope inventory | 256 |
| Pages per traversal | 64 |
| Retained traversals / opaque cursors | 16 / 256 |
| Serialized complete capture bytes | 4,194,304 |
| Serialized retained context and cursor records | 8,388,608 |
| Builder workspace roots / pending requests | 32 / 8 |

These are serialized-byte and record bounds, not claims about total JavaScript
heap usage. Source capture and native query limits also apply. The builder
collects the complete inventory before range filtering; a range can reduce page
payloads but does not bypass the inventory or complete-capture ceiling.

Page boundaries are planned before the first response. A scope, its declarations,
or file context cannot be clipped to make it fit. An indivisible or over-limit
result returns `RESULT_TOO_LARGE` with a suggestion and no partial context.
All application error envelopes fit within 512 encoded bytes; configured payload
limits cannot be smaller than that.

Cursors are random, instance-owned tokens. They bind the exact request arguments
and complete context fingerprint, including source revision, extraction, profile,
manifest, machine session, authority and generation. Every continuation performs
fresh source/native verification before using retained pages. Invalidation,
workspace removal or disposal revokes the affected tokens. Existing matching
pages replay deterministically; new admission failures preserve unrelated pages.

## Verification and remaining integration

```sh
npm test -- code-context
```

The 53 focused cases pass on Node 26.8.1 and 22.19.0. They cover file-only C and
unsupported languages, controlled Python scopes, inheritance and conflicts,
unresolved roles, current parse failures, whole-page limits, cursor ownership,
missed edits, cancellation, reentrant replacement and multi-root cleanup.
Python extraction in these tests is controlled input, not a production parser.

After building, the explicit real-stdio lane uses a native protocol fixture:

```sh
COMPUTWIN_NATIVE_FIXTURE_REPO=/absolute/path/to/verified/computwin \
MEMDEV_CODE_CONTEXT_TRACE_DIR=/absolute/path/to/new/evidence \
node --test tests/integration/code-context/native-context.test.mjs
```

The E05 runs on both Node versions record 122 frames and 292,726 wire bytes each.
The independent fixture oracle checks the exact compute and memory entities.
Four current deliveries, two withheld missed-edit responses, fresh session
recovery and two reaped children are verified per run. No request starts a child
when the route has no owned session. Evidence is retained in
`build/delegation/E05/run-cbpa_qig/handoff.json`.

Actual VS Code host discovery, tool activation, the production native server,
Python parser integration and milestone acceptance remain unverified by E05.
