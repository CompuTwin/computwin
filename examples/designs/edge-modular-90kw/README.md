# edge-modular-90kw

Authored native translation of the `examples/edge/edge_modular_90kw.intent.yaml` (removed in 9e4c0467; `git show 9e4c0467^:examples/edge/edge_modular_90kw.intent.yaml` prints it), using
shared Verilog rack, panel, row and rotated Clos modules. The default has
48 computers in 12 compute racks, four leaf and two spine switches,
and 192 physical cables. Every configured interface is 25G LC duplex;
installed optics retain the original SFP catalog identity without a vendor part.

`design.json` is the project entry point; `ROWS=1` selects the independently
checked one-row variant. The specification gives exact pin inventories and
passive straight-through continuity. Tcl specifies source rack coordinates and
rack occupancy; original top-down slots are translated to bottom-based U.
Device/panel world coordinates, vendor geometry, electrical lane mappings and
workload consumption remain unknown. The title's power label is not an authored
power budget, and the original header's 100G prose does not override its 25G data.

The original YAML is used only by the independent comparison tests. Native
runtime elaborates these Verilog modules and constraints directly. The companion
structure files are separate corpus examples, not covered by this translation.

Independent source and source-free CLI checks pass; final public qualification remains pending.

```bash
computwin validate examples/designs/edge-modular-90kw/design.v
computwin build examples/designs/edge-modular-90kw/design.v -o /tmp/edge-modular-90kw.graph
computwin inspect /tmp/edge-modular-90kw.graph
```

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `examples/designs/edge-modular-90kw/specifications.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/edge-modular-90kw/design.json` passes.
