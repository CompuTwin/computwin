# Facility constraints (corrective control)

Native counterpart of `examples/facility/constraints/facility_constraints.intent.yaml`.
It preserves the original's 32-computer fabric, installed optics, authored rack
spacing, room geometry (both obstacles), pathways, policies, cable mechanics,
trunk groups and splits. The project uses `libraries/devices/facility_evolution.v`,
the shared decimal permutation in `libraries/topologies/edge_enterprise.v`, and
`specifications/configured/facility-constraints.json`.

```sh
computwin validate examples/designs/facility-constraints/design.v
computwin build examples/designs/facility-constraints/design.v -o /tmp/facility-constraints.graph
```

The original declares PDU A as an 80 kW cap over `DC/HALL/ROW_*`, but no device
in it has a power fact, and the original only described the cap without ever
assessing it. This project therefore carries no power budget: that is the
corrective control. Authoring the same cap natively (the negative fixture
`tests/fixtures/verilog/facility-constraints/power.tcl`) is rejected because the
members' power is unknown; no power is invented. Connector positions, measured
panel mechanics and vendor model identities remain unknown. See
`crates/fabric-engine/tests/verilog_facility_constraints_public.rs`.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/facility-constraints.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/facility-constraints/design.json` passes.
