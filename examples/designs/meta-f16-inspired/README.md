# Meta F16-inspired configured fabric

[Meta's 2019 F16 design](https://engineering.fb.com/2019/03/14/data-center-engineering/f16-minipack/)
connects each **rack** to 16 planes. A Wedge 100S top-of-rack switch
faces 1.6 Tb/s each way and Minipack provides 128 × 100 GbE on one
12.8 Tb/s ASIC. Here each computer exposes 16 NICs directly. Avoid
using that fanout for an individual production server. Compare the
[Prometheus building fabrics](../meta-prometheus-bag/README.md).
Source retrieved 2026-12-13.

This entrypoint preserves intent-authored plane ordinals. The
[structure counterpart](../meta-f16-structure/README.md) preserves independently
authored unknown ordinals. RT-ARCH-178 source qualification and final candidate
qualification remain pending. The original intent
and structure both describe 64 computers with sixteen NICs each, 512 switches,
56 racks, 5,120 physical cables and 66,560 installed optics. These are configured
sketch facts, not a vendor-qualified Meta design. The original describes 1U
switches and QSFP-DD/MPO12 optics; no MiniPack mechanical facts are inferred.

The entry point is [the design](design.v), with [its manifest](design.json) and
[constraints](constraints.tcl). Reusable modules are in
[libraries/devices](../../../libraries/devices/meta_f16.v) and
[libraries/topologies](../../../libraries/topologies/meta_f16.v), using the shared
[rotating tier mapper](../../../libraries/topologies/rotating_tier.v). Hardware
facts live in [the configured specification](../../../specifications/configured/meta-f16-inspired.json).

From the repository root:

```sh
computwin validate examples/designs/meta-f16-inspired/design.v
computwin build examples/designs/meta-f16-inspired/design.v -o /tmp/meta-f16.graph
computwin inspect /tmp/meta-f16.graph
```

The output is a language-independent system model. Rack origins, elevations,
port roles, installed optic inventory, direct fiber lengths and sixteen reachability
domains are explicit. Electrical lane mapping, vendor parts, detailed
device geometry and workload capacities remain unknown. The runtime project does
not load YAML. Original YAML is retained only for independent migration tests.


## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/meta-f16-inspired.json`, `specifications/configured/meta-f16-inspired-plane-intent.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/meta-f16-inspired/design.json` passes.
