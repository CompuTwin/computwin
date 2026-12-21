# Aurora and its eight-interface nodes

[ALCF's hardware table](https://docs.alcf.anl.gov/aurora/) lists
166 racks, 10,624 nodes, 21,248 Xeon Max 9470C processors and
63,744 Max 1550 GPUs. Per node that gives 104 physical CPU cores,
six GPUs connected by Xe Link and eight Slingshot 11 interfaces.
The [`aurora` inventory](../hpc-node-comparison/README.md) separates CPU
HBM, DDR5 and GPU HBM. The Dragonfly below preserves the node and NIC
counts with a configured grouping and patch plan.

Public sources retrieved 2026-12-13.

## Model the 166 compute groups

[design-population.json](design-population.json) sets `GROUPS=166` and
keeps 10,624 computers, or 64 per group. [ALCF's network diagram, slide 4](https://www.alcf.anl.gov/sites/default/files/2025-05/DAOS_May6.pdf#page=4)
shows two global links between each pair of compute groups, eight extra
DAOS groups and one service group. This model covers the compute groups
only. Each has 32 switches and 512 NICs. That gives 5,312 switches,
82,336 local links, 27,390 global links and 84,992 endpoint attachments.
The configured patching brings the total to 364,702 cables.

ALCF distinguishes electrical local links from optical global links.
The generic comparison uses fiber for both. Use `SYSTEM=1` in the
[cabinet model](../cray-ex-cabinets/README.md) for one physical rack per
group, eight chassis per rack and eight nodes per chassis.

Run this variant on the cluster.
The measured budgets below describe the original configuration.

```sh
d=examples/designs/showcase-aurora
g=/tmp/aurora-population.graph
computwin build "$d/design-population.json" -o "$g"
computwin validate "$g" --sources "$d/design-population.json" --format json
computwin target brief "$g" --json
```

## Configured comparison with the default manifest

The scenario uses 128 Dragonfly groups of 32 configured 64-port routers, 2 global
links per group pair and 10,624 computers with 8 NICs each, every computer
rack and router rack behind a patch panel. The model retains 4,096 routers,
5,504 racks and as many patch panels, 164,736 logical connections,
334,720 physical cables (63,488 local mesh, 16,256 global, and a
patch/trunk/drop path for each of the 84,992 endpoint attachments) and
347,136 installed optics.

The reusable [`libraries/topologies/showcase_dragonfly.v`](../../../libraries/topologies/showcase_dragonfly.v)
topology and [`libraries/devices/showcase_dragonfly_devices.v`](../../../libraries/devices/showcase_dragonfly_devices.v)
device library express the wiring with parameters and `generate`.
[design.v](design.v) selects the dimensions.

Both configurations use generic 200 Gbit/s QSFP-DD ports, MPO-12,
12-strand fiber and configured cable lengths. Protocols beyond the
`optical` medium are unknown. No vendor product, chip inventory,
electrical lane map or device geometry is asserted. Tcl supplies the original
group layout, rack coordinates, rack units and one reachability domain over
every computer NIC. Connector positions and device world geometry remain
unknown, so validation reports cable reach as unassessed.

As in LUMI, the original expansion stacks each group's partial final compute
rack (three computers) upward so its last computer overlaps the
patch panel. The native project uses the full-rack convention in every rack
instead; the comparison test observes all 128 overlapping original racks.

```sh
computwin validate examples/designs/showcase-aurora/design.v
computwin build examples/designs/showcase-aurora/design.v -o /tmp/showcase-aurora.graph
computwin inspect /tmp/showcase-aurora.graph
```


## Measured resource budgets

`design.json` authors measured `resource_budgets`, measured on galatheus/epyc
(linux x86-64, 96-CPU pod) with a debug build. At full scale the Tcl constraint
interpreter peaked at 1,086,332,928 bytes resident (sampled every 0.2 s) over about 23 s,
above the 256 MiB and 2 s defaults, and wrote 15,968,746 bytes of
output, above the 8 MiB default. Yosys elaboration took about 102 s, above the
60 s default. A full `computwin validate` took 43 min 16 s (9.0 GB peak RSS) while
three such validations ran at once. Each budget adds headroom to these
measurements; the Tcl command budget is a bound that was not itself measured.

Measured on the canonical gate host (galatheus/epyc (linux x86-64, 96-CPU pod), 2026-10-18), serial, with the
RT-ARCH-143 stage probe. Each wall-clock value is at least 4x the worst release
(gate profile) need and 2x the worst debug need, and `resolution_seconds` is at
least 4x `elaboration_seconds`. Earlier values that already meet the rule are kept.

| Budget | Default | Measured need | Authored |
| --- | --- | --- | --- |
| `elaboration_seconds` | 300 | Yosys elaborate pass 79.8 s release, 81.1 s debug (about 102 s debug with three validations at once) | 400 |
| `constraint_seconds` | 300 | Tcl child 21.9 s release, 21.7 s debug | 300 |
| `constraint_commands` | 100000 | bound, not itself measured | 40000000 |
| `constraint_memory_bytes` | 268435456 (256 MiB) | Tcl peak 1,086,332,928 bytes resident (sampled every 0.2 s) | 1610612736 |
| `constraint_output_bytes` | 8388608 (8 MiB) | Tcl output 50,165 bytes with the per-module script of RT-ARCH-834 (50,110 on 2026-11-20, plus the 55 bytes of the loader's path-index record of RT-ARCH-945: 41 + 2n with n = 7, the digits of the object count 9,543,044 read from the stage-timing line of a run on 2026-11-21; computed, not re-measured; 14,828,882 bytes with the earlier global script on 2026-10-19; earlier Tcl output 15,968,746 bytes) | 25165824 |
| `resolution_seconds` | 300 | 337.2 s release, 1,662.1 s debug; 4x elaboration | 7200 |

The constraint script is authored per module (RT-ARCH-834, 2026-11-20): the Tcl output in the table is that of the per-module script, 50,165 bytes (50,110 before the 55 bytes of RT-ARCH-945's record; it was 14,828,882 bytes with the global script). The Tcl time and memory rows were measured with the global script and were not repeated; the authored budgets are unchanged and still admit the design.

A smaller budget still rejects as a resource limit.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/showcase-aurora.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/showcase-aurora/design.json` passes.
