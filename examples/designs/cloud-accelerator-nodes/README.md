# Public cloud accelerator instance shapes

Compare the resources a program can ask for without assuming a physical
datacenter topology. These are seven **independent** instance profiles.
The CPU object counts cores in the offered shape. It makes no socket
or NUMA assignment. One GPU entry represents a package. A card is an
inventory object. The example has no live ENIs, IP addresses or connections.

```sh
g=/tmp/cloud.graph
computwin build examples/designs/cloud-accelerator-nodes/design.v -o "$g"
computwin target brief "$g" --json
PYTHONPATH=python/computwin_topology/src python3 examples/showcase/node_resources.py \
    "$g" p5 p5e p5en p6_b200 p6_b300 p6e_gb200 nd_h100_v5
```

The provider labels and units below are deliberate. The [target consumer](../../showcase/node_resources.py)
keeps a value in bytes with its source and leaves unknowns visible.

| Owner | Instance | vCPUs / cores | Host GiB | GPU inventory | Network cards | Advertised fabric Gb/s |
| --- | --- | --- | ---: | --- | ---: | ---: |
| `p5` | p5.48xlarge | 192 / 96 | 2,048 | 8 × H100, 80 GiB each | 32 | 3,200 |
| `p5e` | p5e.48xlarge | 192 / 96 | 2,048 | 8 × H200, 141 GiB | 32 | 3,200 |
| `p5en` | p5en.48xlarge | 192 / 96 | 2,048 | 8 × H200, 141 GiB | 16 | 3,200 |
| `p6_b200` | p6-b200.48xlarge | 192 / 96 | 2,048 | 8 × B200, 179 GiB | 8 | 3,200 |
| `p6_b300` | p6-b300.48xlarge | 192 / 96 | 4,096 | 8 × B300, capacity unresolved | 17 | 6,400 |
| `p6e_gb200` | p6e-gb200.36xlarge | 144 / 144 | 960 | 4 × B200, 185 GiB | 17 | 3,200 |
| `nd_h100_v5` | Standard_ND96isr_H100_v5 | 96 / 96 | 1,900 | 8 × H100, 80 GB | 8 | 3,200 |

- P5 and P5e use EPYC 7R13. P5en uses Sapphire Rapids. P6-B200 and
  P6-B300 use Emerald Rapids. Each of these five has eight 3,800 GB local
  NVMe SSDs. The P6e-GB200 shape uses Grace (Arm64) and three 7,500 GB
  local SSDs. A binary built exclusively for x86-64 needs a different
  target for the Grace profile.
- The EC2 P6-B300 row lists 2,148 GiB overall and 268 GiB per GPU.
  Eight times 268 is 2,144. The model leaves capacity unknown pending
  reconciliation. Likewise, EC2's B200 values and the
  [DGX B200 guide](../nvidia-dgx-b200-superpod/README.md) use different
  product boundaries and units.
- An EC2 network card index can have multiple interfaces. Card count
  cannot determine the populated EFA device list, one-to-one GPU
  affinity or per-card bandwidth. Check the actual allocation before
  binding processes. See the [configured EFA fabric](../aws-efa-inspired/README.md)
  and the [Trainium3 scale-up model](../trainium3-ultraserver/README.md).
- Azure documents one 1,024 GiB temporary disk, 96 Sapphire Rapids
  cores, NVLink 4 within the VM and one dedicated 400 Gb/s CX7
  InfiniBand connection per GPU across the scale set. `devices[i]`
  groups the two resources without assigning PCI addresses. The
  [Azure-inspired design](../azure-ai-inspired/README.md) exercises a
  separate Ethernet scenario.

With no external pins, compute reach is unassessed. The cloud limits,
throughput and vCPU counts in the table provide context. Capacity, core,
device and card counts are in the model. Runtime, free space, EFA
attachment, quotas and remote storage availability are unknown.

## Sources retrieved 2026-12-13

[EC2 accelerated instance specifications](https://docs.aws.amazon.com/ec2/latest/instancetypes/ac.html)
cover performance, network cards and instance store. The
[EC2 EFA configuration guide](https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/efa-acc-inst-types.html)
distinguishes card and device indices. Microsoft lists the
[ND-H100-v5 series](https://learn.microsoft.com/en-us/azure/virtual-machines/nd-h100-v5-series)
in the 2026-09-25 edition of the Azure VM size documentation.
