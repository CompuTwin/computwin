# Observation tool contract

`memdev_get_observations` returns imported C layouts and captured field bytes for
one explicit source URI. Its request and response schemas are in the
[observation bundle](README.md). Each page
contains complete original records and the full layout needed to interpret them.
Collection availability is separate from retained data: an unavailable collector
can still have useful imported history.

This packet defines and validates the wire contract. Tool registration, retained
cursor state and current editor/build ownership are OB04 implementation work.
The existing history command still displays historical captures.

## Request and selection

Inputs are closed objects with `contract_version: 1` and `source_uri`. Optional
fields are `expected_source_sha256`, `run_id`, `include_historical`, `page_size`
and `cursor`. Source URIs are exact absolute file URIs. Paths embedded in records
are provenance, not authorization to open files or execute commands.

`include_historical` defaults to false. An explicit `run_id` selects only that
run for this source; an absent or unrelated run yields `RUN_NOT_FOUND`. Without
a run ID, use the store's newest eligible current run; if none exists and history
is enabled, use its newest historical run. Ordering uses each run's first recorded
timestamp, with later import order breaking ties. An explicit run never falls
back to another run. This selection follows the existing store; it does not
silently replace the UI's persistent bookmark.

The extension independently captures current source bytes, selected build
fingerprint or null, and selected machine fingerprint or null. An expected source
hash mismatch yields `SOURCE_CHANGED`, even for a history request. Current build
selection remains subject to D09. Importing a record cannot select its build or
make its source hash current.

Each returned record carries its original envelope, original JSON byte count and
SHA-256, binding interpretation, freshness and ordered stale reasons:

1. `source_changed` when the original source hash differs.
2. `build_unknown` when no current build is verified, otherwise `build_changed`
   when its fingerprint differs.
3. `machine_changed` when a non-null recorded machine fingerprint differs.

An empty list of reasons means current; any reason means historical. An unbound
record stays unbound when the selected machine changes. `include_historical`
permits those original records to be returned; it never removes stale reasons.

`state: available` requires at least one record and a complete matching layout.
`state: empty` has null run/layout, no items, zero counts and either
`no_observations` or `no_current_observations`. The latter is only valid when
history is disabled and matching history exists. A missing explicit run is an
error, while an existing historical run with history disabled is an empty result.

## Complete pages and ordering

A selection contains one run and one source revision. Group its records by the
registered layout, order groups by the layout's exact unsigned-64 sequence, then
order each group's records by sequence. This grouping is intentional when sample
sequences from different layouts interleave. Every original layout and sample
appears exactly once among the paginated `items`; no eligible record is omitted.

Each page stops at a layout boundary, even if item capacity remains. `layout`
repeats that group's complete layout view on every page. Its first occurrence
also appears in `items` and counts once in the selection total. The repeated
context copy is not counted. A layout with no samples still supplies one item.
Later pages can contain only samples, with their matching layout in `layout`.

`page.offset` is the next zero-based position in that grouped record order;
`returned_count` equals the item count and `total_count` is the exact frozen
selection total. A non-null `next_cursor` is required exactly when records remain.
Pages always advance by at least one whole item. Records cannot be clipped,
stripped of provenance, merged across layouts or split across pages. Each sample
is validated against the repeated layout, including adapter/process/source/build/
machine identity, sequence, named field membership and exact range boundaries.

Defaults are 16 items, a maximum of 64, a 1 MiB UTF-8 response and 256 KiB per
original record. Deployments can advertise smaller positive limits. The entire
serialized response counts toward its byte limit, including repeated layout,
context and additive output fields. At most 10,000 records form a selection.
If one layout plus one complete item and response metadata cannot fit, return
`RESULT_TOO_LARGE` with an actionable suggestion to open the retained report.
Reducing page size cannot make an indivisible record fit. No partial success is
returned on error. Requests have a hard 16 KiB decoder limit.

## Cursor ownership and expiry

The tool creates an opaque selection ID and unpredictable opaque continuation
tokens owned by the active extension instance and workspace. A token is not a
path, native snapshot handle or caller-editable serialized offset. It binds:

- The exact source URI, expected source hash if supplied, optional requested run,
  history flag and effective page size.
- Workspace ownership/generation, captured current source/build/machine
  identities, the chosen run, import generation and exact original record hashes.
- The frozen grouping/order, limits, capability result and next item offset.

Every continuation repeats the same request arguments. The response echoes the
normalized query; page-size defaults use that selection's frozen limits.
`created_at` and `expires_at` remain unchanged, with a maximum lifetime of fifteen
minutes. Tokens do not refresh expiry or change their stored selection. Repeating
a still-valid input cursor returns the same page; its next cursor must differ.
The first request has offset zero; a continuation has a positive offset.

Source/header/buffer changes, build recipe changes, selected machine changes,
import replacement/appends/removal, workspace removal, trust loss and disposal
invalidate affected current selections. An unchanged historical record stays
available through a fresh history request, never by silently reclassifying an old
cursor. Final ownership/input checks run immediately before delivery, including
missed filesystem events. Invalid foreign or mismatched tokens yield
`INVALID_CURSOR`; known expired selections yield `SELECTION_EXPIRED`. Detected
input changes use `SOURCE_CHANGED`, `BUILD_CHANGED`, `MACHINE_CHANGED` or
`OBSERVATIONS_CHANGED`. None of these errors silently restarts pagination.

OB04 must bound retained selections, bytes and admitted work, await owned cleanup,
and return `RESOURCE_LIMIT` when admission fails. Its implementation must prove
cursor identity and expiry, completeness across pages and editor freshness.
Validating an individual response cannot prove those server-side properties.

## Capabilities and hardware evidence

`record_kinds` advertises the two decoded C payloads. Collection is separately
`available` with adapter identity and `explicit_user_action`, or `unavailable`
with a reason. Availability describes a separately configured collector for the
requested source; invoking this tool never starts it. No records plus an available
collector means no matching data, not successful measurement. Python architecture
hints do not require a runtime collector. NumPy collection remains optional and
its payload is not advertised or accepted by this contract.

`binding_interpretation: producer_assertions_only` describes this imported-record
projection. Binding is `unbound`, `declared` with its original ID, or `unverified`
with the complete original runtime assertion and optional declared ID. Unknown or
missing evidence cannot become observed placement. The raw assertion, model hash
and external evidence reference remain in the original envelope.

This field does not decide D07's release scope or satisfy OB06's independent
placement-verification gate. An observed-placement extension requires its own
reviewed evidence shape, capability and trusted verifier before publication.
No decoder reads that external evidence. Original JSON hashes/counts are importer
receipts; response validation cannot authenticate raw bytes it was not given.

## Executable verification

```sh
PYTHONDONTWRITEBYTECODE=1 build/contracts-venv/bin/python scripts/check_observation_contracts.py
npm run contracts:check
npm run build:core
node --test tests/unit/observations/tool-contracts.test.mjs
```

The new corpus uses independently authored synthetic records and explicit verdicts.
Both the TypeScript decoder and Python oracle validate schema shape and message
relationships. Existing envelope schemas and their 108 cases retain their bytes.
Actual collector execution, cursor lifetime and editor/AI integration require
their separate implementation gates.
