# Memdev application contract v1

This partial F01 bundle defines `memdev.json`, normalized intent, and
`memdev_get_code_context` payloads. It references the development contract in
`../../development/v1` for hardware identities and provenance. The Python
checker is an independent contract oracle. It does not run a language parser,
resolve real hardware, launch an editor, or establish currentness.

The manifest `version`, the request and response `contract_version` and the
tool catalog `contract_version` are all `1`, with exactly one accepted value. A
schema change edits this bundle in place.

## Acceptance and commands

- Strict manifest/request decoding rejects duplicate JSON members, any version
  other than 1, extra input fields, malformed paths and unsafe integers.
- Independent cases check profile/ID consistency, field-wise specificity,
  conflicts, exact declaration provenance, role-kind compatibility, source
  revisions, bounds, error branches and pagination.
- All references resolve locally; each application schema has positive and
  negative coverage. Raw JSON negatives distinguish decoding from schema and
  semantic failures. Pinned bundle hashes detect unnoticed changes.

Create an isolated environment and run the checker from the repository root:

```sh
python3 -m venv build/contracts-venv
build/contracts-venv/bin/python -m pip install -r contracts/development/v1/requirements.txt
build/contracts-venv/bin/python scripts/check_memdev_contracts.py
build/contracts-venv/bin/python -m unittest discover -s scripts/tests -p 'test_memdev_contracts.py'
python3 scripts/check_design_plan.py
```

After reviewing intentional edits, `--update-manifest` records the new application
hashes only after all schemas and cases pass. It never updates the development
bundle. The bundle manifest pins that bundle's hash as well. Schema IDs are
logical identifiers; the checker performs no network retrieval.

## Scope and remaining work

[Semantics](semantics.md) specifies what consumers must preserve. Profile role
lookups are recoverable binding diagnostics: a shape-valid manifest can name an
unmapped role or a role whose selected entity is incompatible. Resolution must
report the problem before claiming a resolved binding. Paths are literal
manifest-relative files, including names with brackets; no wildcard expansion
occurs. Filesystem containment and symlink policy belong to the runtime loader.

Each page repeats complete file context and contains whole symbol/parameter
scope bundles. All declarations needed to explain a scope travel with it.
Default limits are configurable and match the initial machine-query defaults.
No scope is silently truncated to fit a payload.

Generated representations and production decoders exist: TypeScript checks the
machine and application fixtures, and Rust checks the shared machine fixtures.
Run `npm ci --ignore-scripts` and `npm run contracts:check` in the repository
root to regenerate the TypeScript bindings in memory and compare them with the
reviewed output; `npm run contracts:generate` writes reviewed changes. The
generator is pinned to
[json-schema-to-typescript 16.0.0](https://www.npmjs.com/package/json-schema-to-typescript/v/16.0.0)
with TypeScript 7.0.2 and an npm lockfile. Tooling requires Node >=22.19.0.
TypeScript does not express every JSON Schema or message invariant;
`npm run test:contracts` checks the production decoder against every fixture and
its expected rejection stage. The decoder validates external data before
returning generated types. This does not establish live SDK/VS Code
compatibility or native entity membership.

Self-contained transport integration, SDK/API pins and domain-service
interfaces remain F01 work. Runtime freshness, actual role membership, parser
extraction, cursor authentication and serialized byte limits remain their owning
product gates. Observation records have their own contract; these payloads do
not assert observed placement or runtime behavior. The corpus contains synthetic
hashes, snapshots and machine references; they are deliberately not live results.
