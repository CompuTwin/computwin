# Application v1 payload semantics

These rules complement Draft 2020-12 validation. JSON objects reject duplicate
members before schema validation. Fractional JSON numbers retain their exact
value during integer validation, even below floating-point precision. Inputs
are closed; outputs permit additive fields without changing known-field meaning.
All counts/offsets use nonnegative safe integers. Snapshot identities and source
hashes use the pinned development contract definitions without reinterpretation.

## Manifest and roles

The default profile must exist and binding IDs must be unique across the file.
`bindings` may be absent or empty; profiles and role maps may support a project
with no source intent. A source binding is either an explicit file, or an
explicit file plus both language and lexical qualified symbol. No language
adapter is needed for file bindings. The manifest does not declare parameters.

File paths use slash-separated relative names, resolved from the manifest.
Leading `./` and `../` are valid; the runtime enforces allowed roots after
canonicalization. Absolute paths, URI/drive prefixes, backslashes, control
characters, empty segments and directory-only final segments are invalid.
Paths are literal: brackets, spaces and other filename characters are not glob
syntax. No environment-variable, tilde, or wildcard expansion is performed.

A valid manifest preserves role names even if a selected profile has no mapping
or maps a role to the wrong kind. Those are binding diagnostics, not a reason to
discard the whole project. Native resolution must check exact entity membership.
`target_role` accepts a `device` with native `node_kind: compute`, or an internal
component of kind `cpu`, `gpu`, `core`, `cpu_package` or `gpu_package`.
`memory_role` accepts an internal `memory`, `memory_module` or `memory_chip`
component. These are explicit native kinds, not labels or inferred capacities.
Other hardware entities may be named by roles but cannot satisfy these uses.
Missing internal topology cannot produce a resolved internal role.

A resolved binding means the declared role maps to a modeled entity, not that
execution occurs there. Model source references accompany every resolved binding.
Unresolved roles preserve the literal requested role and carry one of
`missing_role`, `missing_entity`, `wrong_kind`, or `not_modeled`, with a matching
diagnostic ID. Their diagnostic codes are respectively `ROLE_MISSING`,
`ENTITY_MISSING`, `ROLE_KIND_MISMATCH`, and `INTERNAL_TOPOLOGY_NOT_MODELED`.
Unresolved bindings do not contain a usable resolved entity.

## Normalization and specificity

Scope identity is `(kind, symbol?, parameter?)` within the exact source revision.
The order of specificity is file, symbol, parameter. Symbol names are lexical
qualified identities, not display labels; a declaration on one symbol does not
apply to another symbol because their names share a prefix. Symbol/parameter
spans are nonempty half-open UTF-16 offsets. File scope is implicit over the
whole document. A parameter's symbol defaults must enclose its source span.

Every normalized declaration has a stable ID within this result, scope, origin,
and at least one known intent field. Manifest origins include a binding ID and
the exact manifest revision and binding-array selector. Annotation origins name
the adapter/version and exact source revision/span. Scope spans always address
the source document, even for manifest-origin declarations. Dynamic/unrecognized
annotations yield diagnostics with source spans and no inferred declaration.

For each field independently, consider only applicable declarations at the
highest specificity that provides that field. Identical values coalesce and
retain every winning declaration ID. Distinct values at that specificity omit
the effective field and its provenance and produce an error `INTENT_CONFLICT`
with the field and exact conflicting declaration IDs. There is no fallback to
a less-specific value. A more-specific value can override conflicting defaults.
`unspecified` is an explicit value that overrides a less-specific value.
Parameter memory preferences do not modify a symbol's target role.

A scope bundle contains all applicable declarations, the resulting `effective`
intent, `field_sources`, `role_bindings`, and diagnostics. Declarations are sorted
by specificity then UTF-8 ID bytes; IDs are unique within the bundle. Each
effective known field has exactly its winning IDs in that order. Each effective
role has exactly one resolved or unresolved role binding. Repeated declarations
across scope bundles must have identical known contents. Each bundle repeats
complete inherited file declarations. Producers must also include all applicable
symbol declarations; runtime integration verifies extraction completeness.

## Code context and pagination

Requests name a source URI and may name a profile, half-open UTF-16 range,
expected source SHA-256, page size and cursor. An omitted profile uses that
workspace's current selected profile. Replies explicitly name the profile,
workspace, manifest revision, source revision, machine source, snapshot,
authority, coverage and publication generation. An expected source hash mismatch
returns `SOURCE_CHANGED`. Disk sources have a null document version; editor
buffers have a nonnegative document version. Both carry their exact hash and
UTF-16 length. All source spans are within that revision's length.

`file_context` repeats on every page. `scopes` paginates complete symbol/parameter
bundles ordered by start offset, end offset, specificity, symbol and parameter.
Each scope identity occurs once per traversal. Without a range, all relevant
scopes are eligible. With a range, a scope must intersect it; a collapsed cursor
belongs to a scope when `start <= cursor < end`. This includes enclosing symbols
and intersecting parameter scopes. Declarations supporting those scopes stay
complete even if their own annotation spans are outside the selection.

`returned_count` counts scope bundles, excluding repeated file context.
`total_count` is the exact filtered scope count. A continuation must make progress
and leave remaining scopes. A first terminal page cannot hide scopes. Page size
is positive and no greater than configured `max_page_size`; omission uses
`default_page_size`. It may be smaller than requested to respect serialized byte
limits. File context, an individual scope, and diagnostics are indivisible:
`RESULT_TOO_LARGE` includes a useful suggestion when they cannot fit. The byte
limit covers the whole serialized tool result, not only declaration text.

Opaque cursors bind workspace, manifest hash, profile, source URI/hash/version,
range, generation, machine snapshot and position; they cannot be reused after
those change or with another query. `INVALID_CURSOR`, `SOURCE_CHANGED`, or the
appropriate snapshot error replaces stale data. Cursor authentication, byte
budgets and publication-generation checks require runtime tests, not this corpus.

Supported extraction may return no declarations. `unavailable` extraction
returns file context and no symbol scopes. `parse_error` also returns only file
context and requires a current `SOURCE_PARSE_ERROR` diagnostic. Neither state
may retain old annotation declarations. Unsupported manifest symbols yield
diagnostics while file bindings continue to work. Diagnostics in successful code
context refer only to the captured manifest or source revision; native machine
errors are obtained through the machine service and summarized without inventing
code spans. Dynamic-annotation diagnostics do not claim a resolved role.

Every successful context rechecks the captured generation, source, manifest,
profile, and snapshot before publication. Raw structure/materialized machine
inputs cannot claim checked intent evidence. Error results cannot include usable
context, snapshots or pages. Known request provenance in errors must match the
request; output-only additive fields do not waive these rules.
