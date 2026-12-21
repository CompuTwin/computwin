# Jaguar in its Cray XT5 configuration

[OLCF's 2011 operational assessment, table 3.1](https://info.ornl.gov/sites/publications/files/Pub32006.pdf#page=48)
describes 18,688 six-core dual-socket nodes with 16 GB apiece.
That gives 224,256 compute cores. Use the
[`jaguar_xt5` inventory](../hpc-node-comparison/README.md) for one node.
The routing grid below contains 32 more positions than compute nodes.
Those extra positions, the endpoint ordering and the optical stock are
configured. Later XK6 hardware is outside this comparison.

Public sources retrieved 2026-12-13.

## Configured comparison

The configured 26 × 24 × 30 torus packs 48 blades per rack and 20 racks
per full row. The first 18,688 blades carry a computer. The final 32
hold routers only. This gives 18,688 computers, 18,720 routers,
390 racks, 74,848 logical connections and physical fiber cables (18,688 1 m
endpoint cables and 56,160 2 m torus cables) and 168,448 installed optics.

The reusable [`torus_lattice.v`](../../../libraries/topologies/torus_lattice.v)
topology pairs torus attachments for one to six dimensions with per-dimension
wrap, and [`showcase_grid.v`](../../../libraries/devices/showcase_grid.v) holds
the blade, rack, row, hall and datacenter modules; `design.v` only selects the
original's dimensions. `D0`, `D1`, `D2`, `RACKS_PER_ROW` and `ENDPOINTS` default to the original; populations that do not fill whole 48-blade racks reject. The manifest authors larger `resource_budgets` for full-scale elaboration and Tcl evaluation.

Hardware is configured generic hardware copied from the original intent
(77 Gbit/s SFP optics with LC duplex, 2-strand fiber, source cable lengths, a
`compute`-tier router beside each computer): no vendor product, chip inventory,
electrical lane map or device geometry is asserted. The original notes that the exact torus dimensions are not fully public; the native project copies the original's stated dimensions and asserts nothing further. Tcl supplies the
original row and rack coordinates and one reachability domain over every
computer NIC.

Boundary: the original places every device of a blade in one shared rack slot.
Native rack placements forbid overlapping devices and accept only devices or
panels as placement keys, so rack-unit slots are not authored; the model keeps
rack positions and rows but leaves device rack units, device world positions
and the original's synthesized default device geometry unknown.

```sh
computwin validate examples/designs/showcase-jaguar/design.v
computwin build examples/designs/showcase-jaguar/design.v -o /tmp/showcase-jaguar.graph
computwin inspect /tmp/showcase-jaguar.graph
```


## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/showcase-jaguar.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/showcase-jaguar/design.json` passes.
