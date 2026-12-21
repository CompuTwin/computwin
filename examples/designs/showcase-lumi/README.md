# LUMI-G and its accelerator endpoints

The [LUMI-G guide](https://docs.lumi-supercomputer.eu/hardware/lumig/)
lists 2,978 GPU nodes with one 64-core Trento CPU and four MI250X packages
apiece. This gives 11,912 packages with 23,824 graphics compute dies.
The [interconnect guide](https://docs.lumi-supercomputer.eu/hardware/network/)
gives each GPU node four 200 Gb/s Slingshot endpoints. The CPU-only
partition uses a different endpoint count. Inspect
[`lumi_g`](../hpc-node-comparison/README.md) for the NPS4 memory groups.
The 24-group Dragonfly below represents the GPU partition only.

Public sources retrieved 2026-12-13.

## Model the published allocation across groups

The [LUMI-G network section](https://docs.lumi-supercomputer.eu/hardware/network/#lumi-g)
places 124 nodes in each of the first 23 groups and 126 in the last.
[design-population.json](design-population.json) selects
`REMAINDER_TO_LAST=1` for that distribution. The comparison default
splits the two extra computers between groups 0 and 1. The variant
moves them to group 23. Each machine still has 2,978 nodes, 768 switches
and 11,912 NICs. Each node's four endpoints land on distinct switches.
The four global links per group pair and the optical patch plan remain
configured.

The [LUMI architecture course](https://lumi-supercomputer.github.io/LUMI-training-materials/2day-20261109/101-Architecture/)
describes two switches with two interfaces each. The network guide
describes four distinct switches. The
[single electrical group](../lumi-g-group/README.md) makes both
layouts selectable. It connects the LUMI-G node profiles to a copper mesh
with a configured port order. This larger model follows the guide.

Run the full population on the cluster.
The measured budgets below describe the original configuration.

```sh
d=examples/designs/showcase-lumi
g=/tmp/lumi-population.graph
computwin build "$d/design-population.json" -o "$g"
computwin validate "$g" --sources "$d/design-population.json" --format json
computwin target brief "$g" --json
```

## Configured comparison with the default manifest

The scenario uses 24 Dragonfly groups of 32 configured 64-port routers, 4 global
links per group pair and 2,978 computers with 4 NICs each, every computer
rack and router rack behind a patch panel. The model retains 1,152 racks,
1,152 patch panels, 24,920 logical connections, 48,744 physical cables
(11,904 local mesh, 1,104 global, and a patch/trunk/drop path for each of
the 11,912 endpoint attachments) and 61,064 installed optics.

The reusable [`libraries/topologies/showcase_dragonfly.v`](../../../libraries/topologies/showcase_dragonfly.v)
topology and [`libraries/devices/showcase_dragonfly_devices.v`](../../../libraries/devices/showcase_dragonfly_devices.v)
device library express the wiring with parameters and `generate`.
[design.v](design.v) selects the dimensions. `COMPUTERS` defaults to the original
population; populations outside the configured router endpoint capacity reject.

Both configurations use generic 200 Gbit/s QSFP-DD ports, MPO-12,
12-strand fiber and configured cable lengths. Protocols beyond the
`optical` medium are unknown. No vendor product, chip inventory,
electrical lane map or device geometry is asserted.
Tcl supplies the original group layout, rack coordinates, rack units and one
reachability domain over every computer NIC. Connector positions and device
world geometry remain unknown, so validation reports cable reach as unassessed.

The original expansion stacks each group's partial final compute rack (four
or five computers) upward so its last computer occupies U40..U41 under the
U41..U42 patch panel. Native rack-unit checks reject that overlap, so every
rack here uses the original's full-rack convention instead: computer `n`
starts `2(n+1)` U below the panel. The comparison test observes all 24
overlapping original racks and proves that restoring the original placement
is rejected.

```sh
computwin validate examples/designs/showcase-lumi/design.v
computwin build examples/designs/showcase-lumi/design.v -o /tmp/showcase-lumi.graph
computwin inspect /tmp/showcase-lumi.graph
```


## Measured resource budgets

`design.json` authors measured `resource_budgets`, measured on galatheus/epyc
(linux x86-64, 96-CPU pod) with a debug build. There the Tcl constraint
interpreter ran for about 3.5 s (peak 189,968,384 bytes resident, within the 256 MiB
default), above the 2 s default wall time; macOS finished under 2 s. Yosys
elaboration took about 28 s, and a full `computwin validate` took 5 min 53 s. The
budgets add headroom for loaded hosts.

Measured on the canonical gate host (galatheus/epyc (linux x86-64, 96-CPU pod), 2026-10-18), serial, with the
RT-ARCH-143 stage probe. Each wall-clock value is at least 4x the worst release
(gate profile) need and 2x the worst debug need, and `resolution_seconds` is at
least 4x `elaboration_seconds`. Earlier values that already meet the rule are kept.

| Budget | Default | Measured need | Authored |
| --- | --- | --- | --- |
| `elaboration_seconds` | 300 | Yosys elaborate pass 23.5 s release, 20.6 s debug | 300 |
| `constraint_seconds` | 300 | Tcl child 3.8 s release, 3.9 s debug | 300 |
| `resolution_seconds` | 300 | 55.2 s release, 227.3 s debug; 4x elaboration | 1800 |

A smaller budget still rejects as a resource limit.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/showcase-lumi.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/showcase-lumi/design.json` passes.
