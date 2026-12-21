# Exact native role resolution

This M01 slice adds `resolveScopeRoles` to `@memdev/core`. It combines the
[intent merger](core-bindings.md), an explicitly selected
[workspace profile](core-configuration.md), and exact CompuTwin queries into
a validated `ScopeContext`. It accepts file hints in any source language.

## API and composition

The caller supplies a loaded configuration, its owned profile selection,
`MergeIntentInput`, a successful native resolve reply, and two typed callbacks:
`inspect` and `listComponents`. Core imports contracts and Node APIs only; it
does not import VS Code or a target transport. A host can compose the packages using a
`targetClient` instance of [`TargetSessionClient`](../../packages/core/src/targetClient.ts) from `@memdev/core/target-client` (`computwin target session` wrapper):

```ts
const normalized = await normalizeBindings({ configuration, source, extraction });
const result = await resolveScopeRoles({
  configuration,
  selection,
  intent: { ...normalized, scope: { kind: "file" } },
  machine, // Successful resolve reply from this live targetClient.
  queries: {
    inspect: (request, options) =>
      targetClient.call("computwin_inspect_component", request, options),
    listComponents: (request, options) =>
      targetClient.call("computwin_list_components", request, options),
  },
});
```

`result` contains workspace, profile, source and manifest identities; native
snapshot, source, authority and coverage metadata; and `context`, the validated
scope bundle. All output is detached and deeply immutable. Snapshot metadata in
this result is a display/provenance value. Further target queries must use the original
client-owned snapshot object. The host owns release, connection lifetime and
request deadlines; optional cancellation signals pass through to the callbacks.

The merger validates and captures all declarations before asynchronous work.
The saved manifest revision must match the intent. The selection must belong
to this loaded workspace, and its current canonical machine URI must match the
native source. Configuration and path checks run before and after queries.
Changing profiles recomputes the effective role references; there is no global
current profile or cache shared between calls.

## Exact role semantics

Each effective role field produces exactly one binding. Conflicting fields
remain omitted, with the merger's conflict diagnostic. Missing mappings yield
`ROLE_MISSING`. Mapped entities are inspected by their complete typed identity;
labels, path prefixes and partial entity pages never establish membership.

A target can resolve to a compute device or an internal CPU/GPU. Memory must
resolve to an internal memory component. Native kind properties establish those
facts; incompatible known kinds yield `ROLE_KIND_MISMATCH`. Resolved bindings
retain the native entity and its actual model source references, with no invented
source spans or runtime observations. Diagnostic-only authority stays unchanged.

`ENTITY_NOT_FOUND` produces `ENTITY_MISSING`. Unmodeled internal topology yields
`INTERNAL_TOPOLOGY_NOT_MODELED` for internal references without inventing absent
components. This coverage decision precedes inspection of such references.
Every unresolved binding links to a diagnostic with its exact role field, winning
declaration IDs and the first winning declaration's source/manifest location.
Diagnostic identities include the profile, captured revisions, scope and snapshot.

An absent or unknown kind property cannot prove incompatibility. Since the
frozen v1 unresolved-role union has no reason for unavailable kind evidence,
this case raises `RoleResolutionError` with `KIND_UNAVAILABLE`. It does not
produce a fabricated kind or a misleading missing-entity result. No wire contract
was extended in this slice.

## Freshness and errors

There are at most two exact inspections, with identical references shared only
within that call, followed by one device query with page size one. The final
query checks freshness even if all mappings are missing, internal topology is
unmodeled, or no role hints apply. Its rows are not used to infer absence.

Success replies must match the requested entity and the selected snapshot,
source revision, authority and coverage. Error provenance, when supplied, must
also match the entity, snapshot and source revision. A mismatched reply discards
the operation. Only an exact `ENTITY_NOT_FOUND` can become an absence diagnostic.
Other native domain errors raise `NATIVE_QUERY_FAILED`, retaining the frozen
native error payload. Transport exceptions and cancellation propagate.

The resolver retains the original snapshot object when invoking the client,
whose handle-ownership checks reject copied, released or expired handles. It
also rejects mutation of that object's known identity fields by a custom
provider during asynchronous work. Expected request fields are frozen before
callback invocation so a provider cannot change the entity identity against
which its reply will be validated.

These checks describe a captured result at query time. The source document is
captured by the caller; core does not rehash an editor buffer. Publication must
still compare the current source, selected profile and request generation. The
returned scope is not a paginated editor `CodeContext`; normalization diagnostics,
extraction metadata, limits and stale publication handling remain host work.
The [scope publication coordinator](publication-freshness.md) now provides
generation checks and a final current-identity verification boundary around this
resolver; editor event routing and the context tool remain pending.

## Verification

From the repository root, build the CLI and run the role tests:

```sh
cargo build -p fabric-cli
npm test -- bindings
npm run typecheck
npm run contracts:check
MEMDEV_ROLE_TRACE_DIR="$(mktemp -d)" \
node --test tests/integration/bindings/native-roles.test.mjs
git diff --check
```

The integration tests start `target/debug/computwin`. Set `COMPUTWIN_BINARY`
to use a different build. The trace command writes to a fresh directory.

All **82 binding tests** pass on Node **26.8.1** and **22.19.0**, including 23
new role tests. All four workspace typechecks, nine negative core TypeScript
usages and generated-contract identity checks pass. Three native integration
tests pass on each Node version. They use actual native resolution and exact
queries through the CLI target-session fixture:

- C file bindings resolve distinct compute/memory owners despite repeated labels
  and component IDs. A second profile selects the shadow owner's exact entities.
- Native NIC/device kind mismatches, absent exact references and unmapped roles
  produce the expected scope diagnostics.
- Editing only the scratch model before the final query causes a stale-snapshot
  error; fresh resolution changes the fingerprint and recovers.
- Copied and released handles fail client ownership checks. Each run verifies
  native fixture bytes remain unchanged and the server child has been reaped.

The three Node 26 traces contain **75 frames**, **30 tool calls** and **337,078
wire bytes**. Each trace records exact base64 stdio frames, returned contexts,
initial/final scratch input, manifest/source text, binary identity and artifact
hashes. The server binary SHA-256 is
`f546a52199935efa8901b93bb5498ec5b147506a4c8eabe0d30aa4215def0044`.
These are integration-test evidence files with `evidence_kind: protocol_fixture`,
not the H01 recipe-manifest format or production G01 acceptance.

A focused test exposed an actual initial implementation failure: an
`ENTITY_NOT_FOUND` reply citing another native source was accepted. The compiling
baseline fails with `Missing expected rejection`; checking error source URI/hash
fixes it. A second compiling regression let a custom callback mutate the expected
request identity and return a different entity; freezing expected request fields
fixes that case. Both baseline sources, focused failures, final checks, exact
source/log hashes and native traces are retained in `build/core-roles/`.
Final trace directories are `verified-native-node26` and `verified-native-node22`.
An earlier native
test assertion compared JSON key order; correcting it to structural equality is
test-harness maintenance, not a product regression.

No dependencies, contracts, generated shapes or native code changed. The
production server, full native gate, other operating systems, VS Code host,
Python extraction and C layout/byte observation demo were not verified by this
slice. M01 remains in progress pending the manifest-base preference and host
composition/publication work.
