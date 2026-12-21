# RISC-V datacenter demo model

The default structural design contains 16 chips and 2,048 cores across two
racks, two trays per rack, two boards per tray, and two chips per board.
Each chip binds to the pinned 16×8 CPU-only mesh128 source contract in
`specifications/riscv/`. Each core has a 32KiB SRAM bank; mesh adjacency models
the functional projection of the RTL's separate request and response fabrics.

Board, tray, rack, PCIe adapter and network geometry are authored demo
assumptions. Unknown hardware rates and physical characteristics remain unknown.
The FPGA kernel supplies AXI-Lite control; the proposed host bridge is a demo
adapter, not a qualified standalone PCIe implementation.

The modeled core-zero `ingress` identifies the origin of the mesh for discovery
and provides a functional transport anchor. It is **not an RTL CPU port** and
does not imply physical host traffic traverses core zero. Actual stopped-chip
host SRAM access uses the SoC bank-selection mux to access each selected bank.
Inter-chip Life halos are explicitly host-mediated between chip runs.

Build with the pinned Verilog toolchain:

```sh
computwin build examples/designs/riscv-datacenter/design.v \
  -o /tmp/riscv-datacenter.graph
computwin view examples/designs/riscv-datacenter/design.v
```

The model supports the end-to-end correctness demo. It does not establish
manufacturability, bandwidth, timing, coherence or communication efficiency.
