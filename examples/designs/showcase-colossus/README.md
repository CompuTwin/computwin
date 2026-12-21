# Colossus and a 200,000-port Ethernet scenario

[NVIDIA's 2024 announcement](https://nvidianews.nvidia.com/news/spectrum-x-ethernet-networking-xai-colossus/)
describes 100,000 Hopper GPUs with Spectrum-X Ethernet, SN5600 switches
and BlueField-3 SuperNICs. The [operator's timeline](https://x.ai/colossus)
reports a subsequent doubling to 200,000 GPUs. Those are deployment
milestones. The 200,000 NICs below come from 25,000 configured machines
with eight ports apiece. They establish neither the GPU population nor
the operator's rack and spine layout. For a smaller comparison of Ethernet
rail and switch counts, try the [Rubin SU](../vera-rubin-nvl72/README.md).

Public sources retrieved 2026-12-13.

## Configured comparison

The scenario uses 17 halls of eight rows, 3,125 compute racks and
25,000 computers with eight NICs each. Each hall has seven 24-rack rows and a
final row of 16 racks (halls 0-13) or 15 racks (halls 14-16). Every row holds
one leaf plane per NIC, and plane p's 782 spines and 391 configured 64-port
cores span the plane-p spine and core rows of all 17 halls. The model retains
15,640 switches, 18,765 racks, 9,381 patch panels, 600,384 logical
connections, 1,000,384 physical cables (a patch/trunk/drop path for each of
the 200,000 endpoint attachments, 200,192 leaf-spine and 200,192 spine-core
cables) and 1,200,960 installed optics.

The reusable [`libraries/topologies/showcase_clos.v`](../../../libraries/topologies/showcase_clos.v)
topology and [`libraries/devices/showcase_clos_devices.v`](../../../libraries/devices/showcase_clos_devices.v)
device library express all wiring with parameters and `generate`
(`rt_scl_multihall_datacenter`). Rows reuse the planar row of the Summit
project, and both tier stripes use the closed rotating-tier mapping over
every hall's plane-p devices. `design.v` only selects the original's
dimensions.

Hardware is configured generic hardware copied from the original intent
(400 Gbit/s OSFP, MPO-12, 12-strand fiber, source cable lengths): no vendor
product, link protocol (ports are medium-only `optical`; the source comments
mention Spectrum-X Ethernet but the model declares none), chip or GPU
inventory, electrical lane map or device geometry is asserted. Tcl supplies the
original hall grid, row layout, rack coordinates, rack units and one
reachability domain per plane (NIC p of every computer), authored per module
(`current_block`: a rack, a leaf plane, a row, a hall, the datacenter; the
domain `DC:plane<P>` is the datacenter's). The original
declares no planes, but its expansion links each NIC index only within its own
leaf/spine/core plane, so one domain over every NIC would be unreachable.
Connector positions and device world geometry remain unknown, so validation
reports cable reach as unassessed. At this scale add `--release` after
`cargo run`; the measurements below are release.

```sh
computwin validate examples/designs/showcase-colossus/design.v
computwin build examples/designs/showcase-colossus/design.v -o /tmp/showcase-colossus.graph
computwin inspect /tmp/showcase-colossus.graph
```


## Measured resource budgets

Measured on the canonical gate host (galatheus/epyc (linux x86-64, 96-CPU pod), 2026-10-18), serial, with the
RT-ARCH-143 stage probe; the memory, output and command rows come from
the showcase-grouped release measurement. Each wall-clock value is at least 4x
the worst release (gate profile) need and 2x the worst debug need, and
`resolution_seconds` is at least 4x `elaboration_seconds`. Earlier values that
already meet the rule are kept. A full release `computwin validate` took 28 min
38 s (31.0 GB peak RSS), passing with two warnings (cable reach unassessed).

| Budget | Default | Measured need | Authored |
| --- | --- | --- | --- |
| `elaboration_seconds` | 300 | Yosys elaborate pass 95.5 s release, 100.3 s debug (101 s in an earlier release validate) | 500 |
| `constraint_seconds` | 300 | Tcl child 176.8 s release, 182.1 s debug (169 s in an earlier release validate) | 720 |
| `constraint_commands` | 100000 | between 100,001 and 1,000,000 (100,000 stops, 1,000,000 passes) | 4000000 |
| `constraint_memory_bytes` | 268435456 (256 MiB) | Tcl peak 3,779,907,584 bytes resident (sampled every 0.2 s) | 5368709120 |
| `constraint_output_bytes` | 8388608 (8 MiB) | Tcl output 45,049,193 bytes | 67108864 |
| `resolution_seconds` | 300 | 1,613.6 s release, 7,333.1 s debug (2x is 14,667 s; the earlier 14,400 was under 2x) | 15000 |

A smaller budget still rejects as a resource limit.

The `constraint_*` rows were measured with the earlier global script (three nested loops over halls,
rows and racks); the per-module script runs its bodies once per term, and the authored values are
kept unchanged.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/showcase-colossus.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/showcase-colossus/design.json` passes.
