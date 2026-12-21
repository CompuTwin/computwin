# enterprise-structure

Native translation of `examples/enterprise/enterprise_240kw.structure.yaml` (removed in 9e4c0467; `git show 9e4c0467^:examples/enterprise/enterprise_240kw.structure.yaml` prints it), separate from its intent counterpart.
The source has 64-position leaf panels (2U), 32 uplinks per leaf,
and no authored installed optics or port-rate facts. Reusable modules preserve
exact cable routes and inventory; unknown geometry stays unknown.

Qualification is in progress.

```bash
computwin validate examples/designs/enterprise-structure/design.v
computwin build examples/designs/enterprise-structure/design.v -o /tmp/enterprise-structure.graph
```

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `examples/designs/enterprise-structure/specifications.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/enterprise-structure/design.json` passes.
