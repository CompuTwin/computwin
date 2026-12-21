# Third-party code and examples

Project-authored code is MIT OR Apache-2.0. Dependencies and fetched upstream
code retain their own licenses.

- Native RackTwin is MIT OR Apache-2.0. Native runtime bundles include their
  license directory, including the license for the bundled Z3 library.
- The optional embedded viewer includes Godot 4.7.2's official single-threaded
  web runtime (MIT) and its third-party components. Its export copies
  `Godot-LICENSE.txt` and `Godot-COPYRIGHT.txt` from
  `packages/extension/viewer-src/` beside the runtime; those unmodified notices
  come from the `4.7.2-stable` tag of `godotengine/godot`. Revisit the notices
  when updating export templates. The shared RackTwin scene/assets retain their
  repository licenses.
- Node dependencies are identified by `package-lock.json`. The development
  extension packager copies their installed packages, including license files.
- The model store (`crates/fabric-engine/src/model_store.rs`, RT-ARCH-814) links SQLite through
  `rusqlite =0.42.0` with its `bundled` feature (`libsqlite3-sys`), compiled from the amalgamation
  source the crate vendors. SQLite is in the public domain; `rusqlite` and `libsqlite3-sys` are
  MIT. The dependency is behind the engine's `verilog` feature and in no other crate.
- The Python topology package and `memdev-hints` have no runtime dependencies.
- The RISC-V Life simulation includes six [mesh modules](specifications/riscv/mesh128/rtl/)
  by Brian Guarraci under [MIT](specifications/riscv/mesh128/rtl/LICENSE) and
  [PicoRV32](specifications/riscv/vendor/picorv32/picorv32.v) by Claire Xenia Wolf
  under [ISC](specifications/riscv/vendor/picorv32/COPYING). The
  [source contract](specifications/riscv/mesh128-contract.json) records the
  FPGA repository revision and the digest of each unmodified Verilog file.
- The C/MPI mapping example vendors yyjson 0.13.0 under MIT. Its unmodified
  source, upstream revision and license are in
  `examples/mpi-mapping/vendor/yyjson/`; it requires no global JSON-library install.
- The Julia stencil uses JSON.jl under MIT, with its dependency versions recorded
  in `examples/portable-stencil/julia/Manifest.toml`.
- Chapel and Julia toolchains are external prerequisites; their downloaded
  archives, builds and caches are not part of the project's source archive.
- The case studies fetch HPCG, minGPT, PyTorch tutorials and NVIDIA CUDA samples
  into isolated local checkouts. Their source locations and revisions are in
  `examples/case_studies/upstream.json`; the fetcher retains upstream license
  files. These upstream checkouts are not redistributed in the source archive.

The stencil implementations under `examples/portable-stencil` implement the
documented numerical operation and use standard language facilities. They do
not contain copied HPCG kernels. The separate HPCG case studies compile actual
upstream kernels from the explicitly fetched checkout.

The site-to-die Fursoy example includes the unmodified Fursoy Slice-1 RISC-V
CPU RTL, copyright 2026 Fursoy CPU Contributors, under the
[Apache License 2.0](examples/designs/site-to-die-fursoy/vendor/fursoy-cpu/LICENSE).
See its [provenance](examples/designs/site-to-die-fursoy/vendor/fursoy-cpu/PROVENANCE.txt)
for the upstream commit and file selection.
