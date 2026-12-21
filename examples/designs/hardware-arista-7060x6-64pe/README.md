# Arista 7060X6-64PE configured product fixture

Entry point: [`design.v`](design.v) with [`design.json`](design.json).
This small three-rack design selects exact switch part `DCS-7060X6-64PE-F` for one leaf
and one spine. Each switch has 64 high-speed OSFP cages, 2 rack unit(s),
and 128 configured 400G optical faces. One generic 1U computer has two faces;
two 2 m host cables and two 8 m leaf/spine cables use authored MPO12 shells.

The manifest imports shared [device modules](../../../libraries/devices/hardware_reference.v),
[physical wiring](../../../libraries/topologies/product_reference.v) and
[configured specifications](../../../specifications/configured/hardware-reference.json).
[`constraints.tcl`](constraints.tcl) declares rack origins and top-down U placement.
The reusable wiring module uses generate to instantiate each distinct face's cable.

```sh
computwin validate examples/designs/hardware-arista-7060x6-64pe/design.v
computwin build examples/designs/hardware-arista-7060x6-64pe/design.v -o /tmp/hardware-arista-7060x6-64pe.graph
computwin inspect /tmp/hardware-arista-7060x6-64pe.graph
```

The output graph directory contains `system-model.json` and its integrity companion.
Saved-model inspection needs neither HDL nor an elaborator. Hardware inventories
remain partial: auxiliary ports, chip internals, power and missing dimensions are
unknown. The configured optical faces do not establish electrical lane mapping,
polish, keying or pin/hole roles. Generated legacy display offsets are replaced
by explicit U placement; no device XYZ is invented.

The [provenance record](../../../specifications/configured/hardware-reference.sources.json)
retains exact primary document revisions, hashes, locators and explicit unknowns
from the original conformance fixtures. Configured optic geometry and vendor
platform capabilities are different facts; this is not a compatibility or current
orderability claim. The SN5600 exact historical SKU's lifecycle caveat is retained.
The QM9700 project explicitly uses InfiniBand; the other projects use Ethernet.

Focused qualification:

```sh
cargo test -p fabric-engine --test integration_7 verilog_hardware_reference::
cargo test -p fabric-cli --test integration_4 verilog_hardware_reference::
```

The independent regression compares the original pinned source inventory, physical
endpoints, lengths and placement, including count-preserving mutation controls.

CLI validation passes under `diagnostic_review` with two warnings:
`graph.uniform_degree` distinguishes populated from spare switch ports;
`verify.CableLengthFeasibility` leaves all four cables unassessed because exact
connector positions are unknown. Authored stock lengths are preserved, and no
connector geometry is invented to suppress these warnings.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`, `../../../libraries/devices/hardware_reference.v`, `../../../libraries/topologies/product_reference.v`
- Library roots: none
- Specifications: `specifications/configured/hardware-reference.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/hardware-arista-7060x6-64pe/design.json` passes.
