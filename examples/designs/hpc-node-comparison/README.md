# Compute nodes from eight supercomputers

Use the same query to compare a socket, an installed accelerator package,
a die, a memory pool and a network interface. Each top-level name in
[design.v](design.v) owns one independent specimen. These are structural
inventories without external wiring. LUMI-G's four available ports have
no peers here. Connect them in the [electrical group](../lumi-g-group/README.md)
to inspect both NUMA affinity and external reach in one model.

```sh
g=/tmp/hpc-nodes.graph
computwin build examples/designs/hpc-node-comparison/design.v -o "$g"
computwin target brief "$g" --json
computwin target query "$g" --operation list --arguments \
    '{"kinds":["internal_component"],"owner_path":"frontier","include_properties":true,"page_size":100}' --json
computwin target inspect "$g" --entity \
    '{"kind":"internal_component","owner_path":"lumi_g","component_id":"hardware/modules[0]/package_gpu"}' --json
PYTHONPATH=python/computwin_topology/src python3 examples/showcase/node_resources.py \
    "$g" frontier lumi_g aurora el_capitan alps_gh200 summit jaguar_xt5 cm5_vector
```

The [Python client](../../showcase/node_resources.py) reads every page
in one session. Look at `counts_by_kind` first, then the groups with
their instance IDs, source revisions and individual capacities. Select
an owner before summing. For example, a brief can group all eight
MI250X packages across Frontier and LUMI-G together.

## Node inventory

| Owner | Processor | Accelerators | Memory and local storage | Modeled interfaces |
| --- | --- | --- | --- | --- |
| `frontier` | 64-core EPYC | 4 MI250X, 8 GCDs | 512 GB DDR4, 512 GB HBM2e, 2 × 1.92 TB SSD | 4 Slingshot |
| `lumi_g` | 64-core EPYC 7A53 | 4 MI250X, 8 GCDs | 4 × 128 GiB DDR4, 512 GB HBM | 4 Slingshot |
| `aurora` | 2 Xeon Max 9470C × 52 cores | 6 Max 1550, 12 tiles | 1 TiB DDR5, 128 GiB CPU HBM2e, 768 GiB GPU HBM2e | 8 Slingshot 11 |
| `el_capitan` | 4 MI300A × 24 CPU cores | 6 XCDs per APU | 4 × 128 GiB HBM3 shared between CPU and GPU | 4 Slingshot |
| `alps_gh200` | 4 Grace × 72 Arm cores | 4 Hopper | 4 × 128 GB LPDDR5X, 4 × 96 GB HBM3 | 4 Slingshot |
| `summit` | 2 POWER9 × 22 cores | 6 V100 | 512 GB DDR4, 6 × 16 GB HBM2, 1.6 TB NVMe | omitted |
| `jaguar_xt5` | 2 Opteron 2435 × 6 cores | none | 16 GB host memory | omitted |
| `cm5_vector` | SPARC | 4 vector units | 4 banks, capacity depends on model | one data/control interface |

GB and TB use powers of 1,000, GiB and TiB use powers of 1,024. These
are conversions of the selected sources' labels. Capacities describe
hardware. They do not account for firmware reservations or live allocations.

## Which CPU should feed a GCD?

