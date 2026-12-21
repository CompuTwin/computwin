# Meta DSF-inspired configured fabric

[Meta's October 2025 DSF description](https://engineering.fb.com/2025/10/20/data-center-engineering/disaggregated-scheduled-fabric-scaling-metas-ai-journey/)
distinguishes rack disaggregated switches (Jericho3-AI) from fabric
switches (Ramon3), with 2 × 400G FR4 optics between them. A first-level
zone contains two planes. A spine tier connects four such zones in
the second-level example. The switch population below is illustrative.
For connections between buildings see [Prometheus BAG](../meta-prometheus-bag/README.md).
Source retrieved 2026-12-13.

Full intent source comparison and source-free CLI checks pass; final candidate
qualification remains pending: 256 computers with eight NICs each,
48 switches, 44 racks, 4,096 physical cables and 8,192 installed OSFP optics.
These are configured sketch facts, not a vendor-qualified Meta deployment.
No GPU or CPU inventory is inferred from the descriptive comments.

[The design](design.v), [manifest](design.json) and [constraints](constraints.tcl)
use reusable [device wrappers](../../../libraries/devices/meta_dsf.v) and
[generated rows and planes](../../../libraries/topologies/meta_dsf.v), with the
shared [rotating tier mapper](../../../libraries/topologies/rotating_tier.v).
[Explicit specifications](../../../specifications/configured/meta-dsf-inspired.json)
provide configured hardware facts and pinouts. The row library accepts 1–8
compute racks; the hall library accepts 1–4 rows, within its declared spine
capacity. This project and its placement constraints select the complete original.

From the repository root:

```sh
computwin validate examples/designs/meta-dsf-inspired/design.v
computwin build examples/designs/meta-dsf-inspired/design.v -o /tmp/meta-dsf.graph
computwin inspect /tmp/meta-dsf.graph
```

The output is a language-independent system model. Eight exact reachability
domains preserve the source rails; `physical_isolation: none` permits shared
racks. Rack origins, source-derived U placement, port roles and optic inventory
are explicit. Vendor parts, electrical lane mappings and detailed device geometry
remain unknown. The runtime never reads YAML.

The distinct original structural file has additional panel inventory and
missing switch-rate facts; this intent translation does not qualify that source.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/meta-dsf-inspired.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/meta-dsf-inspired/design.json` passes.
