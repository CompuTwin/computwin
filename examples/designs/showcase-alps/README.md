# Alps and the GH200 partition

[CSCS describes](https://docs.cscs.ch/alps/hardware/) 24 GH200 cabinets
in four rows of six. Each cabinet has eight chassis, seven populated blades
per chassis and two nodes per blade. This gives 112 nodes per cabinet
and 2,688 nodes with 10,752 Grace Hopper modules. Leaving one blade
position per chassis empty increases the power available to each GPU.
The 24 groups below are network groups. Their rack layout is synthetic.
Query [`alps_gh200`](../hpc-node-comparison/README.md) to count the
four CPU and four GPU packages in a node. The
[cabinet study](../cray-ex-cabinets/README.md) reproduces the four rows
and the 14 nodes per chassis with `SYSTEM=3` and `FULL=1`.

Public sources retrieved 2026-12-13.

## Configured comparison

The scenario uses 24 Dragonfly groups of 32 configured 64-port routers, 4 global
links per group pair and 2,688 computers with 4 NICs each, every computer
rack and router rack behind a patch panel. The model retains 1,104 racks,
1,104 patch panels, 23,760 logical connections, 45,264 physical cables
(11,904 local mesh, 1,104 global, and a patch/trunk/drop path for each of
the 10,752 endpoint attachments) and 59,904 installed optics.

The reusable [`libraries/topologies/showcase_dragonfly.v`](../../../libraries/topologies/showcase_dragonfly.v)
topology and [`libraries/devices/showcase_dragonfly_devices.v`](../../../libraries/devices/showcase_dragonfly_devices.v)
device library express all wiring with parameters and `generate`; `design.v`
only selects the original's dimensions. `COMPUTERS` defaults to the original
population; populations outside the configured router endpoint capacity reject.

Hardware is configured generic hardware copied from the original intent
(200 Gbit/s QSFP-DD, MPO-12, 12-strand fiber, source cable lengths): no vendor
product, link protocol (ports are medium-only `optical`), chip inventory,
electrical lane map or device geometry is asserted.
Tcl supplies the original group layout, rack coordinates, rack units and one
reachability domain over every computer NIC. Connector positions and device
world geometry remain unknown, so validation reports cable reach as unassessed.

```sh
computwin validate examples/designs/showcase-alps/design.v
computwin build examples/designs/showcase-alps/design.v -o /tmp/showcase-alps.graph
computwin inspect /tmp/showcase-alps.graph
```


## Measured resource budgets

`design.json` authors measured `resource_budgets`, measured on galatheus/epyc
(linux x86-64, 96-CPU pod) with a debug build. There the Tcl constraint
interpreter ran for about 3.5 s (peak 182,853,632 bytes resident, within the 256 MiB
default), above the 2 s default wall time; macOS finished under 2 s. Yosys
elaboration took about 16 s, and a full `computwin validate` took 5 min 24 s. The
budgets add headroom for loaded hosts.

Measured on the canonical gate host (galatheus/epyc (linux x86-64, 96-CPU pod), 2026-10-18), serial, with the
RT-ARCH-143 stage probe. Each wall-clock value is at least 4x the worst release
(gate profile) need and 2x the worst debug need, and `resolution_seconds` is at
least 4x `elaboration_seconds`. Earlier values that already meet the rule are kept.

| Budget | Default | Measured need | Authored |
| --- | --- | --- | --- |
| `elaboration_seconds` | 300 | Yosys elaborate pass 10.6 s release, 11.3 s debug | 300 |
| `constraint_seconds` | 300 | Tcl child 3.6 s release, 4.4 s debug | 300 |
| `resolution_seconds` | 300 | 41.2 s release, 214.6 s debug; 4x elaboration | 1800 |

A smaller budget still rejects as a resource limit.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/showcase-alps.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/showcase-alps/design.json` passes.
