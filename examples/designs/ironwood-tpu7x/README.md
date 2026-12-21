# Google TPU7x Ironwood slice

One cube contains 16 hosts, 64 packages, 128 separately addressable
chiplets and 12 TiB of physical HBM. Each chiplet has one TensorCore,
two SparseCores and a private 96 GiB memory. A four-chip host can
therefore expose eight JAX devices. Allocation and runtime reservations
still determine visible devices and free memory.

```sh
g=/tmp/ironwood.graph
computwin build examples/designs/ironwood-tpu7x/design.v -o "$g"
computwin target brief "$g" --json
computwin reach "$g" 'hosts[0]/chips[0]/node/local' 'hosts[1]/chips[1]/node/local'
computwin reach "$g" 'hosts[0]/chips[0]/node/local' 'hosts[11]/chips[0]/node/local'
```

The first witness includes `edges[3]/wrap/step` from x=0 to x=3. The
second spans six neighbor steps from (0,0,0) to (2,2,2). The 22 graph
edges include the [logical adapters](../../showcase/README.md#reading-a-logical-path).
The fourth device coordinate, chiplet 0 or 1, selects a memory within
one of those endpoints. The intra-package die-to-die connection is
outside this inter-chip interconnect (ICI) graph.

Try [mapping a periodic stencil](../../showcase/README.md#map-a-periodic-stencil).
On the full cube, half the directed messages take multiple hops if ranks
are assigned in host order. The Python example recovers a one-hop mapping
from the saved links.

## Compare allocations

Change X, Y and Z together in [design.json](design.json). Each row below
is a supported build. A sub-cube loses the wraps even on its length-four
axes. The 32-chip mesh can therefore have a longer diameter than the cube.

| X × Y × Z | Hosts | Chips | Chiplets | Direct steps | Optical wraps | Diameter in steps |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 2 × 2 × 1 | 1 | 4 | 8 | 4 | 0 | 2 |
| 2 × 2 × 2 | 2 | 8 | 16 | 12 | 0 | 3 |
| 2 × 2 × 4 | 4 | 16 | 32 | 28 | 0 | 5 |
| 2 × 4 × 4 | 8 | 32 | 64 | 64 | 0 | 7 |
| 4 × 4 × 4 | 16 | 64 | 128 | 144 | 48 | 6 |

The model tiles hosts as 2 × 2 × 1 groups, X fastest. Host and chip
ordinals are a configured mapping. The direct connections represent
copper. A wrap represents a path via optical circuit switching, with no
claim about switch port IDs or number of intervening components.

Google lists 200 GB/s **bidirectional** per ICI link, six per chip,
7,380 GB/s HBM bandwidth and 100 Gb/s data-center network bandwidth per
chip. A `tpu7x-standard-4t` VM has 224 vCPUs and 960 GB RAM. Host PCIe,
DCN, VMEM, compilation and collective scheduling are outside the model.
A pod can extend to 144 cubes or 9,216 chips. This example stops at one
cube because the inter-cube network is a separate placement problem.

Source retrieved 2026-12-13 from [Google Cloud, TPU7x (Ironwood)](https://docs.cloud.google.com/tpu/docs/tpu7x),
the specifications, dual-chiplet architecture and topology sections.
