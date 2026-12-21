# Cray T3E at 2,048 processing elements

[Scott and Thorson's 1996 Cray Research paper](https://courses.grainger.illinois.edu/cs533/sp2025/reading_list/t3e.pdf)
describes a 2,048-PE torus as 8 × 32 × 8. This model permutes the long
axis. Both shapes have a diameter of 24 neighbor steps. Each PE has
six network directions in addition to its local interface. Explore the
[4 × 4 × 4 partition](../cray-t3e-torus/README.md) to identify a wrap link
and inspect the DEC 21164 inventory. Its [8 × 32 × 8 manifest](../cray-t3e-torus/design-population.json)
restores the paper's axis order. The installation below adds configured
racks and cable stock.

Public sources retrieved 2026-12-13.

## Configured comparison

The model wraps 2,048 blades into an 8 × 8 × 32 torus. Each blade
has one computer and one configured eight-port router. Racks hold
32 blades and are grouped into rows of eight. This gives 2,048 computers,
2,048 routers, 64 racks, 8,192 logical connections and physical fiber cables (2,048 1 m
endpoint cables and 6,144 2 m torus cables) and 18,432 installed optics.

The reusable [`torus_lattice.v`](../../../libraries/topologies/torus_lattice.v)
topology pairs torus attachments for one to six dimensions with per-dimension
wrap, and [`showcase_grid.v`](../../../libraries/devices/showcase_grid.v) holds
the blade, rack, row, hall and datacenter modules; `design.v` only selects the
original's dimensions. `D0`, `D1`, `D2` and `RACKS_PER_ROW` default to the original; populations that do not fill whole 32-blade racks reject.

Hardware is configured generic hardware copied from the original intent
(4 Gbit/s SFP optics with LC duplex, 2-strand fiber, source cable lengths, a
`compute`-tier router beside each computer): no vendor product, chip inventory,
electrical lane map or device geometry is asserted. Tcl supplies the
original row and rack coordinates and one reachability domain over every
computer NIC.

Boundary: the original places every device of a blade in one shared rack slot.
Native rack placements forbid overlapping devices and accept only devices or
panels as placement keys, so rack-unit slots are not authored; the model keeps
rack positions and rows but leaves device rack units, device world positions
and the original's synthesized default device geometry unknown.

```sh
computwin validate examples/designs/showcase-cray-t3e/design.v
computwin build examples/designs/showcase-cray-t3e/design.v -o /tmp/showcase-cray-t3e.graph
computwin inspect /tmp/showcase-cray-t3e.graph
```


## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/showcase-cray-t3e.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/showcase-cray-t3e/design.json` passes.
