# GB200 NVL72 logical rack

The [NVIDIA GB200 tuning guide](https://docs.nvidia.com/multi-node-nvlink-systems/multi-node-tuning-guide/system.html)
covers both 36 × 2 and 72 × 1 arrangements. The single-rack version
has 18 four-GPU compute trays and nine switch trays. The [Prometheus
comparison](../meta-prometheus-bag/README.md) instead models the published
two-rack Catalina network endpoints and their CPU ratio. The common
domain size does not establish common chassis wiring.
Online guide retrieved 2026-12-13.

Build one rack of source-backed GB200 chip/tray inventory with an explicitly
illustrative logical NVLink connection pattern:

```sh
computwin validate examples/designs/nvl72-gb200/design.v
computwin build examples/designs/nvl72-gb200/design.v -o /tmp/nvl72-gb200.graph
computwin inspect /tmp/nvl72-gb200.graph
```

`design.json` imports the [NVIDIA device modules](../../../libraries/devices/nvidia_nvl72.v),
the [logical rack topology](../../../libraries/topologies/nvidia_nvl72_logical.v),
the [source-backed specifications](../../../specifications/nvidia/README.md) and
the separate illustrative logical-link specification. `design.v` selects
`rt_nvl72_logical_rack #(.PRODUCT(200))` as `rack0`.

The rack contains 18 compute trays with 36 Grace CPU and 72 GPU owners, plus nine
switch trays with 18 NVSwitch ASIC owners. Exactly one authored logical link joins
each GPU/ASIC pair: 1,296 links. GPU ports do not forward. Explicit per-ASIC
forwarding joins that ASIC's ports, without joining separate ASICs through a
tray. Graph lowering produces 2,610 vertices and 2,592 logical edges with zero
physical cable identities.

CLI validation reports warnings for the separate ASIC port networks, bridge
edges, and unassessed physical reach. The logical model supplies no mechanical
connectors for a physical cable-route assessment. These warnings do not justify
inventing connectors or joining GPU ports with forwarding edges.

The endpoint ordinals and incidence are local model choices, not a vendor
mechanical pinout. Connector geometry, electrical lane maps, cartridge membership,
operating rate, lengths, package memory and unmodeled internals remain unknown.
This example cannot supply a physical cable assembly BOM or cartridge failure
model. Source publication and exact-product evidence are retained in the NVIDIA
catalog; no additional facts are inferred from aggregate bandwidth.

Focused ownership, exact incidence, persistence and client checks:

```sh
cargo test -p fabric-engine --test integration_2 verilog_nvlink_ownership::
cargo test -p fabric-dev-context --test integration logical_nvlink::
```

See the [two-rack variant](../nvl72-gb300-two-racks/README.md). Full mechanical
assembly qualification remains open under RT-ARCH-119.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`, `../../../libraries/devices/nvidia_nvl72.v`, `../../../libraries/topologies/nvidia_nvl72_logical.v`
- Library roots: none
- Specifications: `specifications/nvidia/nvl72.json`, `specifications/illustrative/nvl72-logical.json`
- Constraints: none
- Expected outcome: `computwin validate examples/designs/nvl72-gb200/design.json` passes.
