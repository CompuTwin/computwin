# Facility evolution 02_column_introduced

Full original engine comparisons, source-free persistence and fresh release CLI
workflows pass. Final public qualification remains pending. This project preserves the full original
32-computer fabric, physical cable stock, installed optics, authored rack spacing,
room geometry, pathways and policies from `examples/facility/evolution/02_column_introduced.intent.yaml`. The facility evolution projects
use `libraries/devices/facility_evolution.v`, the shared decimal permutation in
`libraries/topologies/edge_enterprise.v`, and explicit configured specifications.

```sh
computwin validate examples/designs/facility-evolution-02_column_introduced/design.v
computwin build examples/designs/facility-evolution-02_column_introduced/design.v -o /tmp/facility-02_column_introduced.graph
```

No route is assigned: the original policy describes an objective but does not
choose a physical route. Connector positions, measured panel mechanics, cable
mass/cross-section and vendor model identities remain unknown. Legacy generated
display coordinates are not copied into connector evidence. The declared upper
pathway leaves its room's z bounds; the source height also differs from its y
extent. These inconsistencies remain visible and are not repaired. DXF/import
paths, if present, are provenance only. Shortest-path optimization and fill/load
feasibility are unassessed.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/facility-evolution-02_column_introduced.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/facility-evolution-02_column_introduced/design.json` passes.
