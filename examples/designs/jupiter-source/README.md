# Configured Jupiter-inspired sketch

This project is useful for the fixed Clos stage of the design.
[Google's 2022 Jupiter Evolving paper](https://research.google/pubs/jupiter-evolving-transforming-googles-datacenter-network-via-optical-circuit-switches-and-software-defined-networking/)
describes direct connections between aggregation blocks, reconfigured
through MEMS optical circuit switches under centralized control.
A shortest path through this static Clos cannot predict that changing
circuit schedule. For an optical wrap modeled as a logical link see
[TPU7x](../ironwood-tpu7x/README.md). Source retrieved 2026-12-13.

Native translation of the `examples/inspired/jupiter_clos.intent.yaml` (removed in 9e4c0467; `git show 9e4c0467^:examples/inspired/jupiter_clos.intent.yaml` prints it),
using [reusable modules](../../../libraries/devices/jupiter_source.v) and
[source-bound facts](../../../specifications/configured/jupiter-source.json).
This does not describe Google's deployed hardware or verify the paper's
whole-fabric throughput.

```sh
computwin validate examples/designs/jupiter-source/design.v --format json
computwin build examples/designs/jupiter-source/design.v -o /tmp/jupiter-source.graph
computwin inspect /tmp/jupiter-source.graph
```

The exact source resolves 256 servers with two 100G NICs each, 16 leaves,
16 spines and eight cores in 22 racks. Leaf/spine racks pack eight switches;
core racks pack four. Eighteen panels include two 256-face, 11U leaf panels.
All 1536 logical Ethernet paths, 2560 physical cables and 3072 installed
QSFP-DD/MPO12 optic catalog references are independently compared with the
original. Logical plane separation does not imply physical rack isolation.

Authored rack origins, U placement and panel row layout are retained. Synthetic
endpoint coordinates are omitted. CPU/GPU population, electrical lane mapping,
vendor product identities and power remain unknown. No NVLink or chip inventory
is invented. Output authority remains diagnostic_only. Final public and
installed qualification is pending.

Source elevation numbering is top-down. Native `RT_RACK_U` uses bottom-up
starting units, so placements are normalized with
`start_u = rack_units - source_u - height_u + 2`. This preserves the occupied
rack interval; raw source slot labels are not copied as bottom-up coordinates.
The independent oracle derives the same interval from the original typed
source elevation rather than generated display XYZ.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/jupiter-source.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/jupiter-source/design.json` passes.
