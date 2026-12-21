# Facility evolution 04_weighted_trunks

Full original engine comparison, source-free persistence and the CLI journey
pass. Final public qualification is pending. This full 32-computer project
preserves `examples/facility/evolution/04_weighted_trunks.intent.yaml`: all
inventory, optics, physical cable stock, rack placements and corridors from
step03, plus the original's authored mechanics.

The Datacenter `physical_context` declares the `mpo8_400g_fiber` class: 8
strands, MPO8, fiber, 0.38 kg/m, 8 mm, 0.08 m bend radius, from
`demo-vendor-trunk-spec`. Every cable resolves to it from its exact strands,
connector and medium. The measured 3.20 kg/m `measured-vendor-bundle` trunk is
a typed rack pair, `HALL/LEAF_ROW/racks[2]/rack` and `HALL/SPINE_ROW/rack`,
named relative to the Datacenter. Pathway `max_kg_per_m` limits are kept as
authored.

The original's `trunk.*` class override is not carried over. Class inference
already selects the same class for all 128 cables, and the per-cable oracle
checks this.

```sh
computwin validate examples/designs/facility-evolution-04_weighted_trunks/design.v
computwin build examples/designs/facility-evolution-04_weighted_trunks/design.v -o /tmp/facility-04_weighted_trunks.graph
```

No route is assigned. The DXF path is provenance only, and the source
room-height contradiction and out-of-bounds uplink geometry remain visible.
Connector coordinates and vendor model identities remain unknown.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/facility-evolution-04_weighted_trunks.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/facility-evolution-04_weighted_trunks/design.json` passes.
