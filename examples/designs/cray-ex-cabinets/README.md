# How many chassis does a job need?

Use the same [compute nodes](../hpc-node-comparison/README.md) at three scales.
A node owns its packages, memory and interfaces. A chassis holds a fixed
number of populated blades. A cabinet holds eight chassis. The default builds
one cabinet from the GH200 part of Alps. The larger setting repeats each
machine's compute population. Pick one system per build.

## Find space for 15 whole nodes

```sh
d=examples/designs/cray-ex-cabinets
g=/tmp/cray-ex.graph
computwin build "$d/design.v" -o "$g"
computwin target query "$g" --operation list --arguments \
  '{"kinds":["rack"],"page_size":200}' --json
computwin target query "$g" --operation list --arguments \
  '{"kinds":["device"],"hierarchy_scope":"site/rows[0]/row/cabinets[0]/rack","include_properties":true,"properties":["hierarchy_ancestry","specification_id"],"page_size":160}' --json
computwin target query "$g" --operation list --arguments \
  '{"kinds":["device"],"hierarchy_scope":"site/rows[0]/row/cabinets[0]/rack/chassis[0]/alps/enclosure","page_size":16}' --json

export PYTHONPATH=python/computwin_topology/src
python3 "$d/placement.py" "$g" 'site/rows[0]/row/cabinets[0]/rack' 15
python3 examples/showcase/node_resources.py "$g" \
  'site/rows[0]/row/cabinets[0]/rack/chassis[0]/alps/enclosure/blades[6]/boards[1]/node'
```

The first Python call finds **14 + 1** nodes across two chassis. The
second inspects four Grace CPUs, four Hopper GPUs, four host memory
groups and four network adapters in a single owner. Use Python 3.11+.

[placement.py](placement.py) pages through one pinned target session,
groups devices by their typed `tray` ancestor, separates compute and
storage by specification, then tries the most populated chassis first.
For identical whole-node slots the largest `k` chassis give the greatest
possible capacity at that `k`. The first sufficient prefix minimizes the
number of chassis. Ties follow model paths. It rejects a request above
the installed compute count. To inspect just one chassis, copy its
`tray` path from `hierarchy_ancestry` into `hierarchy_scope`. The last
CLI query above selects the first 14 nodes in the default Alps cabinet.

The result is a structural lower bound, with every node assumed free. The
candidate names model owners. An allocation can span more chassis. Use
scheduler and runtime evidence before mapping these to ranks, hostnames,
CPUs or accelerators. The NICs are inventory only. The missing compute
reachability warning is expected. No switch fabric, port numbers, rack
coordinates or bandwidth guarantees are implied.

For a Cray EX cabinet with both the compute inventory and a working
local interconnect, see the [LUMI-G group](../lumi-g-group/README.md).

## Choose the population

Set `SYSTEM` and `FULL` in [design.json](design.json). Use a fresh output
path for each choice. `FULL=0` builds one cabinet. Run `FULL=1` on the
cluster. Each row below describes a
separate model. For systems 0–2, pass `'site/cabinets[0]/rack'` to the
Python example. Only Alps uses rows.

| SYSTEM | Compute population | Blades per chassis × nodes per blade | Compute nodes per cabinet | Minimum chassis for 15 | Full cabinets × compute nodes | Full accelerator population |
| ---: | --- | ---: | ---: | ---: | ---: | --- |
| 0 | Frontier | 8 × 2 | 128 | 1 | 77 × 128 = 9,856 | 39,424 MI250X packages, 78,848 GCDs |
| 1 | Aurora | 8 × 1 | 64 | 2 | 166 × 64 = 10,624 | 63,744 Max 1550 GPUs, 127,488 tiles |
| 2 | El Capitan | 8 × 2 | 128 | 1 | 90 × 128 = 11,520 | 46,080 MI300A APUs |
| 3 | Alps GH200 | 7 × 2 | 112 | 2 | 24 × 112 = 2,688 | 10,752 Grace Hopper superchips |

The topologies are in [design.v](design.v). Each machine has its own
chassis specification and reuses the [node modules](../../../libraries/devices/hpc_nodes.v).
A cabinet index is an ordinal within the selected population. A blade
index enumerates occupied slots. The model preserves their grouping
without assigning site-specific cabinet IDs or claiming the location
of a vacant slot.

## Sources and interpretation

Public sources consulted on 2026-12-13. See [the specification records](specifications.json)
for component revisions and [the node guide](../hpc-node-comparison/README.md)
for the per-socket, cache and memory details.

