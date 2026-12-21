# Simulating the chip top

CompuTwin reads only the ports of `rtl/fs_chip.v` and `rtl/fs_dram.v`; their bodies are for a simulator. No
test here depends on one. Upstream's RTL is SystemVerilog (packages, typedef'd ports, unpacked arrays), so
the simulator must read SystemVerilog; upstream's own flow uses Verilator. `fursoy_s1_soc.sv` pulls in the
rest of the SoC with `include`, so it is the only upstream file named on the command line.

Verilator, from this directory. Not run: Verilator is not installed on the machine this was written on, so
this command is untested.

```sh
V=vendor/fursoy-cpu/rtl
verilator --lint-only -Wno-fatal --top-module fs_chip \
  -I$V/core -I$V/platform -I$V/common \
  $V/platform/fursoy_s1_soc.sv rtl/fs_chip.v rtl/fs_dram.v
```

## What was tried

- Icarus Verilog 13.0 (`iverilog -g2012 -I $V/core -I $V/platform -I $V/common -s fs_chip
  $V/platform/fursoy_s1_soc.sv rtl/fs_chip.v`) fails on upstream's SystemVerilog: syntax errors in
  `fursoy_s1_fma.sv`, `fursoy_s1_l1d.sv`, `fursoy_s1_rob.sv` and `fursoy_s1_soc.sv`. The real SoC does not
  compile there. This is a limit of that simulator, not a finding about upstream.
- The pinned Yosys (`read_verilog -sv`) also fails on `fursoy_s1_pkg.sv`. CompuTwin never needs it to.
- The authored glue does compile and run under Icarus with a stand-in for `fursoy_s1_soc` that has the same
  connected ports (outputs tied to zero, a UART byte pair injected): `fs_chip` (with `CLKS_PER_BIT = 4`)
  frames the bytes `A5` and `3C` on `uart_tx` with start and stop bits, `tdo` repeats `tdi` after `tck`, and
  `fs_dram` elaborates beside it. That checks the glue only. The stand-in and its testbench were scratch
  files and are not checked in.

CompuTwin's own check of the chip top is the one it makes of every die: its ports, directions and widths
against the specification, and the test that every input of the SoC is connected in `fs_chip.v` and every
DRAM link name and width equals upstream's (`cargo test -p fabric-cli --test integration_5 --
verilog_site_to_die_fursoy`).
