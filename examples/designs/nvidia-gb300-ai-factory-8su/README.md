# NVIDIA GB300 NVL72 AI factory, 8 SU (dual plane)

[NVIDIA's GB300 dual-plane diagrams, pp. 26–30](https://docs.nvidia.com/enterprise-reference-architectures/nvl72-ai-factory-with-gb300-nvl72-dual-plane-networking-architecture.pdf#page=30)
count one compute rack per scalable unit. Here 8 units give 144 trays,
576 Blackwell Ultra GPUs and 576 logical 400G GPU-facing circuits per
plane. In the [Vera Rubin design](../vera-rubin-nvl72/README.md) one
scalable unit spans **three** compute racks. Compare by populated GPUs
and circuits when sizing jobs. Reference retrieved 2026-12-13.

Source-free native translation of
`examples/reference/nvidia/nvl72-ai-factory-gb300-8su-dual-plane.intent.yaml` (removed in 9e4c0467; `git show 9e4c0467^:examples/reference/nvidia/nvl72-ai-factory-gb300-8su-dual-plane.intent.yaml` prints it).
The design only sets parameters of the shared
[device library](../../../libraries/devices/nvidia_gb300_factory.v) and
[dual-plane composition](../../../libraries/topologies/nvidia_gb300_factory_fabric.v):
`ROWS=2`, `RACKS_PER_ROW=4`, `LEAVES_PER_RACK=16`, `SPINES=6` per plane and
`TRUNK_MM=24000`. The 2, 4 and 8 SU projects are three populations of
that library, each compared with its own original.

```sh
computwin validate examples/designs/nvidia-gb300-ai-factory-8su/design.v
computwin build examples/designs/nvidia-gb300-ai-factory-8su/design.v -o /tmp/gb300-8su.graph
```

The model has 144 compute trays (576 GPU owners), 72 NVLink switch trays,
32 leaf and 12 spine SN5600 switches (part `920-9N42F-00RI-7C0`) in 12 racks.
Each tray exposes eight MPO12 faces on four configured twin-face 800G cages with
installed `NVIDIA-MMA4Z00-NS-FLT` optics; faces `0,1,4,5` serve plane 0 and
`2,3,6,7` plane 1. Each leaf installs `NVIDIA-MMA4Z00-NS` optics on 36 cages
(36 faces down, 36 up) and each spine on 48 cages. Downlinks are 1 m
direct fiber; leaf-to-spine trunks are 24 m. Each GPU has 18 NVLink incidences,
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
vendor connector wiring. The original carries NVIDIA's Table 6 versus
super-spine prose conflict for 8 SUs as Unknown and models Table 6's two tiers;
this translation keeps those two tiers and claims nothing about a super-spine.
Logical plane isolation is kept as two reachability domains; the original sets
`physical_isolation: none`.

```sh
cargo test -p fabric-engine --features verilog,z3-solver --test integration_5 verilog_nvidia_gb300_dgx_source::
cargo test -p fabric-cli --test integration_3 verilog_nvidia_gb300_dgx_source::
```

These compare the complete original expansion and run the source-free CLI
workflow.

## Measured resource budgets

`design.json` authors `resource_budgets.resolution_seconds` because the typed
NVSwitch ASIC wrappers (RT-ARCH-119) leave the 300 s default without headroom
for a debug build. The value is at least 2x the worst debug need and 4x the worst
release need. Needs are the wall time of `computwin validate` with eight NVL72
projects validating concurrently on galatheus (2026-10-18): debug on epyc, release
on tinkara.

| Budget | Default | Measured need | Authored |
| --- | --- | --- | --- |
| `constraint_seconds` | 300 | Tcl child 0.82-0.83 s (epyc, profile-independent) | 300 |
| `resolution_seconds` | 300 | 16.1 s release, 287.9 s debug | 600 |

RT-ARCH-143 added the elaboration and constraint rows, each at least 4x the
need measured on the canonical gate host, galatheus/epyc, on 2026-10-18.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`, `../../../libraries/devices/nvidia_gb300_factory.v`, `../../../libraries/devices/nvidia_nvl72.v`, `../../../libraries/topologies/nvidia_gb300_factory_fabric.v`, `../../../libraries/topologies/rotating_tier.v`
- Library roots: none
- Specifications: `specifications/configured/nvidia-gb300-ai-factory.json`, `specifications/nvidia/nvl72.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/nvidia-gb300-ai-factory-8su/design.json` passes.
