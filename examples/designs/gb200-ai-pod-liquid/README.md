# GB200 AI pod liquid structure

Configured native translation of `examples/reference/nvidia/gb200-nvl72/ai_pod_960kw_16racks_liquid.structure.yaml`:
16 single-node compute racks, eight leaves, four spines and four panel-frame racks. The original is a configured RackTwin reference, not an NVIDIA
deployment, vendor SKU or panel-density specification.

Two rows each hold eight 42U compute racks with one four-NIC node, plus one leaf
rack. A spine row holds four spines. Panel-frame racks (MMR, HDA and two EDA racks) carry the
original's uncabled MPO24 trunk panels. Every path is patch, trunk and patch. The
legacy expansion installs no optics and states no face rate, so the native rates
stay unknown. Part identifiers are the original's opaque part references.

```sh
computwin validate examples/designs/gb200-ai-pod-liquid/design.v
computwin build examples/designs/gb200-ai-pod-liquid/design.v -o /tmp/gb200-ai-pod-liquid.graph
computwin inspect /tmp/gb200-ai-pod-liquid.graph
```

Tcl supplies the original's rack positions, occupied U ranges and reachability
domains. Legacy display geometry, device geometry and connector coordinates are not
hardware evidence, so they are not reproduced. Link rates are left unknown where the
original does not state them.

`crates/fabric-engine/tests/verilog_nvidia_gb200_source.rs` compares the native
model against the full frozen original.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Include roots: `libraries/topologies/`
- Specifications: `specifications/configured/gb200-ai-pod-liquid.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/gb200-ai-pod-liquid/design.json` passes.
