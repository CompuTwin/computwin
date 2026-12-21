# Two GB300 NVL72 logical racks

[NVIDIA's GB300 dual-plane reference, p. 26](https://docs.nvidia.com/enterprise-reference-architectures/nvl72-ai-factory-with-gb300-nvl72-dual-plane-networking-architecture.pdf#page=26)
shows 36 compute trays and 144 Blackwell Ultra GPUs in two racks.
Compare the [two-rack scale-out fabric](../nvidia-gb300-ai-factory-2su/README.md)
for Ethernet connectivity or [Clemente](../meta-prometheus-bag/README.md)
for a deployment-specific profile. Reference retrieved 2026-12-13.

This project instantiates `rt_nvl72_logical_rack #(.PRODUCT(300))` twice, as
`rack0` and `rack1`. Each rack uses the same reusable modules with independent
chip ownership and connections. No inter-rack links are inferred.

```sh
computwin validate examples/designs/nvl72-gb300-two-racks/design.v
computwin build examples/designs/nvl72-gb300-two-racks/design.v -o /tmp/nvl72-gb300-two-racks.graph
computwin inspect /tmp/nvl72-gb300-two-racks.graph
```

`design.json` declares the NVIDIA device library, logical rack topology, exact
GB300 [inventory specifications](../../../specifications/nvidia/README.md) and
the separate illustrative logical-link specification. Across both racks there
are 36 compute trays, 72 Grace CPU owners, 144 GPU owners, 18 switch trays and
36 NVSwitch ASIC owners. Each GPU joins every ASIC in its own rack through one
authored logical link: 2,592 links total. The graph has 5,220 vertices and 5,184
logical edges, with zero physical cable identities.

As in the [GB200 project](../nvl72-gb200/README.md), this is an illustrative
logical incidence model using source-backed inventory. Terminal ordinals are not
vendor pin numbers. Mechanical connectors, lane maps, cartridge wiring, operating
rates and cable lengths remain unknown; neither rack supplies a physical
assembly BOM. The two models do not imply an Ethernet scale-out fabric.

CLI validation reports separate ASIC port networks, bridge edges and unassessed
physical reach as warnings. Mechanical connectors are absent, so a physical
cable-route assessment cannot be made from this logical model.

```sh
cargo test -p fabric-engine --test integration_2 verilog_nvlink_ownership::
cargo test -p fabric-dev-context --test integration logical_nvlink::
```

These checks independently verify both rack populations, GPU/ASIC incidence and
persisted client relations.
Native validation remains diagnostic; mechanical assembly work and full public
qualification remain open.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`, `../../../libraries/devices/nvidia_nvl72.v`, `../../../libraries/topologies/nvidia_nvl72_logical.v`
- Library roots: none
- Specifications: `specifications/nvidia/nvl72.json`, `specifications/illustrative/nvl72-logical.json`
- Constraints: none
- Expected outcome: `computwin validate examples/designs/nvl72-gb300-two-racks/design.json` passes.
