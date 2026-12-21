# AWS EFA inspired configured cluster

Use the [EC2 accelerator profiles](../cloud-accelerator-nodes/README.md)
for the card counts, accelerator memory, CPU architecture and instance
store of P5 and P6 offerings. The [AWS EFA guide](https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/efa-acc-inst-types.html)
distinguishes network cards and interface indices. The four ports below
are a configured fabric choice. A separate
[Trainium3 example](../trainium3-ultraserver/README.md) compares two
generations of scale-up wiring. AWS documentation retrieved 2026-12-13.

This is an authored translation of the repository's **non-authoritative inspired
example**, not a specification of an AWS product or SRD behavior. The original
is `examples/inspired/aws_efa_cluster.intent.yaml`; each component specification
records its exact source hash.

```sh
computwin validate examples/designs/aws-efa-inspired/design.v
computwin build examples/designs/aws-efa-inspired/design.v -o /tmp/aws-efa-inspired.graph
computwin inspect /tmp/aws-efa-inspired.graph
```

The default has 128 computers (eight GPUs and four NICs each), 16 compute racks,
two shared leaf racks, and four spine racks. Each compute rack has eight logical
NVLink trays and 512 GPU-to-tray incidences. Four Ethernet planes retain all
configured 400G OSFP/MPO12 optics, exact panel faces and 1 m/2 m/15 m cable
segments. The two leaf racks each serve all four planes: the source explicitly
has no physical isolation requirement.

`COMPUTE_RACKS` is a conventional manifest parameter (default 16). Rack rows use
the original exact rectangular packing policy within eight racks per row and
two rows per hall. Partial final rows retain the shared panel template capacity;
only active faces receive cables. Reduced populations preserve configured spare switch ports
and installed optics. Tcl declares exact rack positions, rack-unit placements,
and explicit reachability membership for the four Ethernet planes.

The 300 mm NVLink length is configured intent. Its physical realization,
connectors, electrical lanes, rate and tray ASIC population remain unknown.
`lanes_per_pair: 1` in the original counts a logical incidence, not an electrical
lane. GPU ownership and logical tray forwarding are explicit. Legacy-generated
Simplex connectors and fallback device/panel coordinates are deliberately not
promoted to hardware facts. Partial panel row layout and known U placement are
retained; connector coordinates and route feasibility remain unassessed.

No power or workload estimate is added. Validation remains `diagnostic_only`;
source comparison does not grant checked refinement authority.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Include roots: `libraries/topologies/`
- Specifications: `examples/designs/aws-efa-inspired/specifications.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/aws-efa-inspired/design.json` passes.
