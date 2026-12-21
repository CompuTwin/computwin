# NVIDIA DGX H100 SuperPOD (reference-derived)

[NVIDIA's H100 planning guide](https://docs.nvidia.com/dgx-superpod/design-guides/dgx-superpod-data-center-design-h100/latest/planning.html)
allows up to 32 DGX systems per scalable unit. In the described deployment
a pair of UFM appliances displaces one DGX in the SuperPOD. The configured
32-system example below keeps every compute position. The
[B200 example](../nvidia-dgx-b200-superpod/README.md) populates 31 plus
the management pair and exposes the physical rail mapping.
Online guide retrieved 2026-12-13.

Source-free native translation of the
`examples/reference/nvidia/dgx-h100-superpod/dgx_superpod_h100.intent.yaml` (removed in 9e4c0467; `git show 9e4c0467^:examples/reference/nvidia/dgx-h100-superpod/dgx_superpod_h100.intent.yaml` prints it)
with explicit logical plane ordinals. The separately pinned structure uses
[its own counterpart](../nvidia-dgx-h100-superpod-structure/README.md), preserving
unknown ordinals rather than importing facts from this intent.
It uses the [device library](../../../libraries/devices/nvidia_dgx_superpod.v)
and [eight-plane composition](../../../libraries/topologies/nvidia_dgx_superpod_fabric.v).

```sh
computwin validate examples/designs/nvidia-dgx-h100-superpod/design.v
computwin build examples/designs/nvidia-dgx-h100-superpod/design.v -o /tmp/dgx-h100.graph
```

Two rows each hold four 42U compute racks and one leaf rack. A compute rack has
four DGX H100 nodes (eight GPU owners and eight single-face 400G MPO12 NICs
each), sixteen NVLink switch trays and a 32-position 2U endpoint panel. Each leaf
rack has a 128-position 6U panel and eight 64-port leaves, one per plane. Each of
the eight planes has one 64-port spine. NICs patch to the rack panel (1 m),
panels trunk to the leaf panel (8 m), the leaf panel patches to leaf downlinks
(1 m), and leaf ports 32-47 run to the plane spine (30 m). Every switch port has
an installed `osfp_400g_mpo12` optic, as in the original. Each GPU has one
NVLink incidence to every in-rack switch tray, kept as a logical internal link
with 0.3 m intent and unknown physical realization.

Panel ports and NVLink tray order follow the original's decimal identity
ordering (ordinal 10 sorts before 2). The library computes those orders with
constant functions; it parses no names. The authored population is fixed at two
rows of four racks; other counts need new panel and rack specifications.

The 24-position-per-1U panel density, panel placement, cable lengths and rack
coordinates are RackTwin draft assumptions recorded by the original, not NVIDIA
facts. NVLink operating rate, electrical lanes, connector positions and device
dimensions stay unknown. Each NIC index is its own reachability domain; the
original sets `physical_isolation: none`. The separate
DGX H100 NVLink structure file never parsed under the current schema;
RT-ARCH-139 retired it, so it is not translated.

```sh
cargo test -p fabric-engine --features verilog,z3-solver --test integration_5 verilog_nvidia_gb300_dgx_source::
cargo test -p fabric-cli --test integration_3 verilog_nvidia_gb300_dgx_source::
```


## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`, `../../../libraries/devices/nvidia_dgx_superpod.v`, `../../../libraries/topologies/nvidia_dgx_superpod_fabric.v`
- Library roots: none
- Specifications: `specifications/configured/nvidia-dgx-h100-superpod.json`, `specifications/configured/nvidia-dgx-h100-superpod-plane-intent.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/nvidia-dgx-h100-superpod/design.json` passes.
