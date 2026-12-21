# Summit and a dual-rail fabric

[OLCF's system overview](https://www.olcf.ornl.gov/olcf-resources/compute-systems/summit/)
gives 4,608 nodes and a dual-rail EDR InfiniBand fat tree. With two
POWER9 CPUs and six V100 GPUs per compute node, that is 9,216 processor
packages and 27,648 accelerators. The [`summit` profile](../hpc-node-comparison/README.md)
uses the standard memory option from the
[compute node guide](https://docs.olcf.ornl.gov/systems/summit_user_guide.html).
Complete rail isolation and all switch counts below are explicit
comparison choices.

Public sources retrieved 2026-12-13.

## Configured comparison

The scenario uses 24 rows of 24 compute racks, 4,608 computers with two
NICs each and two fully isolated planes. Every row holds an 11-leaf rack plane
per NIC; each hall plane holds a 264-spine row and a 132-core row of
configured 36-port switches. The model retains 1,896 racks, 1,104 patch
panels, 28,224 logical connections, 46,656 physical cables and 56,736
installed optics.

The reusable [`libraries/topologies/showcase_clos.v`](../../../libraries/topologies/showcase_clos.v)
topology and [`libraries/devices/showcase_clos_devices.v`](../../../libraries/devices/showcase_clos_devices.v)
device library express all wiring with parameters and `generate`
(`rt_scl_planar_datacenter`); leaf and spine uplinks reuse the shared
rotating-tier mapper and `design.v` only selects the original's dimensions.

Hardware is configured generic hardware copied from the original intent
(100 Gbit/s QSFP-DD, MPO-12 fiber, source cable lengths): no vendor product,
link protocol (ports are medium-only `optical`; the source comments mention
InfiniBand but the model declares none), chip or GPU inventory, electrical lane map or
device geometry is asserted. Tcl supplies the original row layout, rack
coordinates, rack units and one reachability domain per isolated plane (NIC
`p` of every computer). Connector positions and device world geometry remain
unknown, so validation reports cable reach as unassessed.

```sh
computwin validate examples/designs/showcase-summit/design.v
computwin build examples/designs/showcase-summit/design.v -o /tmp/showcase-summit.graph
computwin inspect /tmp/showcase-summit.graph
```


## Measured resource budgets

`design.json` authors measured `resource_budgets`, measured on galatheus/epyc
(linux x86-64, 96-CPU pod) with a debug build. There the Tcl constraint
interpreter ran for about 4.2 s (peak 174,526,464 bytes resident, within the 256 MiB
default), above the 2 s default wall time; macOS finished under 2 s. Yosys
elaboration took about 35 s, and a full `computwin validate` took 5 min 59 s. The
budgets add headroom for loaded hosts.

Measured on the canonical gate host (galatheus/epyc (linux x86-64, 96-CPU pod), 2026-10-18), serial, with the
RT-ARCH-143 stage probe. Each wall-clock value is at least 4x the worst release
(gate profile) need and 2x the worst debug need, and `resolution_seconds` is at
least 4x `elaboration_seconds`. Earlier values that already meet the rule are kept.

| Budget | Default | Measured need | Authored |
| --- | --- | --- | --- |
| `elaboration_seconds` | 300 | Yosys elaborate pass 21.0 s release, 21.2 s debug | 300 |
| `constraint_seconds` | 300 | Tcl child 4.5 s release, 4.3 s debug | 300 |
| `resolution_seconds` | 300 | 54.7 s release, 204.0 s debug; 4x elaboration | 1800 |

A smaller budget still rejects as a resource limit.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/showcase-summit.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/showcase-summit/design.json` passes.
