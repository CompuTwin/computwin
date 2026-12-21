# Facility evolution 03_column_bypass

Full original engine comparisons, source-free persistence and fresh release CLI
workflows pass. Final public qualification remains pending. This full 32-computer project preserves
`examples/facility/evolution/03_column_bypass.intent.yaml`: all inventory, optics,
physical cable stock, rack placements and the straight, west and east corridors.
The straight corridor remains explicitly blocked by the column. It shares
`libraries/devices/facility_evolution.v` and the existing decimal permutation in
`libraries/topologies/edge_enterprise.v` with steps01/02.

```sh
computwin validate examples/designs/facility-evolution-03_column_bypass/design.v
computwin build examples/designs/facility-evolution-03_column_bypass/design.v -o /tmp/facility-03_column_bypass.graph
```

No route is assigned: corridor descriptions and the shortest-valid policy do not
select a cable path or prove an optimum. Connector coordinates, cable mass,
cross-section and vendor model identities remain unknown. The source room-height
contradiction and out-of-bounds uplink geometry remain visible. DXF paths are
provenance only; no CAD import is claimed. Fill, load, reach and shortest-path
feasibility remain unassessed until the required facts and assignments exist.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/facility-evolution-03_column_bypass.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/facility-evolution-03_column_bypass/design.json` passes.
