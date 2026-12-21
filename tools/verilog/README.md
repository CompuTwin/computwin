# Pinned native Verilog toolchain

For a first build, [set up the CLI](../../docs/site/cli/docs/learning/setup.md).
The CLI embeds Yosys and Tcl. The separate installation below supplies
the command-line tools used by native development checks and trusted replay.

`yosys-source.json` pins Yosys 0.70, commit
`28ba3cb926fe376fa05ebfc1b921747d011d4557`, and every required submodule archive
by SHA-256. `install.py` builds a native executable for Linux x86-64 or macOS
arm64. The structural frontend profile is `computwin.verilog-2005.v1` and the
installed toolchain format is `computwin.installed-verilog.v1`. Each accepts one
version and rejects any other as `unsupported {what} format: found {found},
accepted {accepted}`. The complete native compiler/build version remains in
model evidence and therefore affects model integrity digests.

Build prerequisites: Python 3.12+, CMake 3.28+, Ninja, bison 3.6+, flex 2.6+,
a C++20 compiler (GCC 12.2 on Linux; Apple Clang 21
on macOS). The tested recipe uses CMake 4.4.4, Ninja 1.13.2, bison 3.8.2 and
upstream flex 2.6.4 (Apple’s system flex generates incompatible C++ signatures). `CXX` selects the compiler and `COMPUTWIN_BUILD_JOBS` controls build
parallelism (default 4). Reproducibility is for identical source and host build
tools on a platform, not across different compilers or operating systems.

```sh
python3.12 tools/verilog/install.py --output /tmp/computwin-hdl --cache /tmp/hdl-cache
export PATH="/tmp/computwin-hdl/bin:$PATH"
python3 tools/verilog/check_toolchain.py
cargo test -p fabric-verilog
cargo run -p fabric-cli -- validate examples/designs/minimal-leaf-spine/design.v
cargo run -p fabric-cli -- build examples/designs/rack-to-chip/design.v -o /tmp/fabric.graph
cargo run -p fabric-cli -- inspect /tmp/fabric.graph
```

The installer refuses to overwrite an installation. Its cache contains only
hash-addressed source archives and the pinned Python archive; every archive is
verified again before use. Source builds enable `read_verilog`, `hierarchy`,
`write_json`, `chparam`, `setattr` and `flatten` (used by topology tests). Synthesis integrations, ABC, Slang and
Yosys's Tcl and gzip/FST integrations are unnecessary for the admitted structural language.
The source archive lacks release-tag distance metadata, so the recipe supplies
zero distance for this exact release commit. It does not alter functional Yosys
source or rewrite the executable's reported native compiler identity.

`python-runtime.json` pins Python Build Standalone, including native Tcl 9.0.4.
The installed `tclsh` launcher uses its adjacent interpreter with `-I -B`.
Neither authoring tool uses Python package dependencies. The source-built CLI
can launch its own Yosys fallback. `COMPUTWIN_YOSYS` selects an external
executable instead. Release launchers can select their bundled Yosys and add
the bundled tools to `PATH`.

Ordinary CLI constraint evaluation uses embedded Tcl by default. For external
Tcl evaluation, keep the complete installation's `bin` first on `PATH`.
Selecting `COMPUTWIN_YOSYS` alone does not select Tcl. External evaluation
checks for Tcl 9.0.4 and reports a mismatched runtime as an environment error.
Trusted replay also verifies the installation and evaluator identities.

## Reproducible installation

Builds set the upstream commit's `SOURCE_DATE_EPOCH`, deterministic archive
metadata and compiler prefix maps. The installed closure contains no staging
paths or compilation cache. `SHA256SUMS` covers every regular file and file
symlink, sorted by path. Escaping links, directory links and bytecode not shipped
in the pinned Python archive are rejected. Use of installed tools must leave
this manifest unchanged. License texts accompany the runtime.

```sh
python3 tools/verilog/test_native_yosys.py
python3 tools/verilog/test_install_reproducible.py
COMPUTWIN_TEST_VERILOG_INSTALL=1 COMPUTWIN_TEST_VERILOG_INSTALL_CACHE=/path/to/cache \
  python3.12 tools/verilog/test_install_reproducible.py
```

The full regression builds into differently named directories, requires equal
manifest digests, checks for embedded build paths, checks relocation and verifies
that a one-byte Tcl launcher change changes only its own manifest entry.

Verified installation pins (full `SHA256SUMS` digest):

| Platform | Pin |
| --- | --- |
| Linux x86-64 | `da4e84f56ea6cce277f2db66133c9471cd7f8c6dc504767fd5d78305b6aedd1c` |
| macOS arm64 | not re-pinned by RT-ARCH-810; run `python3 tools/verilog/test_install_reproducible.py` with the install enabled on macOS arm64 to record it |

The canonical gate's deployment policy
pins the reviewed Linux manifest, installer/license inputs and evaluator source.
The verifier checks the closure before
supplying replay variables. Regenerate policy pins only from reviewed inputs
and verified reproducible installations.

Native Yosys has no JIT startup cache and does not require the retired
cold-start serialization workaround. A 24-process cold-start probe on the
shared cluster completed in 11.35 seconds (all processes below 12 seconds),
versus 61.22 seconds for the former runtime's shared-empty-cache probe. Warm
batches were 11.24 and 1.56 seconds respectively: this is evidence about cold
startup contention, not a universal throughput improvement. No OS page-cache
eviction was performed. End-to-end suites still include separately bounded
Tcl evaluation; size test concurrency to the available CPU budget.

`make test-hdl` checks installed locks before running conformance tests.
`make test-diag-native` runs the native diagnostic matrix. `make test-k8s` is
the full gate; narrower successes do not establish that it passed.

## Installed product

`scripts/release/assemble.py` packages the tools, standard libraries,
specifications and canonical projects. `--verilog-toolchain` reuses a verified
installation. The assembler supports Linux x86-64 and macOS arm64. On Linux,
build the CLI with `RUSTFLAGS='-C link-arg=-Wl,-rpath,$ORIGIN/../lib'` so assembly
can bundle its non-glibc shared dependencies.

```sh
python3 tools/verilog/smoke.py --bundle /path/to/assembled/computwin-package
```

The relocated-product smoke validates, builds and inspects minimal-leaf-spine
and rack-to-chip, checks physical inventory and unknown hardware facts, then
hides authoring tools and inputs and checks saved-model inspection again.
Normal use must not change installed bytes. Consumers load `system-model.json`
with its `trust/system-model.json` integrity sidecar; keep both files together.