- **Frontier.** Use the [OLCF machine guide](https://docs.olcf.ornl.gov/systems/frontier_user_guide.html)
  for the installation size. The [HPE architecture slides, v7, p. 4](https://www.olcf.ornl.gov/wp-content/uploads/2-15-23-Frontier-System-Architecture-public-v7.pdf#page=4)
  describe an EX4000 with eight chassis and up to 64 EX235A blades. At
  two nodes per blade the published 128-node cabinet fills all positions.
  The [Dragonfly comparison](../showcase-frontier/README.md) keeps the
  9,408-node figure used in the allocation documentation.
- **Aurora.** [ALCF's hardware table](https://docs.alcf.anl.gov/aurora/)
  gives the full population. The [2024 blade overview, p. 3](https://www.alcf.anl.gov/sites/default/files/2024-07/Aurora-DataFlow-28Feb24.pdf#page=3)
  shows 16 DDR DIMMs per compute blade, eight compute blades and four
  switch blades per chassis. DDR capacity is grouped by socket. The
  switch blades are recorded as omissions. The
  [job guide](https://docs.alcf.anl.gov/aurora/running-jobs-aurora/)
  describes eight chassis in two columns and four levels. Chassis numbers
  increase left to right, bottom to top. The name `x4109c0s0b0n0` puts
  one node at chassis 0, slot 0, board 0. With one board and node per
  blade, the corresponding local suffix is
  `chassis[0]/aurora/enclosure/blades[0]/node`. A rack is a Dragonfly
  group. See the [configured network](../showcase-aurora/README.md).
- **Alps.** [CSCS's hardware guide](https://docs.cscs.ch/alps/hardware/)
  describes four rows of six cabinets, each with one blade position
  left empty per chassis for power. Each occupied blade has two boards
  with one node apiece. In the guide's example `x1100c0s6b1n0`, the second
  board is `b1` and the node remains `n0`. The
  [system table](https://www.cscs.ch/computers/alps/) gives 128 GB of
  host memory and 96 GB of HBM3 per module. The
  [Santis guide](https://docs.cscs.ch/clusters/santis/) gives 115 GB of
  host memory by default per requested GPU. Account for the difference
  when sizing a job. The [network comparison](../showcase-alps/README.md)
  uses a different physical packing.

### El Capitan and shared storage

[LLNL's hardware overview](https://hpc.llnl.gov/documentation/user-guides/using-el-capitan-systems/hardware-overview)
reports 90 cabinets, 11,520 compute nodes and 720 Rabbit modules. The
[2025 ATPESC slides, LLNL-PRES-2009126](https://extremecomputingtraining.anl.gov/wp-content/uploads/sites/96/2025/07/Scaling-El-Capitan_ATPESC-2025.pdf#page=16)
place one Rabbit per chassis. This gives eight chassis per cabinet,
each serving 16 compute nodes. Grouping them into eight pairs follows
the two-node MI300A blade in [HPE's EX255a QuickSpecs, rev. 20, p. 15](https://www.hpe.com/psnow/downloadDoc/HPE%20Cray%20Supercomputing%20EX%20QuickSpecs-a00094635enw.pdf?contentDisposition=attachment&form=false&hf=regular&id=a00094635enw.pdf&isFutureVersion=false&isLinearized=false&preview=false&ver=20#page=15).
This is a reconstruction. LLNL's [March 2026 overview, p. 5](https://hpc.llnl.gov/sites/default/files/2026-03/Getting-started-March-2026.pdf#page=5)
shows a different boundary of 87 cabinets, 11,104 compute nodes and 696
Rabbits. The [network comparison](../showcase-el-capitan/README.md)
uses another population.

Each Rabbit owns one EPYC processor, 16 active NVMe drives and two spares.
[LLNL's SC26 ElMerFold paper, p. 7](https://computing.llnl.gov/sites/default/files/2026-11/ElMerFold-Finalist-SC26.pdf#page=7)
specifies 2 TiB per active drive and PCIe connections to 16 compute
nodes. That yields 32 TiB raw per chassis. The slides give a rounded
2 TB per compute node. Spare capacity and job quotas remain unknown.
The [storage guide](https://hpc.llnl.gov/documentation/user-guides/using-el-capitan-systems/file-systems-rabbits)
describes XFS and Lustre use, and also says two Rabbits per rack. That
would yield only 180 across 90 cabinets. This example follows the 720
figure corroborated by the paper.

A cabinet therefore lists 136 computer devices. Only 128 are compute
slots. To inspect the other eight, pass an owner such as
`'site/cabinets[0]/rack/chassis[0]/el_capitan/enclosure/rabbit'` to
[node_resources.py](../../showcase/node_resources.py). Do not multiply a
shared drive set by the number of nodes that can access it.
