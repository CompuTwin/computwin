# CLI source packages

The CLI supports building from a matched set of Cargo-produced workspace source
archives. This is separate from the qualified native executable bundles and
from publishing crates to a registry. Keep the workspace lock file and complete
archive set together; arbitrary registry packages with the same version are not
an established replacement.

From the source checkout, populate Cargo's third-party cache, then package and
build the CLI using only the independently extracted archives:

```sh
cargo fetch --locked
python3 scripts/package_cli_sources.py \
  --output /tmp/racktwin-cli-sources \
  --target-dir /tmp/racktwin-cli-source-build
```

The output directory must not already exist. For a deliberately uncommitted
source experiment, add `--allow-dirty`; the resulting packages are not evidence
for a clean committed candidate. Output and Cargo build targets must be outside
the checkout. The Cargo target is bound to this specific extracted source root;
a populated target from another checkout or extraction is rejected. The script
does not publish or install anything. It uses the repository's POSIX target
guard; this check does not establish Windows packaging support.

`cargo package --workspace --no-verify --exclude-lockfile --offline` creates the
actual `.crate` archives. Verification is performed separately on the extracted
closure with `cargo build -p fabric-cli --bin computwin --locked --offline`.
Per-crate lock files are excluded because workspace development dependencies can
refer back to unpublished sibling crates. The original workspace `Cargo.lock`
is retained in `extracted/`, whose root manifest patches each workspace crate
to its separately extracted package. There is no source mirror or include path
back to the checkout. Offline building requires cached third-party sources; it
does not claim to vendor those sources or create an independently usable public
registry installation.

The output retains `package.log`, `build.log`, archive `SHA256SUMS` and `SOURCE`
(commit, tracked-only working-diff hash, workspace-lock hash, packaging-script
hash and hash of the complete archive checksums). To build the executable:

```sh
cargo build --manifest-path /tmp/racktwin-cli-sources/extracted/Cargo.toml \
  -p fabric-cli --bin computwin --locked --offline --release \
  --target-dir /tmp/racktwin-cli-source-build
```

The tracked diff excludes untracked files; the complete archive checksums bind
all actual packaged bytes, including any untracked files admitted by Cargo.
The script hash separately binds the packaging recipe.

This verifies the CLI's production compile inputs, not the entire repository's
fixture-driven test suite in an isolated package, registry publication, installed
Verilog tools, or every other workspace executable. Native authoring still
requires the pinned Verilog toolchain.

The CLI package owns the canonical runtime profile; the repository workload
continues to reference that file through its existing symlink. The workload
itself is outside these crate archives. Native schema text is generated into the
`fabric-dev-context` registry from the authenticated contract bundle; run
`python3 scripts/generate_development_types.py --check` to detect drift. The
contract bundle's bytes, schema URIs and digest semantics remain unchanged.
`fabric-design` supplies its own exact constraint source bytes through an API,
so Tcl evaluator identity does not depend on sibling package layout.


The package-input repair changes the evaluator's source identity because the
Tcl driver hashes its own Rust source. The reviewed deployment policy therefore
uses `computwin.gate-installed-verilog-policy.v1` with the new evaluator digest;
the policy validator rejects v2. The Tcl language profile and framing algorithm
remain unchanged. Previous evaluator pins are rejected before runtime lookup.
This is an explicit identity migration, not backward acceptance of an old pin.
