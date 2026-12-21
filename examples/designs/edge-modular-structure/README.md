# edge-modular-structure

Native translation of `examples/edge/edge_modular_90kw.structure.yaml` (removed in 9e4c0467; `git show 9e4c0467^:examples/edge/edge_modular_90kw.structure.yaml` prints it), separate from its intent counterpart.
The source has 24-position leaf panels (1U), 12 uplinks per leaf,
and no authored installed optics or port-rate facts. Reusable modules preserve
exact cable routes and inventory; unknown geometry stays unknown.

Qualification is in progress.

```bash
computwin validate examples/designs/edge-modular-structure/design.v
computwin build examples/designs/edge-modular-structure/design.v -o /tmp/edge-modular-structure.graph
```

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `examples/designs/edge-modular-structure/specifications.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/edge-modular-structure/design.json` passes.
