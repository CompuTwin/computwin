# Pure source-intent merging

The first M01 slice adds `@memdev/core` and its `mergeIntent` function. It
combines normalized file, symbol and parameter declarations for one captured
source revision. The package uses generated contracts and Node APIs and compiles
without VS Code types. The later [configuration slice](core-configuration.md)
adds manifest loading and explicit per-root profile selection.
[Native role resolution](core-roles.md) now completes individual scope bundles;
production source extraction remains pending.

## Behavior

`mergeIntent({source, manifest, scope, declarations})` accepts the generated
document, manifest revision, scope and declaration shapes. `declarations` is the
complete normalized collection for that source revision, including declarations
for other scopes. The function validates and copies inputs before using them.

For each known intent field independently, file defaults apply to the entire
source; symbol defaults apply to that exact lexical symbol; parameter hints
apply to that exact symbol and parameter. Shared name prefixes do not imply
inheritance. A parameter's memory preference leaves its inherited target role
intact. `unspecified` is an explicit overriding value.

The most specific declarations supplying a field win. Equal values coalesce
with every winning declaration ID. Conflicting values produce an
`INTENT_CONFLICT` error diagnostic and omit that field and its provenance.
There is no fallback to less specific declarations. A more specific value can
override conflicting defaults. Declarations and provenance use specificity and
UTF-8 ID ordering, independently of input order. Diagnostic IDs are stable for
the same revisions, scope, field and winning declarations.

Every declaration origin must match the exact supplied source or manifest URI
and SHA-256. Scope and annotation offsets are checked against the supplied
source's UTF-16 length. One scope identity cannot have inconsistent spans, and
a parameter must fit inside any defaults for its exact symbol. Duplicate IDs,
stale revision references and inconsistent scopes are rejected even if they
belong to an unselected symbol. Shape failures retain `ContractError`; these
cross-input failures use `IntentInputError` with a machine-readable `code`.
An intent conflict is a valid result with diagnostics, rather than an input
error.

The returned `MergedIntent` is detached from its inputs and deeply immutable.
It preserves applicable declarations, including additive output fields, but
only known v1 intent fields affect the merge. It includes the source and
manifest revisions for the next processing stage.

This result intentionally has no native role bindings or snapshot. It is an
intermediate value, not a publishable `ScopeContext` or code-context response.
The caller still needs to capture actual source bytes, provide declarations
through the [normalizer](core-normalization.md) or an equivalent checked producer,
verify extraction completeness, resolve roles against the selected profile's
snapshot, and recheck freshness before publication. The pure merger performs
no filesystem reads, machine queries, pagination or whole-context byte limiting.

## Verification

From the editor root:

```sh
npm ci --offline --ignore-scripts --no-audit --no-fund
npm test -- bindings
npm run typecheck
npm run contracts:check
npm run test:contracts
python3 scripts/check_design_plan.py
git diff --check
```

The offline installation requires cached pinned dependencies. A clean copy in
`/private/tmp/memdev-core-bindings-schsj6_9/clean` installed successfully without
changing its lockfile. All four implemented packages typechecked, and its
binding tests and contract-generation check passed. The same 16 binding tests
passed in the working tree on Node 26.8.1 and the cached Node 22.19.0 floor.

The tests compare merge output against all eleven independently authored valid
intent cases in the existing application corpus. Fixture role bindings are
supplied only when checking payload composition; those checks do not establish
native membership. Additional cases cover exact lexical matching, Unicode
ordering, parameter inheritance, provenance, conflicts, stale revisions,
UTF-16 bounds with CRLF and astral characters, malformed producer data and
immutability. Three negative TypeScript usages check the readonly API and the
absence of role resolution. A compiler file-list check confirms that core does
not load VS Code declarations. Missing and unknown test-suite selections fail.

The contract decoder's existing eleven tests still pass against all 382
machine/application cases and their boundary checks. Adding the workspace
changed the package and lockfile hashes in generated metadata. Regeneration
left the schemas, generated shapes, schema registry and fixture assignments
unchanged.

There was no preceding merge implementation. For a behavioral negative control,
an isolated source copy disabled conflict handling. It compiled, then failed
three of the sixteen tests, including the independent
`intent-conflict-omits-field` expectation. The working implementation passes
all sixteen. An earlier mutation used a compile-time false guard and failed
TypeScript narrowing checks; that harness failure is retained separately and
is not counted as behavioral failure evidence.

Local logs, command results, generated-file comparisons and exact source hashes
are retained under `build/core-bindings/`. The clean source copy matches the
working implementation. Neither the native repository nor its cumulative patch
candidate changed. No production MCP, extension-host or milestone gate was run
for this pure core slice.

## Remaining M01 work

The [configuration slice](core-configuration.md) supplies the strict manifest
loader, explicit per-root choices, literal paths and canonical allowed-root
checks. The [normalizer](core-normalization.md) now produces manifest file/symbol
declarations against captured source identities. [Native role resolution](core-roles.md)
now uses exact snapshot-bound entities, preserves unknown coverage, diagnoses
incompatible kinds and recomputes roles after profile changes. Host composition
and publication remain pending. M01 and the broader F02 scaffold remain in progress.
