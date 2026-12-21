# Multi-lane harness fixture

Executable example for the multi-lane harness branch face rule in
`docs/contracts/verilog-design-conventions.md` (RT-ARCH-122). It is
illustrative, not a vendor product claim: an eight-lane MPO16 spine face fans
out through one passive harness to two four-lane MPO8 leaf faces. The strand
map is authored explicitly (MPO16 lane j = positions j and j+8 reaches MPO8
lane k = positions k and k+4).

`crates/fabric-engine/tests/verilog_multilane_harness.rs` compiles this
directory, checks it equals the test's own fixture builder, and asserts the
eight lane-exact legs.
