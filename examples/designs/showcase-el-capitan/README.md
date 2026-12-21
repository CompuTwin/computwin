# El Capitan and shared-memory APUs

[LLNL's hardware overview](https://hpc.llnl.gov/documentation/user-guides/using-el-capitan-systems/hardware-overview)
lists 90 compute cabinets, 11,520 nodes, 46,080 MI300A APUs and 5,760 TiB
of HBM3. A node has four Slingshot interfaces and four sockets, each
with one shared CPU/GPU memory domain. Query
[`el_capitan`](../hpc-node-comparison/README.md) for the chiplets and
memory ownership. The 11,136-node comparison below is smaller by 384
nodes. Its 88 groups describe the configured network only.

Public sources retrieved 2026-12-13.

## Model the 11,520-node population

[design-population.json](design-population.json) sets `GROUPS=90` and
`COMPUTERS=11520`. One group per compute cabinet is an assumption.
The study retains 32 routers per group and four links per pair.
Only the cabinet, node and NIC populations come from the hardware
overview. At 128 computers and 512 NICs per group this gives 2,880
routers, 44,640 local links, 16,020 global links, 46,080 attachments
and 198,900 physical cables with the configured patching.
For shared Rabbit storage and actual chassis containment, select
`SYSTEM=2` in the [cabinet study](../cray-ex-cabinets/README.md).

Run this variant on the cluster.
The measured budgets below describe the original configuration.

```sh
d=examples/designs/showcase-el-capitan
g=/tmp/el-capitan-population.graph
computwin build "$d/design-population.json" -o "$g"
computwin validate "$g" --sources "$d/design-population.json" --format json
computwin target brief "$g" --json
```

## Configured comparison with the default manifest

The scenario uses 88 Dragonfly groups of 32 configured 64-port routers, 4 global
links per group pair and 11,136 computers with 4 NICs each, every computer
rack and router rack behind a patch panel. The model retains 2,816 routers,
4,224 racks and as many patch panels, 103,504 logical connections,
192,592 physical cables (43,648 local mesh, 15,312 global, and a
patch/trunk/drop path for each of the 44,544 endpoint attachments) and
224,768 installed optics.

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
rack (six or seven computers) upward so its last computer overlaps the
patch panel. The native project uses the full-rack convention in every rack
instead; the comparison test observes all 88 overlapping original racks.

```sh
computwin validate examples/designs/showcase-el-capitan/design.v
computwin build examples/designs/showcase-el-capitan/design.v -o /tmp/showcase-el-capitan.graph
computwin inspect /tmp/showcase-el-capitan.graph
```


## Measured resource budgets

`design.json` authors measured `resource_budgets`, measured on galatheus/epyc
(linux x86-64, 96-CPU pod) with a debug build. At full scale the Tcl constraint
interpreter peaked at 669,167,616 bytes resident (sampled every 0.2 s) over about 16 s,
above the 256 MiB and 2 s defaults, and wrote 10,388,652 bytes of
output, above the 8 MiB default. Yosys elaboration took about 102 s, above the
60 s default. A full `computwin validate` took 24 min 16 s (5.6 GB peak RSS) while
three such validations ran at once. Each budget adds headroom to these
measurements; the Tcl command budget is a bound that was not itself measured.

Measured on the canonical gate host (galatheus/epyc (linux x86-64, 96-CPU pod), 2026-10-18), serial, with the
RT-ARCH-143 stage probe. Each wall-clock value is at least 4x the worst release
(gate profile) need and 2x the worst debug need, and `resolution_seconds` is at
least 4x `elaboration_seconds`. Earlier values that already meet the rule are kept.

| Budget | Default | Measured need | Authored |
| --- | --- | --- | --- |
| `elaboration_seconds` | 300 | Yosys elaborate pass 85.2 s release, 84.9 s debug (about 102 s debug with three validations at once) | 400 |
| `constraint_seconds` | 300 | Tcl child 14.0 s release, 14.7 s debug | 300 |
| `constraint_commands` | 100000 | bound, not itself measured | 20000000 |
| `constraint_memory_bytes` | 268435456 (256 MiB) | Tcl peak 669,167,616 bytes resident (sampled every 0.2 s) | 1207959552 |
| `constraint_output_bytes` | 8388608 (8 MiB) | Tcl output 59,373 bytes with the per-module script of RT-ARCH-834 (59,318 on 2026-11-20, plus the 55 bytes of the loader's path-index record of RT-ARCH-945: 41 + 2n with n = 7, the digits of the object count 5,947,900 read from the stage-timing line of a run on 2026-11-21; computed, not re-measured; 9,519,724 bytes with the earlier global script on 2026-10-19; earlier Tcl output 10,388,652 bytes) | 16777216 |
| `resolution_seconds` | 300 | 239.5 s release, 1,034.4 s debug; 4x elaboration | 3600 |

The constraint script is authored per module (RT-ARCH-834, 2026-11-20): the Tcl output in the table is that of the per-module script, 59,373 bytes (59,318 before the 55 bytes of RT-ARCH-945's record; it was 9,519,724 bytes with the global script). The Tcl time and memory rows were measured with the global script and were not repeated; the authored budgets are unchanged and still admit the design.

A smaller budget still rejects as a resource limit.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/showcase-el-capitan.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/showcase-el-capitan/design.json` passes.
