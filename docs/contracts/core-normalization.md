# Manifest bindings and current source extraction

This M01 slice connects the [configuration loader](core-configuration.md) to
the [intent merger](core-bindings.md). `normalizeBindings` matches declared
files, constructs manifest declarations and validates a language adapter's
captured scope inventory, annotations and diagnostics. It does not implement
the Python parser or native role resolution.

## Inputs and output

`normalizeBindings({configuration, source, extraction})` accepts a loaded
workspace configuration, a captured `Document`, and a `SourceExtraction`.
The extraction contains its own document identity, extraction state/adapter,
non-file scope inventory, annotation declarations and diagnostics. Supported
extraction includes unannotated symbols so that manifest symbol bindings can
find them. Unsupported or failed extraction supplies no scopes or declarations.

All six document fields must match: URI, hash, buffer origin, document version,
UTF-16 length and language. The function validates and copies these values and
all adapter data before its first asynchronous operation. Caller mutations
while filesystem checks run cannot change the captured extraction.

The returned `NormalizedBindings` contains workspace and manifest identity,
the requested document, its canonical file URI, extraction metadata, scopes,
declarations and diagnostics. It is deeply immutable. Consumers can feed its
complete declarations directly to the merger:

```ts
const normalized = await normalizeBindings({ configuration, source, extraction });
const fileIntent = mergeIntent({ ...normalized, scope: { kind: "file" } });
const symbolIntent = mergeIntent({ ...normalized, scope: selectedAdapterScope });
```

The scope inventory is not a page of published code context. The normalizer
does not expand every scope into a separate inherited bundle; consumers merge
the scopes they need and apply publication and payload limits at their boundary.
Native bindings, machine snapshots and authority are still absent at this stage.

## File identity and manifest origins

`matchSourceBindings(configuration, sourceUri)` matches canonical file URIs.
The source and all declared references must satisfy the host's allowed-root
policy. The requested source URI is retained in the document and annotation
locations, even when it is an alias. This preserves the editor document identity
without mistaking a different spelling of the same canonical path for a
different file. Source and manifest must be different canonical files.

The matcher walks the complete manifest binding array. Repeated literal paths
share a lookup within that operation. It checks the saved manifest around the
batch and rechecks all path outcomes, including missing references, before
returning. An alias changing target or a missing file appearing during the
operation invalidates the whole result. A controlled test retargets a real
symlink during a later binding lookup and verifies this rejection.

Missing, inaccessible or non-file binding references produce
`BINDING_SOURCE_UNAVAILABLE`; an out-of-root reference produces
`BINDING_SOURCE_OUTSIDE_ROOTS`. These diagnostics point to the exact manifest
revision and binding-array selector. Other valid bindings remain available.
An invalid requested source, a stale manifest or a changing root fails the
operation instead of returning a partial match.

Each matched file binding becomes a file declaration. Each matched symbol
binding requires the captured source language and an exact lexical name in the
current adapter inventory. Its scope uses the adapter's UTF-16 span; no name
prefix, display label or filename extension is used to infer a match.
Declarations use `manifest:<binding-id>` IDs and actual manifest-origin
selectors. A collision with an annotation ID is rejected, preserving provenance.

## Extraction states and diagnostics

File bindings work for any language without a parser. A symbol binding with a
different language yields `BINDING_LANGUAGE_MISMATCH`. Without a successful
adapter extraction it yields `BINDING_SYMBOL_UNAVAILABLE`; an exact name absent
from a supported inventory yields `BINDING_SYMBOL_NOT_FOUND`. Each diagnostic
points back to the manifest binding, while file defaults continue to apply.

A parse error must include a current `SOURCE_PARSE_ERROR` diagnostic. Neither
parse-error nor unavailable extraction may carry old scopes or annotations.
Supported extraction may be empty. Every annotation must name the current
adapter/version and an exact scope/span in the inventory. Duplicate scope
identities, inconsistent parameter containment, stale origins and invalid
UTF-16 bounds are rejected. Adapter diagnostics must refer to the captured
source and may reference only annotations present in that extraction.

Conflicting declarations remain separate so that `mergeIntent` can determine
the effective value and complete winning provenance for each requested scope.
The normalizer does not choose a value to hide a conflict. Existing merger
validation checks the complete declaration collection before and after adding
manifest declarations.

## Verification evidence

From the editor root:

```sh
npm test -- bindings
npm run typecheck
npm run contracts:check
python3 scripts/check_design_plan.py
git diff --check
```

All 59 binding tests pass on macOS with Node 26.8.1 and 22.19.0: the previous
39 tests plus 20 normalization tests. All four package typechecks and the
generated-contract check pass. Dependencies, wire contracts and generated
shapes are unchanged. Two additional negative TypeScript usages verify the
immutable normalized declarations and absence of native role bindings.

Tests use controlled adapter results against explicit source text and UTF-16
spans, including CRLF and an astral character. They exercise manifest/annotation
composition, parameter hints, conflicts, unsupported languages, parse errors,
exact lexical matching, aliases, dirty editor revisions, stale extraction,
diagnostic provenance and mutation during asynchronous work. They do not prove
a working Python extractor.

Review exposed an actual failure in the initial implementation of this slice:
a source URI alias could refer to the manifest's own canonical file. The new
focused test compiled and failed with `Missing expected rejection`. Comparing
canonical identities fixes that case; the focused test and complete suite pass.
The pre-fix source, red/green logs, final checks and exact source hashes are in
`build/core-normalization/`.

The [role-resolution slice](core-roles.md) now consumes these declarations and
checks exact native entities for the selected profile. Source content capture,
static Python extraction, current editor-profile state,
publication generations, bounded context pages and actual
extension-host integration remain separate work. Code file references currently
require an existing file, although its captured editor contents may differ from
disk. Other operating systems and milestone gates were not exercised. The
pending default choice for symlinked manifests still uses the configuration
loader's explicit two-mode API.
