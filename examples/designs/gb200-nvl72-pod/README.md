# GB200 NVL72 pod

Configured native translation of `examples/reference/nvidia/gb200-nvl72/gb200_nvl72.structure.yaml`:
one row (`DC1/ROW_A`) of eight NVL72 compute racks and two tier-0 switch racks, with
four CLOS planes. The original is a configured RackTwin reference, not an NVIDIA
deployment, vendor SKU or panel-density specification.

Each 42U compute rack holds a 144-position MPO-8 panel (`PP1`), 18 compute trays and
the NVL72 NVLink domain. Each tray has four GPU packages and four NICs with two MPO-8
faces each. Each tier-0 rack holds a 576-position MPO-8 panel and ten 64-port
switches. Every face is patched (1 m) to its rack panel, trunked (6 m) to the
tier-0 rack panel and patched (1 m) to a switch port. NIC `n` is plane `n`: it
reaches tier-0 rack `n/2`, switches `5*(n%2)` to `5*(n%2)+4`.

The YAML does not say which plane switch, panel position or switch port each face
uses. Those assignments come from the sibling Starlark original, which the YAML
header declares equivalent. The original has no tier above tier 0, so each switch is its own
reachability island. `constraints.tcl` declares one reachability domain per switch.

```sh
computwin validate examples/designs/gb200-nvl72-pod/design.v
computwin build examples/designs/gb200-nvl72-pod/design.v -o /tmp/gb200-nvl72-pod.graph
computwin inspect /tmp/gb200-nvl72-pod.graph
```

## Sources and unknowns

- NVLink follows the original's `gb200_nvl72` template: 72 GPUs, 18 NVSwitches,
  `full_bipartite`, one link per GPU/NVSwitch pair, 1.0 m. The YAML puts no NVSwitch
  in the rack, so the switches are packaged as nine vendor GB200 switch trays with
  two NVSwitch ASICs each (`specifications/nvidia/nvl72.json`). The tray
  terminal-to-ASIC map is a configured assignment. The `NVLINK-COPPER-1M` part is
  not modeled.
- Ethernet rate and lane count stay unknown, and no optic is installed. The YAML
  declares an `osfp_2xmpo8` optic (800G OSFP-XD, two MPO-8 faces). Neither legacy
  reading installs it, and no source states a per-face or switch-port rate.
- Rack-unit elevations are unknown, so no device is pinned to a rack unit. Rack
  coordinates are the YAML's (0.6 m pitch from x=0; tier-0 racks from x=4.8 m).
- Part identifiers (racks, trays, switches, panel chassis and adapters, patch and
  trunk cords) are the original's opaque part references.
- The `overhead_tray` pathway and the legacy `rack_type` string are not modeled.

## Source parity

The legacy structure parser rejects the original at `nvlink_templates`, and then at
`templates.gpu_rack.children.1.nvlink_template`. No legacy expansion of the original
exists. `crates/fabric-engine/tests/verilog_gb200_nvl72_pod_source.rs` compares the
native model with three readings of it:

1. The facts the YAML declares, read with `serde_yaml`.
2. The legacy Starlark expansion of the declared-equivalent star, which fixes the
   exact face, panel-position and switch-port wiring.
3. The legacy structure expansion of the YAML with its two NVLink keys removed in
   memory, which fixes the inventory, hierarchy, rack coordinates and parts.

The test pins two divergences rather than reproducing them:

- The stripped expansion realizes only one MPO-8 per NIC (576 links). It leaves half
  of every panel unused and stripes plane `n` over global switches `n, n+4, ..`.
- The star's graph edges carry a 1 m length, although its own segments sum to 8 m.


## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/gb200-nvl72-pod.json`, `specifications/nvidia/nvl72.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/gb200-nvl72-pod/design.json` passes.
