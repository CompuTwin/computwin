# Permuted breakout fabric

Four racks contain 16 configured computers connected to two leaves through an explicit fixed permutation. A single spine completes the 25G SFP LC fabric. The original permutation determines both endpoint pairing and panel-face ordering.

Rack origins and bottom-up U slots are explicit. Connector world geometry and
electrical lane mapping remain unknown; no chip inventory or vendor identity is
inferred. Cable reach remains unassessed without endpoint geometry, and spare
switch ports remain in the inventory.

Run from the repository root:

```sh
computwin validate examples/designs/permuted-breakout/design.v --format json
computwin build examples/designs/permuted-breakout/design.v -o /tmp/permuted-breakout.graph
computwin inspect /tmp/permuted-breakout.graph
```

Complete source relation comparisons and actual source-free CLI journeys pass.
Source-template placement and orientation mutation checks also pass.
The final candidate gate remains pending.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `examples/designs/permuted-breakout/specifications.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/permuted-breakout/design.json` passes.
