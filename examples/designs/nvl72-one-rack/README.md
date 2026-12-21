# Configured GB200 NVL72 with four Ethernet planes

This native HDL project preserves the authored network and rack configuration in
`examples/llm-topology/machines/one-rack.intent.yaml` (removed in 9e4c0467; `git show 9e4c0467^:examples/llm-topology/machines/one-rack.intent.yaml` prints it).
Its public compute-rack owner is `DC/HALL/ROW_0/RACK_0`. Native slash paths replace
source dotted paths while retaining the named racks, trays and switches.

The complete configuration has nine racks: one compute rack, four leaf racks and
four spine racks. It contains 18 compute trays, nine NVSwitch trays, 24 leaf and
32 spine switches, and eight passive panels. Each compute tray has four authored
800G NICs partitioned into eight 400G MPO8 faces. The Aria switch part number and
64 parent 800G transceiver groups are source configuration facts. They do not
establish undocumented controller chips or electrical lane mappings.

Ethernet uses 576 physical cable segments with exact authored endpoint identities
and 1m, 6m and 15m lengths. Each plane has explicit NIC reachability and a plane
contract (no shared switch or cable). Support-panel positions retain the source's decimal
lexicographic mate ordering and 128-position, 1U row layout without inventing
panel width, depth or connector offsets.

The 1,296 GPU-to-ASIC NVLink incidences have unknown physical realization and
300mm authored length intent. They are logical relations, absent from physical
cable BOMs and cable-removal simulations. Two sourced ASICs own each switch tray's
terminals; the authored ordinal mapping is illustrative, not a vendor cartridge
pinout. The original source's synthetic physical NVLink cables are deliberately
not presented as realized hardware.

Datacenter, Hall, Row and Plane roles are declared by component specifications;
their ordinary HDL ports carry wires without inventing physical terminals.
Typed parent relationships survive persisted-model and source-free viewer reload.

Run from the repository root:

```sh
computwin validate examples/designs/nvl72-one-rack/design.v
computwin build examples/designs/nvl72-one-rack/design.v -o /tmp/nvl72-one-rack.graph
computwin inspect /tmp/nvl72-one-rack.graph
```

HDL source
attribution is diagnostic only. These configured 800G NICs are not a claim about
the vendor DGX GB200 400G NIC configuration. NVIDIA chip specifications retain
provenance in [the shared catalog](../../../specifications/nvidia/nvl72.json);
unspecified memory capacity, NIC-controller products and mechanical link details
remain unknown.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`, `components.v`, `../../../libraries/devices/nvidia_nvl72.v`
- Library roots: none
- Specifications: `examples/designs/nvl72-one-rack/specifications.json`, `specifications/nvidia/nvl72.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/nvl72-one-rack/design.json` passes.
