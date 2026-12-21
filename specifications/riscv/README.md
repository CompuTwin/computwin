# mesh128 CPU-only source contract, version 1

`mesh128-contract.json` binds the functional execution ABI to the primary project
galatheus-labs/fpga at 46f0967e4d85190850dafd8bfb44af4afe7aaea7.
Source retrieval/inspection date: **2026-10-26**. All paths in its `sources` array
are relative to that repository root, including the vendored PicoRV32 CPU.
Each of the twelve source files has a SHA-256. This is the CPU-only mesh128
variant; meshfluid and its accelerator are separate designs.

## Source correspondence

The six [mesh modules](mesh128/rtl/) and [PicoRV32](vendor/picorv32/picorv32.v)
are unmodified copies of the seven Verilog files from that revision. The mesh
modules use the [MIT license](mesh128/rtl/LICENSE). PicoRV32 retains its
[ISC license](vendor/picorv32/COPYING). The five upstream scripts and runtime
files remain part of the full source contract. The links below point to the
bundled RTL and the pinned upstream sources for those five files.

- Build script, lines 4–26
  explicitly takes `16 8` to generate `mesh_16_8` with NX=16, NY=8. The
  checked-in `mesh_256` wrapper and default build arguments are **16×16**;
  its filename does not establish a 128-core instance. The selected contract
  requires 16×8 and all 128 row-major core/bank identities.
- [Node, lines 13–53](mesh128/rtl/mesh_node.v#L13-L53)
  defines 8,192 32-bit words per bank, byte strobes, bank selection from address
  bits 22:15, reset PC `id*32768`, and stack top `(id+1)*32768`. The aggregate
  RAM address interval for this shape is `[0, 0x400000)`. CPU MMIO reads ID at
  `0x10000010`, count at `0x10000014`, and status at `0x10000040`.
  Unmapped reads return `0xdeadbeef`; this is not additional RAM.
- [Vendored CPU defaults, lines 62–90](vendor/picorv32/picorv32.v#L62-L90)
  and node parameters establish RV32I, no compressed ISA, multiply, divide or
  interrupts. Byte-lane mapping and the runtime use little-endian memory.
  Enabled cycle counters do not imply a complete privileged RISC-V machine.
- Firmware builder, lines 31–63
  uses `-march=rv32i -mabi=ilp32`, per-core link addresses and stack tops;
  runtime entry, lines 1–13
  writes `0x80000000 | (main_return & 0xffff)` to status. This is the software
  return convention. RTL completion instead means **every status is nonzero**;
  writing zero does not complete. Nonzero exit codes must be checked by software.
- [SoC, lines 15–76](mesh128/rtl/mesh_soc.v#L15-L76)
  establishes the host registers recorded in the contract. Host bank access
  uses offsets `[0x8000,0x10000)` in the selected bank and works only stopped.
  Start clears status/counters/protocol state, **preserving SRAM**. Reload or
  initialize RAM explicitly for a deterministic fresh run. Control bit 0
  starts, bit 1 reports done and clears on a control read; stop at offset 48
  ends execution. Traps report failure 1; watchdog reports failure 3.
- [Fabric, lines 11–30](mesh128/rtl/mesh_fabric.v#L11-L30)
  and [router, lines 1–25](mesh128/rtl/mesh_router.v#L1-L25)
  define a rectangular mesh (no wraparound links), XY routing and separate
  request/response networks. Remote loads/stores use 67-bit packets containing
  destination, source, byte offset, strobes and data. A software torus can map
  neighbors onto that mesh without changing the physical topology.
- [Wrapper, lines 2–16](mesh128/rtl/mesh_256.v#L2-L16)
  with the [AXI adapter](mesh128/rtl/mesh_axi.v)
  and packager, lines 24–45
  expose a 16-bit-address, 32-bit-data AXI-Lite control boundary. The existing
  build links to a U250/XDMA shell; the custom kernel is not a standalone PCIe
  endpoint. Host memory coherence is unsupported. Standalone endpoint,
  physical clock and physical link bandwidth remain unknown (`null`). Demo
  adapters, dimensions and hierarchy counts must be labeled authored assumptions.

## Admission and verification

`examples/workloads/riscv-life/chip_contract.py` supplies `load_contract(path)`
and `verify_sources(contract, source_root)`. Admission rejects duplicate JSON
keys, unsupported content/version, unsafe source paths and all shape/ABI/hash
changes. Its canonical JSON SHA-256 pins the **entire** versioned contract,
including the manifest: changing source bytes and replacing their claimed hash
cannot authorize a new design. Key order and whitespace may change. Fact or
format changes require a new explicit version and loader support; old versions
must be rejected when replaced. Verification also rejects missing files and
symlinks escaping the supplied source root. Git metadata is unnecessary for
archived checkouts because every declared source byte is checked.

Run the focused tests from the CompuTwin repository root with

```sh
python3 -m unittest discover -s tests/workloads/riscv_life -p 'test_chip_contract.py'
```

The [functional RTL check](../../examples/workloads/riscv-life/README.md#checks-and-defined-failures)
uses `verify_rtl_sources(contract, source_root)` with this repository’s
`specifications/` directory. It checks all seven Verilog files against the
unchanged twelve-file contract. For independent verification of every input
use `--fpga-source` with the upstream root. That path calls `verify_sources`
and still requires all twelve files.

## Evidence limits

New verification on 2026-10-26: admission tests first failed because
admission was absent, then passed. The final six-test suite also rejects
deliberately disabled duplicate-key and source-hash guards (one and twelve
failures respectively), confirming those negative cases exercise the guards. Actual pinned checkout verification passed
for all twelve sources. Independent byte mutations of each of the twelve
files were rejected; an escaping symlink was rejected. Tests also reject
shape/ABI/coherence/completion/host-window changes, traversal, duplicate keys,
missing sources and substituted source hashes. These are source correspondence
and runtime admission checks, not simulation, synthesis or hardware receipts.

The upstream `riscv/mesh128/results/` directory contains historical simulation,
reset hardware, timing and thermal receipts. They are **historical upstream
claims**, not new RackTwin verification, and are not used to infer current
physical timing, bandwidth, power or hardware deployment. No firmware binary
is claimed by this source-only contract: later workload builds must record
their own artifact and compiler identities.

RT500 remains in progress until the configured 128-core elaboration and
registered structural wrapper correspondence are independently validated.
The bundled behavioral RTL supplies functional evidence. CompuTwin reads
the structural wrappers for the physical design. Functional instruction execution must be reported separately from RTL
simulation and physical cycles. This step did not run synthesis, routing,
hardware deployment or `make test-k8s`.
