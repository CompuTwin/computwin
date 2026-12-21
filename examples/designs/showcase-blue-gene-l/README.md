# IBM Blue Gene/L at 65,536 compute nodes

In IBM's [midplane layout](https://dominoweb.draco.res.ibm.com/reports/rc24146.pdf#page=5),
16 node cards each carry 16 compute cards, with two dual-core compute
ASICs per card. At this scale 128 midplanes hold 131,072 physical cores.
The two cores can play different roles. The
[512-node midplane](../blue-gene-l-midplane/README.md) exposes the card
hierarchy and a fully wrapped partition. The configured blades below
stand in for torus sites. The separate collective network is omitted.

Public sources retrieved 2026-12-13.

## Configured comparison

The configured 32 × 32 × 64 torus packs 32 integrated blades per rack
and 32 racks per row. The model retains 65,536 computers, 65,536 routers,
2,048 racks, 262,144 logical connections and physical fiber cables (65,536 1 m
endpoint cables and 196,608 2 m torus cables) and 589,824 installed optics.

The reusable [`torus_lattice.v`](../../../libraries/topologies/torus_lattice.v)
topology pairs torus attachments for one to six dimensions with per-dimension
wrap, and [`showcase_grid.v`](../../../libraries/devices/showcase_grid.v) holds
the blade, rack, row, hall and datacenter modules; `design.v` only selects the
original's dimensions. `D0`, `D1`, `D2` and `RACKS_PER_ROW` default to the original; populations that do not fill whole 32-blade racks reject. The manifest authors larger `resource_budgets` because full-scale elaboration and Tcl evaluation exceed the default limits.

Hardware is configured generic hardware copied from the original intent
(11 Gbit/s SFP optics with LC duplex, 2-strand fiber, source cable lengths, a
`compute`-tier router beside each computer): no vendor product, chip inventory,
electrical lane map or device geometry is asserted. Tcl supplies the
original row and rack coordinates and one reachability domain over every
computer NIC, authored per module (`current_block` for the rack, row and hall):
the rack declares its blades' NICs, the row and the hall collect the pieces, and
the hall owns the domain, `DC/HALL:torus`.

Boundary: the original places every device of a blade in one shared rack slot.
Native rack placements forbid overlapping devices and accept only devices or
panels as placement keys, so rack-unit slots are not authored; the model keeps
rack positions and rows but leaves device rack units, device world positions
and the original's synthesized default device geometry unknown.

```sh
computwin validate examples/designs/showcase-blue-gene-l/design.v
computwin build examples/designs/showcase-blue-gene-l/design.v -o /tmp/showcase-blue-gene-l.graph
computwin inspect /tmp/showcase-blue-gene-l.graph
```


## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/showcase-blue-gene-l.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/showcase-blue-gene-l/design.json` passes.
