# Captured manifests and explicit workspace profiles

This M01 slice adds saved-manifest loading, explicit profile selection and
literal file-reference resolution to `@memdev/core`. It builds on the
[pure intent merger](core-bindings.md). The later
[normalization slice](core-normalization.md) constructs declarations from these
references. [Native role lookup](core-roles.md) now consumes the selected profile;
the editor publication coordinator remains pending.

## API and ownership

`parseManifest(json, uri, limits?)` is the pure decoding boundary. It uses the
pinned strict decoder, including duplicate-key and exact numeric-token checks,
and returns a deeply immutable `CapturedManifest`. Its revision hashes the
original UTF-8 JSON text, preserving whitespace and line endings. It does not
prove that a file exists or that its supplied URI is canonical.

`loadManifest({workspaceRoot, manifestPath?, allowedRoots?, limits?,
relativePathBase?})` captures the saved file. Host paths are absolute;
`manifestPath` defaults to `workspaceRoot/memdev.json`, and allowed roots default
to the workspace root. The host supplies additional roots explicitly. The
manifest cannot expand its own filesystem permissions.

The loader canonicalizes roots, records directory identities and bounds reads
to the configured byte limit. It accepts regular files, uses fatal UTF-8
decoding, preserves a BOM for strict JSON rejection, and compares file identity,
size, timestamps and named-path resolution around capture. The default limits
are 262,144 bytes and 128 JSON nesting levels. A FIFO is rejected without waiting
for a writer. Every descriptor is closed after capture.

`selectProfile(workspaceUri, capturedManifest, name?)` makes an explicit,
immutable choice. An omitted name uses the manifest's default; an unknown name
raises `PROFILE_NOT_FOUND`. The result names its workspace, manifest revision,
profile, authored machine path and exact role references. There is no global
current profile or cached native entity state. Concurrent roots can make
different choices. Missing role mappings and incompatible role kinds remain in
the valid configuration for later binding diagnostics.

`resolveProfileMachine(configuration, selection)` checks that the selection
belongs to that exact loaded configuration and workspace, then returns its
canonical `source_uri` and original selection. Copying a selection, using it
with another root, or using it after reloading the manifest is rejected. A
caller may explicitly resolve either profile from the same captured manifest;
persisting which profile is currently selected belongs to M03, and rejecting
late publications after that choice changes belongs to M05.

`resolveBindingSource(configuration, bindingId)` resolves one exact declared
file without a language adapter. It returns the binding, canonical source URI
and its actual manifest revision/array-selector location. File and symbol
bindings retain their original language and symbol fields; this operation
does not infer scopes or read source text.

`verifyManifest(configuration)` rechecks the manifest bytes, canonical file
identity, workspace alias, base directory and allowed-root aliases. Reference
resolution invokes this check before and after looking up a file. A changed
manifest must be loaded again. Root or manifest aliases cannot silently retarget
an existing configuration. Selected machine aliases are resolved anew on use.

Shape failures retain `ContractError`; operational and ownership failures use
`ConfigurationError` with a machine-readable code. No failed operation returns a
partially usable configuration or file result.

## Path behavior

Files are resolved lazily, so absent files belonging to inactive profiles do not
discard the project. Paths are literal, slash-separated names relative to the
manifest's selected base directory. Spaces, brackets, percent sequences,
variables, tilde, wildcard characters and URI punctuation are filename data.
There is no glob, environment, tilde or URI-reference expansion.

The filesystem resolves symlinks and parent segments before allowed-root
containment is checked. Lexically normalizing `symlink/../file` first would
change its meaning. Containment compares path segments, so a directory whose
name only shares an allowed root's prefix is still outside that root.

A symlinked manifest defaults to its canonical (real) manifest directory, as
approved in D04 on 2026-10-11. Both choices remain available through the explicit
host option `relativePathBase`: `canonical` uses the actual manifest directory,
and `requested` uses the directory containing the requested manifest path.
The manifest itself cannot set this host policy or expand allowed roots. A
canonical manifest or resolved reference outside allowed roots is still rejected.

These are filesystem observations at capture and resolution time. They do not
replace native machine/dependency capture or the publication-time freshness
checks required by the full design. No machine bytes, entity memberships,
authority claims, snapshots or source annotations are produced here.

## Verification evidence

From the editor root:

```sh
npm test -- bindings
npm run typecheck
npm run contracts:check
python3 scripts/check_design_plan.py
git diff --check
```

This configuration slice passed 39 binding tests on macOS with Node 26.8.1 and the cached 22.19.0 floor:
23 configuration tests and the existing 16 merger tests. The parser agrees
with all 22 independently authored manifest cases. Filesystem cases exercise
exact byte hashes, raw JSON rejection, limits, multi-root choices, literal and
parent paths, symlink traversal, alias changes, stale manifests, lazy references,
selector provenance and special-file rejection. The wrong-kind-role test uses
a valid exact fabric-port identity; membership is not claimed by this suite.

All four implemented package typechecks and generated-contract checks pass.
No dependency, schema, generated-type or native source change was required.
Two additional negative TypeScript usages check immutable role references and
the absence of a resolved snapshot on a profile choice.

For a compiling behavioral negative control, an isolated copy replaced the
literal path append with `path.resolve`. Its configuration suite produced
22 passes and one failure: `symlink/../file` selected the wrong file. This is an
explicitly mutated new implementation, not a historical regression. An initial
test attempt had one malformed fabricated port reference; its correction is
recorded separately and is not behavioral failure evidence.

Command logs, source hashes and the mutation record are retained in
`build/core-manifest/`. The negative-control copy is
`/private/tmp/memdev-manifest-control-uwvijutk`. Other operating systems,
production native composition, editor-host behavior and milestone gates were
not exercised in this slice.

The [normalization slice](core-normalization.md) now connects manifest bindings
to captured source revisions and adapter scopes. [Native role resolution](core-roles.md)
now checks exact native snapshot queries against the owned selection and current
canonical machine path. Editor publication remains gated by its own work packages.
