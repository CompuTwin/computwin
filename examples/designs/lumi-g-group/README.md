# LUMI-G from a GPU package to a switch

Which CPU cores are close to a given GPU, and does a message to its
neighbor need a switch-to-switch link? This example keeps both questions
in the **same snapshot**. It models one electrical group of the LUMI-G
partition, including the blades, memory domains, GPU dies, adapter
bindings and copper circuits inside the cabinet.

## Trace one pair

Run from the checkout root. Brackets in these paths are literal.

```sh
d=examples/designs/lumi-g-group
g=/tmp/lumi-group.graph
computwin build "$d/design.v" -o "$g"
computwin validate "$g" --sources "$d/design.v" --format json
computwin target brief "$g" --json
a='rack/chassis[0]/assembly/blades[0]/positions[0]/node'
b='rack/chassis[0]/assembly/blades[0]/positions[1]/node'
computwin target inspect "$g" --entity \
  '{"kind":"internal_component","owner_path":"rack/chassis[0]/assembly/blades[0]/positions[0]/node","component_id":"hardware/modules[0]/package_gpu"}' --json
computwin target query "$g" --operation connections --arguments \
  '{"entity":{"kind":"internal_component","owner_path":"rack/chassis[0]/assembly/blades[0]/positions[0]/node","component_id":"hardware/modules[0]/adapter"},"direction":"both"}' --json
computwin reach "$g" "$a/nic0" "$b/nic0"
PYTHONPATH=python/computwin_topology/src python3 examples/showcase/node_resources.py "$g" "$a" "$b"
```

1. On both nodes, `hardware/modules[0]/package_gpu` is an MI250X in
   `d3`. Its two graphics compute dies (GCDs) belong to one package.
   `cpu/l3[6]/cpus` and `cpu/l3[7]/cpus` share that NUMA domain with
   `memory_domains[3]/dram`. CPU and GPU visibility at runtime can differ.
2. The adapter in that module has a `fabric_binding` from its internal
   `port0` to the node's `nic0`. Check `items[0].fabric_port.path`. Two
   GCDs use one module endpoint. A rank per GCD would give eight ranks
   contending for four endpoints on each node.
3. With the default wiring the path crosses
   `rack/switches[0]/peers[2]/link`. Count two endpoint circuits,
   four forwarding steps through two switches and one mesh link.
   The seven-edge limit applies to every pair of endpoints in the group.

Use the [node comparison](../hpc-node-comparison/README.md) for the full
mapping of graphics modules to CPU domains, including the distinction
between 64 physical cores and the usual 56 available to a job.

## Two published descriptions of the same four endpoints

The [November 2026 LUMI architecture course](https://lumi-supercomputer.github.io/LUMI-training-materials/2day-20261109/101-Architecture/)
describes four network boards per blade, each carrying two interfaces.
Under “Switch blades” the two nodes on a blade use different pairs of
switches. The [network guide](https://docs.lumi-supercomputer.eu/hardware/network/#lumi-g)
instead places each of a node's four endpoints on a distinct switch.
Neither source supplies an installed port map. [Compare the two accounts in a temporary directory](../../showcase/README.md#compare-variants-without-editing-the-design)
by changing `PAIRED` in a copy of [design.json](design.json).

| `PAIRED` | Switch slots for modules 0, 1, 2, 3 of node A | Slots for node B | `A/nic0` to `B/nic0` |
| ---: | --- | --- | --- |
| 1, course | 1, 1, 3, 3 | 5, 5, 7, 7 | 7 edges via two switches |
| 0, guide | 1, 3, 5, 7 | 1, 3, 5, 7 | 4 edges via one switch |

The slot sequence and order of the modules within each pair are
configured in [design.v](design.v). Switch indices 0–3 in each chassis
represent slots 1, 3, 5 and 7. The same 16 endpoint positions per
switch suffice in either layout. Losing one switch can remove two
endpoints from a given node in the first layout and at most one in
the second. A switch-local path alone cannot predict MPI performance.
Adaptive routing, congestion, process affinity and scheduler placement
matter. No Slurm node names or network interface names are inferred.

## Population and capacity

The course describes eight compute chassis per cabinet in two columns
of four. Each has room for eight two-node blades and faces a rear
assembly with four Slingshot switch blades. The model uses a `tray` for
each front/rear pair. The [network guide](https://docs.lumi-supercomputer.eu/hardware/network/)
reports 124 nodes per electrical group except for 126 in the last.
`GROUP` selects a zero-based group. The earlier chassis fill first
here. Empty slot locations in the real cabinets are unknown.

| Quantity | `GROUP=0` through `22` | `GROUP=23` |
| --- | ---: | ---: |
| Populated blades / nodes | 62 / 124 | 63 / 126 |
| EPYC 7A53 cores | 7,936 | 8,064 |
| 128 GiB host memory domains | 496 | 504 |
| MI250X packages / GCDs | 496 / 992 | 504 / 1,008 |
| Populated / vacant node-facing positions | 496 / 16 | 504 / 8 |
| One-way injection at 200 Gb/s per endpoint | 99.2 Tb/s | 100.8 Tb/s |
| Total local circuits, including 496 mesh links | 992 | 1,000 |

Each of 32 Rosetta switches has 64 ports. In this numbering 0–30
connect to the 31 local peers, 31–46 face the nodes, and 47–63 remain
outside the study. The 544 remaining switch positions do not imply
544 installed global cables. The [full LUMI-G comparison](../showcase-lumi/README.md)
adds a configured optical network between groups.

The [specifications](specifications.json) represent each electrical
circuit by a single contact with a study-specific mating pair. The
1 m endpoint and 2 m mesh lengths are stand-ins. Several circuits can
share a physical connector. Use the cable count for logical connectivity
only. Physical placement within the chassis, lane maps, global traffic,
coolant paths and management wiring are omitted. Single-homed endpoints
and unassessed cable reach appear in validation.

The course gives up to 5 kW per compute blade and 250 W per switch
blade. Multiplying those limits gives 310 or 315 kW for the compute
blades plus up to 8 kW for the switches. This excludes other equipment
and describes neither measured draw nor a cabinet power limit.

Sources retrieved 2026-12-13. The [LUMI-G hardware guide](https://docs.lumi-supercomputer.eu/hardware/lumig/)
and [binding guide](https://docs.lumi-supercomputer.eu/runjobs/scheduled-jobs/distribution-binding/)
support the [shared node definitions](../hpc-node-comparison/specifications.json).
The network guide and the 2026-11-09 course linked above supply the
group, blade and switch details.
