# Fugaku with all six Tofu D axes

The [larger showcase](../showcase-fugaku/README.md) represents just the
24 × 23 × 24 outer coordinates. This example opens each coordinate into
a 2 × 3 × 2 group of 12 A64FX nodes. Its outer block is 2 × 2 × 4 so that
the complete six-dimensional graph stays small enough for interactive use.

```sh
g=/tmp/fugaku.graph
computwin build examples/designs/fugaku-tofu/design.v -o "$g"
computwin target brief "$g" --json
computwin reach "$g" 'sites[0]/node/local' 'sites[64]/node/local'
computwin reach "$g" 'sites[0]/node/local' 'sites[187]/node/local'
PYTHONPATH=python/computwin_topology/src python3 examples/showcase/node_resources.py \
    "$g" 'sites[0]/node'
```

The index is `x + X*(y + Y*(z + Z*(a + 2*(b + 3*c))))`. X, Y and Z
wrap here. A and C are open pairs with one port each. B is a ring of
three. Thus every router uses ten ports. The two opposite directions
of a wrapped extent-two axis use distinct links to the same neighbor.
There are 960 bidirectional steps and 192 [local injections](../../showcase/README.md#reading-a-logical-path).
Site 64 is one B wrap away from 0. Site 187 is seven steps away
in (1,1,2,1,2,1), yielding 25 graph edges.

Each site has 48 application cores, two separately counted assistant
cores, 32 GiB HBM2 and six Tofu network interfaces (TNIs). The block
therefore has 9,216 application cores, 384 assistant cores, 6 TiB HBM2
and 1,152 TNIs. RIKEN reports 1,024 GB/s aggregate memory bandwidth
and two 28 Gbit/s lanes per Tofu D port. Six TNIs rated at 6.8 GB/s
each give 40.8 GB/s of injection per node. The model leaves achieved
bandwidth, rank-to-TNI mapping and virtual 3D rank mapping open.

In the Python result, pair `cpu/cmg[2]/cpus` with `cpu/cmg[2]/hbm`
by their common NUMA domain `d2`. Each of the four core memory groups
has 12 application cores, an 8 MiB 16-way L2 and 8 GiB of HBM2.
Splitting work unevenly can exhaust one local pool even if it fits in
32 GiB across the node. Count the 48 cores at the package. The two
assistants follow RIKEN's compute-node specification. They are kept
separate from the groups because the general A64FX diagram shows an
assistant per group and the site table gives only the total in use.

## From the block to the machine

The outer count of 13,248 times 12 gives 158,976 nodes. Independently,
a CPU memory unit holds two nodes, eight units make a 16-node bunch
of blades, three bunches make a 48-node shelf and eight shelves make
a 384-node rack. RIKEN counts 396 such racks and 36 half racks of 192.
Its Tofu inventory lists 97,632 optical and 119,232 electrical cables.
Those totals use physical assemblies, while this model counts logical
steps. A real job partition need not close all three outer dimensions.
If changing X, Y or Z for a closed partition, set the hop bound to
`3 × (floor(X/2) + floor(Y/2) + floor(Z/2) + 3) + 4` and run large
builds only on the cluster.

## Sources retrieved 2026-12-13

- [RIKEN R-CCS, About Fugaku](https://www.r-ccs.riken.jp/en/fugaku/about/) for A64FX, rack population, cables and port rates.
- [Fujitsu, ICEP 2022, slide 16](https://www.fujitsu.com/global/imagesgig5/icep2022_ajima.pdf#page=16) for the local cores, shared cache and memory per CMG.
- [RIKEN system report, table 1.2](https://www.r-ccs.riken.jp/assets/uploads/2022/03/fs2020-report-e.pdf) for the machine dimensions.
- [Fujitsu, The Tofu Interconnect D for Supercomputer Fugaku, ExaComm 2019](https://www.fujitsu.com/global/imagesgig5/the-tofu-interconnect-d-for-supercomputer-fugaku.pdf) and [Fujitsu J2UL-2482-02ENZ0](https://software.fujitsu.com/jp/manual/manualfiles/m210007/j2ul2482/02enz003/j2ul-2482-02enz0.pdf) for axis semantics and interfaces.
