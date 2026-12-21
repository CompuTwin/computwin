# CM-2 at 4,096 router addresses

The [1987 Thinking Machines technical summary, chapter 4](https://bitsavers.org/pdf/thinkingMachines/CM2/HA87-4_Connection_Machine_Model_CM-2_Technical_Summary_Apr1987.pdf)
distinguishes a router address from a data processor. Sixteen local
processors at each of 4,096 addresses give 65,536 bit-serial processors.
The [subcube example](../cm-2-subcube/README.md) exposes the processors
and the XOR neighbor rule. Its [full population](../cm-2-subcube/design-population.json)
retains all 65,536 processor identities. The racks and optical hardware
below are configured stand-ins.

Public sources retrieved 2026-12-13.

## Configured comparison

The default twelve dimensions give 4,096 topology nodes in a 64 x 64 grid. Each node
is one 42U rack holding a 2U single-NIC endpoint and a 1U 14-port `processor`
router: 4,096 racks, 4,096 endpoints, 4,096 routers, 61,440 installed SFP/LC 1 Gbit/s
optics (every port, spares included), 24,576 two-metre hypercube cables and 4,096
one-metre endpoint cables.

The separate [CM-2-style hypercube sketch](../cm2-hypercube/README.md) keeps only
connectivity, rate and length facts; this project adds the original's racks, rows,
positions, rack units and installed optics. Its Tcl iterates collected handles and
uses about 78,000 interpreter commands at full scale, under the default 100,000.
`design.json` authors `constraint_seconds: 30`, like the other full-scale showcase
originals: the 4,096-rack script takes 1 to 2 seconds on a fast workstation and can
exceed the default 2 seconds on slower hosts. The connectivity-only sketch and its
default-budget client tests are unchanged.

```sh
computwin validate examples/designs/showcase-cm-2/design.v
computwin build examples/designs/showcase-cm-2/design.v -o /tmp/showcase-cm-2.graph
computwin inspect /tmp/showcase-cm-2.graph
```

`design.v` only selects `DIMENSIONS` (1 to 12; anything else rejects with
`rt_error_cm2_dimensions_outside_authored_router`). The reusable modules are in
[`cm2_source.v`](../../../libraries/devices/cm2_source.v); the cable-independent
[`rt_hypercube_ports`](../../../libraries/topologies/hypercube_ports.v) pairs each
XOR neighbor once on router port `p(14-D+d)`, matching the original's
endpoint-ports-first allocation. The configured
[specification](../../../specifications/configured/showcase-cm-2.json) binds only
the authored facts. `constraints.tcl` places rack k of grid row r at
x = k x 1,200 mm, z = r x 2,400 mm. Each rack's row is its
typed physical grid-row ancestor. Each node is a distinct logical topology scope
with the explicit `hypercube_node` role. Rack units: the endpoint at U41-U42, the router at U40.

## Authored corpus sketch facts

- Twelve hypercube dimensions; one single-NIC endpoint per topology node.
- Fourteen router ports with the declared `processor` role; endpoint NIC topology hint `up`.
- One rack unit per router, two per endpoint, 42U racks.
- A 1 Gb/s SFP optical profile with duplex-LC faces on every port, lane count unknown.
- Two-metre topology links and one-metre direct endpoint cables.

The source comments describe sixteen single-bit processors per node, RAM per
processor and an optional FPU. They define no structured chip inventory, so
processor and memory internals, GPU count and vendor parts remain unknown.
Device and connector world positions are not authored; cable reach is reported as
unassessed.

## Boundary and original defects

Retyping a logical node as another physical Row rejects. One original placement
defect is not reproduced:

- **Endpoint above the rack top.** The original's slotless stacker puts each 2U
  endpoint's base at U42 of its 42U rack, so it would occupy U42-U43. The native
  project uses the rack's top two units, U41-U42. Restoring U42 rejects natively.

The intent's `racks_per_row: 24`, `rows_per_hall: 8` and hall offsets have no
effect on the original expansion, which uses the hypercube grid. The native model
follows the expansion.

## Measured resource budgets

Measured on the canonical gate host (galatheus/epyc (linux x86-64, 96-CPU pod), 2026-10-18). Each wall-clock value is at
least 4x the worst release (gate profile) need and 2x the worst debug need, and
`resolution_seconds` is at least 4x `elaboration_seconds`.

| Budget | Default | Measured need | Authored |
| --- | --- | --- | --- |
| `elaboration_seconds` | 300 | Yosys elaborate pass 32.8-34.7 s | 300 |
| `constraint_seconds` | 300 | Tcl child 3.30-3.64 s (profile-independent) | 300 |
| `resolution_seconds` | 300 | 56.3 s release, 146.0 s debug; 4x elaboration | 600 |

A smaller budget still rejects as a resource limit.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/showcase-cm-2.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/showcase-cm-2/design.json` passes.
