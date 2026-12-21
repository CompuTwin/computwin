# Dual-row leaf fabric

Two rows of four racks reuse the small-datacenter rack and wiring modules. The default has 32 configured 1U computers, four leaves, two spines, passive panels and installed 25G SFP LC optics.

Rack origins and bottom-up U slots are explicit. Connector world geometry and
electrical lane mapping remain unknown; no chip inventory or vendor identity is
inferred. Cable reach remains unassessed without endpoint geometry, and spare
switch ports remain in the inventory.

Run from the repository root:

```sh
computwin validate examples/designs/dual-row-leaf/design.v --format json
computwin build examples/designs/dual-row-leaf/design.v -o /tmp/dual-row-leaf.graph
computwin inspect /tmp/dual-row-leaf.graph
```

Complete source relation comparisons and actual source-free CLI journeys pass.
Source-template placement and orientation mutation checks also pass.
The final candidate gate remains pending.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `examples/designs/dual-row-leaf/specifications.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/dual-row-leaf/design.json` passes.
