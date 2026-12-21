# ib-fat-tree-128

Native Verilog translation of the ib_fat_tree_128 configured fabric.
Uses reusable module/generate composition, explicit 400 Gbit/s InfiniBand OSFP/MPO8
faces and installed optics, independent rails, source panel schedules and stock
lengths. This generic configuration makes no vendor part or chip inventory claim.
Electrical lane mappings and panel/device connector XYZ remain unknown. Rack
coordinates and rack-unit positions are authored constraints.

Focused independent source parity and actual CLI/source-free checks pass.
Final migration qualification remains pending.

Validation reports `diagnostic_only` evidence. The
`verify.CableLengthFeasibility` warning leaves cable reach unassessed because
connector coordinates are unknown. Authored stock lengths and rack coordinates
do not establish connector reach; add supported physical facts when that check
is required.

From the repository root (pinned authoring toolchain required):

```sh
computwin validate examples/designs/ib-fat-tree-128/design.v
computwin build examples/designs/ib-fat-tree-128/design.v -o /tmp/ib-fat-tree-128.graph
computwin inspect /tmp/ib-fat-tree-128.graph
```

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/infiniband.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/ib-fat-tree-128/design.json` passes.
