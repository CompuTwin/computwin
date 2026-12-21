# Frontier and the two published node counts

The [OLCF machine guide](https://docs.olcf.ornl.gov/systems/frontier_user_guide.html)
gives 77 cabinets × 128 compute nodes = 9,856. The
[2024 operational assessment](https://www.olcf.ornl.gov/wp-content/uploads/2024-OLCF-Operational-Assessment-Report.pdf#page=125)
also reports 9,856. The [allocation page](https://docs.olcf.ornl.gov/accounts/accounts_and_projects.html)
gives 9,408, the number used in this comparison. Treat 9,856 as the
guide's installed count and obtain job size from the allocation. The
[`frontier` inventory](../hpc-node-comparison/README.md) distinguishes
four MI250X packages, eight graphics compute dies and four Slingshot
interfaces per node.

Public sources retrieved 2026-12-13.

## Model the 9,856-node population

[design-population.json](design-population.json) sets `GROUPS=77` and
`COMPUTERS=9856`. The [OLCF architecture overview, slide 14](https://www.olcf.ornl.gov/wp-content/uploads/Frontier-Architecture-Overview_Abraham.pdf#page=14)
describes 32 switches per group and four links per pair for the earlier
74-group system. This variant extrapolates that wiring rule to the guide's
77 cabinets. One group has 128 computers and 512 NICs. The whole fabric
has 2,464 routers, 38,192 local links, 11,704 global links and 39,424
endpoint attachments. The configured three-segment attachments bring the
cable count to 168,168. The [cabinet model](../cray-ex-cabinets/README.md)
with `SYSTEM=0` gives the physical chassis and blades.

Run this variant on the cluster.
The measured budgets below describe the original configuration.

```sh
d=examples/designs/showcase-frontier
g=/tmp/frontier-population.graph
computwin build "$d/design-population.json" -o "$g"
computwin validate "$g" --sources "$d/design-population.json" --format json
computwin target brief "$g" --json
```

## Configured comparison with the default manifest

The scenario uses 74 Dragonfly groups of 32 configured 64-port routers, 4 global
links per group pair and 9,408 computers with 4 NICs each, every computer
rack and router rack behind a patch panel. The model retains 2,368 routers,
3,552 racks and as many patch panels, 85,140 logical connections,
160,404 physical cables (36,704 local mesh, 10,804 global, and a
patch/trunk/drop path for each of the 37,632 endpoint attachments) and
189,184 installed optics.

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
rack (seven computers) upward so its last computer overlaps the
patch panel. The native project uses the full-rack convention in every rack
instead; the comparison test observes all 64 overlapping original racks.

```sh
computwin validate examples/designs/showcase-frontier/design.v
computwin build examples/designs/showcase-frontier/design.v -o /tmp/showcase-frontier.graph
computwin inspect /tmp/showcase-frontier.graph
```


## Measured resource budgets

`design.json` authors measured `resource_budgets`, measured on galatheus/epyc
(linux x86-64, 96-CPU pod) with a debug build. At full scale the Tcl constraint
interpreter peaked at 576,180,224 bytes resident (sampled every 0.2 s) over about 12 s,
above the 256 MiB and 2 s defaults, and wrote 8,761,098 bytes of
output, above the 8 MiB default (8,030,714 bytes after RT-ARCH-201). Yosys elaboration took about 76 s, above the
60 s default. A full `computwin validate` took 20 min 46 s (4.6 GB peak RSS) while
three such validations ran at once. Each budget adds headroom to these
measurements; the Tcl command budget is a bound that was not itself measured.

Measured on the canonical gate host (galatheus/epyc (linux x86-64, 96-CPU pod), 2026-10-18), serial, with the
RT-ARCH-143 stage probe. Each wall-clock value is at least 4x the worst release
(gate profile) need and 2x the worst debug need, and `resolution_seconds` is at
least 4x `elaboration_seconds`. Earlier values that already meet the rule are kept.

| Budget | Default | Measured need | Authored |
| --- | --- | --- | --- |
| `elaboration_seconds` | 300 | Yosys elaborate pass 62.8 s release, 61.1 s debug (about 76 s debug with three validations at once) | 300 |
| `constraint_seconds` | 300 | Tcl child 13.4 s release, 11.9 s debug | 300 |
| `constraint_commands` | 100000 | bound, not itself measured | 20000000 |
| `constraint_memory_bytes` | 268435456 (256 MiB) | Tcl peak 576,180,224 bytes resident (sampled every 0.2 s) | 1073741824 |
| `constraint_output_bytes` | 8388608 (8 MiB) | Tcl output 53,841 bytes with the per-module script of RT-ARCH-834 (53,786 on 2026-11-20, before the loader's path-index record of RT-ARCH-945; 8,030,714 bytes with the earlier global script on 2026-10-19; earlier Tcl output 8,761,098 bytes) | 16777216 |
| `resolution_seconds` | 300 | 185.2 s release, 783.8 s debug; 4x elaboration | 3600 |

The constraint script is authored per module (RT-ARCH-834, 2026-11-20): the Tcl output in the table is that of the per-module script, 53,841 bytes (it was 8,030,714 bytes with the global script). The Tcl time and memory rows were measured with the global script and were not repeated; the authored budgets are unchanged and still admit the design.

A smaller budget still rejects as a resource limit.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/showcase-frontier.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/showcase-frontier/design.json` passes.
