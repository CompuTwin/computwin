# Fugaku and the three outer Tofu D dimensions

[RIKEN's system report, table 1.2](https://www.r-ccs.riken.jp/assets/uploads/2022/03/fs2020-report-e.pdf)
gives the complete coordinates as 24 × 23 × 24 × 2 × 3 × 2. Each of the
13,248 outer coordinates below stands for **12** A64FX nodes in the
full machine. [RIKEN's hardware inventory](https://www.r-ccs.riken.jp/en/fugaku/about/)
independently gives 396 full and 36 half racks, or 158,976 nodes.
The [six-axis model](../fugaku-tofu/README.md) distinguishes ten neighbor
ports, six network interfaces, 48 application cores and two assistant
cores per node.

Public sources retrieved 2026-12-13.

## Configured comparison

The comparison closes all three outer axes to form a 24 × 23 × 24 torus.
Each site pairs a computer and a router. At 48 sites per shelf and eight
shelves per full rack, the layout fills 34 racks and half of a 35th in
rows of seven. The model retains 13,248 computers, 13,248 routers,
35 racks, 52,992 logical connections and physical fiber cables (13,248 1 m
endpoint cables and 39,744 2 m torus cables) and 119,232 installed optics.

The reusable [`torus_lattice.v`](../../../libraries/topologies/torus_lattice.v)
topology pairs torus attachments for one to six dimensions with per-dimension
wrap, and [`showcase_grid.v`](../../../libraries/devices/showcase_grid.v) holds
the blade, rack, row, hall and datacenter modules; `design.v` only selects the
original's dimensions. `D0`, `D1`, `D2` and `RACKS_PER_ROW` default to the original; populations must fill whole 48-node shelves with at most one trailing half rack. The manifest authors larger `resource_budgets` for full-scale elaboration and Tcl evaluation.

Hardware is configured generic hardware copied from the original intent
(54 Gbit/s SFP optics with LC duplex, 2-strand fiber, source cable lengths, a
`compute`-tier router beside each computer): no vendor product, chip inventory,
electrical lane map or device geometry is asserted. The original models only the first three TofuD dimensions; no six-dimensional Tofu wiring, chip internals or vendor part is asserted. Tcl supplies the
original row and rack coordinates and one reachability domain over every
computer NIC.

Boundary: the original places every device of a blade in one shared rack slot.
Native rack placements forbid overlapping devices and accept only devices or
panels as placement keys, so rack-unit slots are not authored; the model keeps
rack positions and rows but leaves device rack units, device world positions
and the original's synthesized default device geometry unknown.

```sh
computwin validate examples/designs/showcase-fugaku/design.v
computwin build examples/designs/showcase-fugaku/design.v -o /tmp/showcase-fugaku.graph
computwin inspect /tmp/showcase-fugaku.graph
```


## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/showcase-fugaku.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/showcase-fugaku/design.json` passes.
