# NVIDIA GB300 NVL72 AI factory, 2 SU (dual plane)

[NVIDIA's GB300 dual-plane diagrams, pp. 26–30](https://docs.nvidia.com/enterprise-reference-architectures/nvl72-ai-factory-with-gb300-nvl72-dual-plane-networking-architecture.pdf#page=26)
count one compute rack per scalable unit. Here 2 units give 36 trays,
144 Blackwell Ultra GPUs and 144 logical 400G GPU-facing circuits per
plane. In the [Vera Rubin design](../vera-rubin-nvl72/README.md) one
scalable unit spans **three** compute racks. Compare by populated GPUs
and circuits when sizing jobs. Reference retrieved 2026-12-13.

Source-free native translation of
`examples/reference/nvidia/nvl72-ai-factory-gb300-2su-dual-plane.intent.yaml` (removed in 9e4c0467; `git show 9e4c0467^:examples/reference/nvidia/nvl72-ai-factory-gb300-2su-dual-plane.intent.yaml` prints it).
The design only sets parameters of the shared
[device library](../../../libraries/devices/nvidia_gb300_factory.v) and
[dual-plane composition](../../../libraries/topologies/nvidia_gb300_factory_fabric.v):
`ROWS=1`, `RACKS_PER_ROW=2`, `LEAVES_PER_RACK=4`, `SPINES=2` per plane and
`TRUNK_MM=15000`. The 2, 4 and 8 SU projects are three populations of
that library, each compared with its own original.

```sh
computwin validate examples/designs/nvidia-gb300-ai-factory-2su/design.v
computwin build examples/designs/nvidia-gb300-ai-factory-2su/design.v -o /tmp/gb300-2su.graph
```

The model has 36 compute trays (144 GPU owners), 18 NVLink switch trays,
8 leaf and 4 spine SN5600 switches (part `920-9N42F-00RI-7C0`) in 6 racks.
Each tray exposes eight MPO12 faces on four configured twin-face 800G cages with
installed `NVIDIA-MMA4Z00-NS-FLT` optics; faces `0,1,4,5` serve plane 0 and
`2,3,6,7` plane 1. Each leaf installs `NVIDIA-MMA4Z00-NS` optics on 36 cages
(36 faces down, 36 up) and each spine on 36 cages. Downlinks are 1 m
direct fiber; leaf-to-spine trunks are 15 m. Each GPU has 18 NVLink incidences,
two to each in-rack switch tray, kept as logical internal links with 0.3 m intent
and unknown physical realization.

Configured, not vendor facts: the MPO12 face geometry, 400G face rate, optic
OPN binding, cable lengths and rack coordinates come from the original's
RackTwin assumptions. The original elevation also names two SN2201 OOB switches
and eight power shelves per SU; its expanded model does not contain them, so
this translation does not add them. Electrical lanes and connector positions
stay unknown. Each NVLink switch tray wraps two vendor-sourced GB300 NVSwitch
ASICs (`specifications/nvidia/nvl72.json`), and each GPU package is the vendor
GB300 GPU, so every GPU has one link to each of its rack's 18 ASICs
(RT-ARCH-119). The tray-terminal-to-ASIC map is a configured assignment, not
vendor connector wiring. Logical plane isolation is kept as two
reachability domains; the original sets `physical_isolation: none`.

```sh
cargo test -p fabric-engine --features verilog,z3-solver --test integration_5 verilog_nvidia_gb300_dgx_source::
cargo test -p fabric-cli --test integration_3 verilog_nvidia_gb300_dgx_source::
```

These compare the complete original expansion and run the source-free CLI
workflow.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`, `../../../libraries/devices/nvidia_gb300_factory.v`, `../../../libraries/devices/nvidia_nvl72.v`, `../../../libraries/topologies/nvidia_gb300_factory_fabric.v`, `../../../libraries/topologies/rotating_tier.v`
- Library roots: none
- Specifications: `specifications/configured/nvidia-gb300-ai-factory.json`, `specifications/nvidia/nvl72.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/nvidia-gb300-ai-factory-2su/design.json` passes.