The [Frontier guide](https://docs.olcf.ornl.gov/systems/frontier_user_guide.html)
and [LUMI binding guide](https://docs.lumi-supercomputer.eu/runjobs/scheduled-jobs/distribution-binding/)
publish the following arrangement. In both owners, read
`configured_numa_domain_id` on each `hardware/modules[i]/package_gpu`
and its corresponding `cpu/l3[j]/cpus` groups. The inspect command
above returns **`d3` for package 0**. Use the two GCDs under the package
for finer granularity. The group indices follow the published physical
core order, with the first eight cores in group 0.

| Package index | GCDs in the guides | Configured NUMA domain | L3 groups | Physical core ranges |
| ---: | --- | --- | --- | --- |
| 0 | 0, 1 | `d3` | 6, 7 | 48–55, 56–63 |
| 1 | 2, 3 | `d1` | 2, 3 | 16–23, 24–31 |
| 2 | 4, 5 | `d0` | 0, 1 | 0–7, 8–15 |
| 3 | 6, 7 | `d2` | 4, 5 | 32–39, 40–47 |

The eight `cpu` groups represent cores sharing an L3, as in
[AMD's third-generation EPYC description, p. 2](https://docs.amd.com/api/khub/documents/b3Hsupu8dUMeEy2y5~KS5w/content#page=2).
Count the 64 physical cores once at the package. The guides describe
56 available under the usual reservations. Live CPU masks and HIP
ordinals depend on allocation and visibility. The
[LUMI-G guide](https://docs.lumi-supercomputer.eu/hardware/lumig/)
specifies 32 MiB per L3 and 128 GiB of DDR4 per domain. The Frontier
model keeps DDR4 at node scope and leaves cache size unknown.

HIP can address each GCD separately with its own 64 GB memory slice.
The 128 GB capacity is stored once per MI250X. The two dies have 110
active compute units each and up to 200 GB/s per direction between them.
LUMI describes up to 400 GB/s summed over both directions and 100 or
200 GB/s bidirectional between dies on different packages. Its
[network guide](https://docs.lumi-supercomputer.eu/hardware/network/)
gives one 200 Gb/s Slingshot endpoint per module. The
[Frontier guide](https://docs.olcf.ornl.gov/systems/frontier_user_guide.html)
lists the same rate. For the wired LUMI-G study, `p[i]` exports the
adapter of `hardware/modules[i]` through a single logical electrical
contact. Neither the study connector nor the configured index identifies
a physical pin or an operating system NIC.

## Other programming decisions

- **Aurora.** Keep the two sets of host HBM separate from GPU memory.
  [ALCF's hardware table](https://docs.alcf.anl.gov/aurora/) specifies
  GiB even where the prose uses GB. In the [documented flat memory mode](https://docs.alcf.anl.gov/aurora/running-jobs-aurora/)
  CPU and DDR5 domains `d0` and `d1` pair with HBM domains `d2` and
  `d3`. Join on `configured_numa_socket_id`. The latter two domains have
  no CPU members. Each CPU supports two threads per core. Three GPU
  positions are grouped per socket in model order. Each GPU contains
  two tiles. The Level Zero hierarchy setting can expose six composite
  devices or twelve tiles. One tile has four command streamers and 448
  active vector engines. The six GPUs have all-to-all Xe Link connectivity.
  Xe Link routes, PCIe paths and runtime ordinals are outside this inventory.
- **El Capitan.** `sockets[2]/apu` and `sockets[2]/shared_memory` both
  have configured domain `d2`. One APU is represented by one
  `cpu_package` with three CPU complex dies, six accelerator complex
  dies and four I/O dies. There are 52 dies in the four packages.
  Counting four extra discrete GPUs would double count the accelerator
  function. [LLNL's hardware table](https://hpc.llnl.gov/documentation/user-guides/using-el-capitan-systems/hardware-overview)
  gives 512 GiB HBM3 per node. The equal four-way division follows its
  one-domain-per-socket layout. The prose uses GB. Each domain's eight
  HBM stacks form one pool. A configured domain ID cannot set a live
  operating system affinity mask by itself.
- **Alps.** The [CSCS cabinets](https://docs.cscs.ch/alps/hardware/)
  contain multiple kinds of node. Here each [GH200 superchip](https://docs.cscs.ch/clusters/santis/)
  pairs an Arm CPU with a Hopper GPU. The
  [platform training slides, p. 10](https://www.cscs.ch/fileadmin/user_upload/contents_userLab/getting_started_on_alps_platforms.pdf#page=10)
  describe NVLink-C2C and the 512 GB of host memory. The
  [system table](https://www.cscs.ch/computers/alps/) assigns 128 GB to
  each Grace socket. CSCS's [OpenMPI example](https://docs.cscs.ch/software/communication/openmpi/)
  lists four CXI interfaces. The
  [2024 CHRONOS guidelines, p. 3](https://www.cscs.ch/fileadmin/user_upload/contents_userLab/CHRONOS_Tier-0_Technical_Guidelines_2024.pdf#page=3)
  specify 200 Gb/s injection per GPU. Unified addressing leaves local
  and remote access costs distinct.
- **Summit.** Three GPUs belong to each POWER9 group. This is the standard
  [compute node](https://docs.olcf.ornl.gov/systems/summit_user_guide.html).
  The guide distinguishes a 54-node high-memory subset and gives 1.6 TB
  for the standard burst buffer. The [system overview](https://www.olcf.ornl.gov/olcf-resources/compute-systems/summit/)
  also mentions 800 GB. Use the guide's configuration for this example
  and check the allocation before staging data. The dual-rail EDR fabric
  is outside this snapshot.
- **Jaguar.** This is the six-core-per-socket XT5, before the XK6
  transition. See [ORNL's applications report, p. 28](https://info.ornl.gov/sites/publications/Files/Pub22526.pdf#page=28)
  and [2011 operational assessment, table 3.1](https://info.ornl.gov/sites/publications/files/Pub32006.pdf#page=48).
  That configuration used SeaStar2 networking. There is no GPU offload
  in this node.
- **CM-5.** The 1991 [Thinking Machines technical summary, figure 27](https://www.bitsavers.org/pdf/thinkingMachines/CM5/nov06/ConnectionMachineCM-5TechnicalSummary1991.pdf)
  shows a dedicated 72-bit path from each vector unit to its bank. The
  SPARC control processor and four vector engines have different roles.
  An application can use neither total memory nor GPU count to infer
  vector length here. For an explicit vector register and stride example
  see the [CRAY-1](../cray-1-vector/README.md).

All linked sources were consulted 2026-12-13. The [component definitions](specifications.json)
record references and revisions. The [reusable modules](../../../libraries/devices/hpc_nodes.v)
capture containment. The [cabinet study](../cray-ex-cabinets/README.md)
places four of these nodes in their published chassis configurations.
For full-size network comparisons and where their
populations diverge from these systems, start with the [machine guide](../../showcase/README.md).
