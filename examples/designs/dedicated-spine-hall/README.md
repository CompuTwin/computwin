# Dedicated spine hall

Eight compute racks and four leaves occupy the compute hall. Two spines occupy a separate hall. Explicit Verilog wiring preserves all 32 compute links and 32 uplinks, with configured 25G SFP LC optics.

Rack origins and bottom-up U slots are explicit. Connector world geometry and
electrical lane mapping remain unknown; no chip inventory or vendor identity is
inferred. Cable reach remains unassessed without endpoint geometry, and spare
switch ports remain in the inventory.

Run from the repository root:

```sh
computwin validate examples/designs/dedicated-spine-hall/design.v --format json
computwin build examples/designs/dedicated-spine-hall/design.v -o /tmp/dedicated-spine-hall.graph
computwin inspect /tmp/dedicated-spine-hall.graph
```

Complete source relation comparisons and actual source-free CLI journeys pass.
Source-template placement and orientation mutation checks also pass.
The final candidate gate remains pending.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `examples/designs/dedicated-spine-hall/specifications.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/dedicated-spine-hall/design.json` passes.
