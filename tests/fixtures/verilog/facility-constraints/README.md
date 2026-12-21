# Facility constraints negative fixture

Owned native counterpart of `examples/facility/constraints/facility_constraints.intent.yaml`.
It is a regression input, not a positive release example.

The original declares PDU A as an 80 kW cap over `DC/HALL/ROW_*`, but no
device in it has a power fact. The original only described the cap and never
assessed it. `power.tcl` authors the same cap as an explicit native power budget,
which admission must reject because the members' power is unknown. A hard cap
cannot be enforced, and no power is invented.

Without `power.tcl`, the same project is a separately labeled corrective control.
It must match the original's full inventory, placement, optics, facility
geometry (both obstacles), pathways, policies, cable mechanics, trunk groups,
splits and diagnostics. See `crates/fabric-engine/tests/verilog_facility_mechanics.rs`.
