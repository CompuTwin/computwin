# Dragonfly intent fabric

Four groups contain 128 computers and sixteen configured 32-port switches.
The default retains 32 racks, 640 installed SFP/LC 100 Gbit/s optics and 158
physical cables: 128 endpoint attachments, 24 local mesh links and six global
links. Spare switch ports and their configured optics remain in the model.
Reusable Dragonfly and rotating-tier port mappers express all wiring; this project selects source-configured LC duplex cables independently.
`RACKS_PER_GROUP` selects one through four eight-computer racks in each group.

These are configured generic products with no asserted vendor SKU, chip inventory
or electrical lane map. Tcl supplies original group layout, rack coordinates and rack units;
connector positions and individual device world geometry remain unknown.
The intent original has four logical DragonflyGroup scopes and no physical Rows.
The separate [structure variant](../dragonfly-source-structure/README.md) preserves
the pinned structure original’s physical Row ownership. RT186 exact source, persistence and CLI checks now pass for both variants, with
independent review. Earlier shared-source results do not establish this distinction.
Final public qualification remains pending.

Validation reports unassessed reach for all 158 cables because connector geometry is unknown; no cables are omitted from the check.

From the repository root with the pinned authoring toolchain:

```sh
computwin validate examples/designs/dragonfly-source/design.v
computwin build examples/designs/dragonfly-source/design.v -o /tmp/dragonfly-source.graph
computwin inspect /tmp/dragonfly-source.graph
```


## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/dragonfly-source.json`, `examples/designs/dragonfly-source/scope.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/dragonfly-source/design.json` passes.
