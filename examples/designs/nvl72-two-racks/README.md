# Two configured GB200 NVL72 racks with four Ethernet planes

This native project preserves `examples/llm-topology/machines/two-racks.intent.yaml` (removed in 9e4c0467; `git show 9e4c0467^:examples/llm-topology/machines/two-racks.intent.yaml` prints it),
including the inter-rack Ethernet fabric. The compute-rack owner scope is
`DC/HALL/ROW_0`, containing `RACK_0` and `RACK_1`. Both racks use configured GB200;
this project does not alias the different GB300 example.

There are ten racks, 36 compute trays, 18 NVSwitch trays, 24 leaf and 32 spine
switches, and eight 72-position panels. The network contains 1,152 physical
Ethernet segments and four explicitly isolated planes. Per-leaf uplinks retain
the original rotated round-robin destination and port allocation. Each panel
retains the authored 128-position, 1U row layout; unused capacity does not create
connectors or cables.

The project shares [configured components](../nvl72-one-rack/components.v) and
[specifications](../nvl72-one-rack/specifications.json) with the one-rack example.
Its 2,592 NVLink incidences retain GPU/ASIC ownership and 300mm length intent,
with unknown mechanical realization and no fabricated physical NVLink BOM.
Configured NIC rates and ordinal mapping are authored assumptions; undocumented
controller, lane, memory and cartridge facts remain unknown.

Datacenter, Hall, Row and Plane roles are declared by component specifications;
their ordinary HDL ports carry wires without inventing physical terminals.
Typed parent relationships survive persisted-model and source-free viewer reload.

Run from the repository root:

```sh
computwin validate examples/designs/nvl72-two-racks/design.v
computwin build examples/designs/nvl72-two-racks/design.v -o /tmp/nvl72-two-racks.graph
computwin inspect /tmp/nvl72-two-racks.graph
```

Source attribution remains diagnostic only.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`, `../nvl72-one-rack/components.v`, `../../../libraries/devices/nvidia_nvl72.v`
- Library roots: none
- Specifications: `examples/designs/nvl72-one-rack/specifications.json`, `specifications/nvidia/nvl72.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/nvl72-two-racks/design.json` passes.
