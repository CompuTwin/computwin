# Original three-tier CLOS

Native translation of `examples/topologies/clos_design.intent.yaml` (removed in 9e4c0467; `git show 9e4c0467^:examples/topologies/clos_design.intent.yaml` prints it),
with [reusable modules](../../../libraries/devices/clos_source.v) and
[source-bound specifications](../../../specifications/configured/clos-source.json).
The existing small `clos` project is a separate demo.

```sh
computwin validate examples/designs/clos-source/design.v --format json
computwin build examples/designs/clos-source/design.v -o /tmp/clos-source.graph
computwin inspect /tmp/clos-source.graph
```

This exact original configuration has 128 computers, 1024 explicitly declared GPUs,
128 NVSwitch trays, 32 leaves, 32 spines and 16 cores. Four 400G NICs per computer feed
four independent Ethernet domains through exact source panel slots. All 1536
logical Ethernet paths and 2560 physical Ethernet cables retain their original
endpoints and lengths; installed optic catalog identities are retained as opaque
configured references.

Each GPU has eight independent logical NVLink attachments, one to each tray in
its rack:8192 point-to-point incidences. The source's0.3m requirement is retained
as physical intent. Electrical lane width, NVLink rate, GPU memory, ASIC inventory
and mechanical realization remain unknown. No removable physical NVLink cables
are invented; the original8192 synthetic physical NVLink BOM entries are replaced
by logical links. GPU count becomes explicit owned chip hierarchy.

Configured rack origins and authored U remain exact. Generated device/panel and
connector display geometry is omitted. Validation retains unknown-reach warnings;
output authority remains diagnostic_only. The separately authored structure uses
different wiring, incomplete rates and invalid nested Hall roles; its explicit
negative controls are tested separately and it is not an alias
of this project. Final public and installed qualification remains pending.

Source elevation numbering is top-down. Native `RT_RACK_U` uses bottom-up
starting units. Authored native placements normalize them with
`start_u = rack_units - source_u - height_u + 2`. This preserves the occupied
rack interval; raw source slot labels are not copied as bottom-up coordinates.
The independent oracle derives the same interval from the original typed
source elevation rather than generated display XYZ.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/clos-source.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/clos-source/design.json` passes.
