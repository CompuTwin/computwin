# Connectivity identities fixture

Executable example for section 4 (netlist connectivity) and section 5
(instance constraints) of `docs/contracts/verilog-design-conventions.md`.

Two generated `server` instances inside a specified `rack2` wrapper export their
NICs as the rack's `up[1:0]` terminals. The top module cables those terminals to
the upper two ports of a four-port leaf through a constant slice alias
(`assign sw_hi = sw_p[3:2]`). Every physical fact (modes, connectors, strands,
length, rack units, exports, containment) is in `devices.json`.

Tests:

- `crates/fabric-engine/tests/verilog_connectivity_identities.rs` (RT-ARCH-122):
  the two cables lower to `r/hosts[i]/server/nic0 <-> sw/p{2+i}`; mutations with a
  dangling required end, duplicate occupancy, incompatible modes, a wrong-width
  binding and a cross-owned export are rejected by name.
- `crates/fabric-engine/tests/verilog_instance_constraints.rs` (RT-ARCH-123):
  `RT_RACK_U` on the two instances of one module binds each independently, exact
  hard clauses survive lowering and persistence, and conflict, capacity,
  missing-fact and unsupported-property diagnostics name the affected instance.
