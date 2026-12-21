# Meta Prometheus, two buildings and a regional link

Compare a pair of 72-GPU domains with the same nominal network bandwidth
and different physical NIC counts. Then move just the inter-building fibers
between two backend aggregation (BAG) topologies. This reduced experiment
uses three compute racks, 20 switches and 408 cables. The two buildings,
one generation per building and all port assignments are design choices.

```sh
g=/tmp/bag.graph
computwin build examples/designs/meta-prometheus-bag/design.v -o "$g"
computwin target brief "$g" --json
computwin reach "$g" 'study/west/aggregation[0]/sw/remote_side1' \
    'study/east/aggregation[1]/sw/remote_side0'
computwin reach "$g" 'study/west/catalina/first/modules[0]/node/p0' \
    'study/east/clemente/single/modules[35]/node/p1'
computwin trace "$g" --verbose --fail-cable 'study/local_bag[0]/paths[0]/regional' \
    --from 'study/west/catalina/first/modules[0]/node/p0' \
    --to 'study/east/clemente/single/modules[35]/node/p1'
PYTHONPATH=python/computwin_topology/src python3 examples/showcase/node_resources.py \
    "$g" 'study/west/catalina/first/modules[0]/node' 'study/east/clemente/single/modules[35]/node'
```

## Compute and workload boundaries

| Quantity | West, Catalina with Ariel | East, Clemente |
| --- | ---: | ---: |
| Compute racks | 2 | 1 |
| Grace CPUs | 72 | 36 |
| GPU packages | 72 Blackwell | 72 Blackwell Ultra |
| HBM3e per package | 192 GB | 288 GB |
| Network interfaces | 144 × ConnectX-7 at 400 Gb/s | 72 × ConnectX-8 at 800 Gb/s |
| Aggregate injection | 57.6 Tb/s | 57.6 Tb/s |
| Planning load | 2 × 60 kW | 135 kW |

[Meta's October 2026 description of Prometheus](https://engineering.fb.com/2026/10/19/data-center-engineering/inside-prometheus-meta-gigawatt-scale-supercluster/)
gives these ratios, per-GPU memory and approximate domain power. The
Catalina article lists 13.4 TB overall. Multiplying 72 by 192 GB gives
13.824 decimal TB. The example uses the individual capacity without a
second, conflicting system total. The compute budget rounds the published
estimates to 255 kW with zero headroom. The 60 kW split is assumed.
It excludes network and facility power.

Each `node` groups one CPU with its share of GPUs and two network
interfaces. This yields 72 + 36 modeled computers. The grouping does
not establish an operating-system boundary, host packing, PCIe attachment
or NVLink wiring. In particular, a 144-GPU inventory does not imply a
144-rank job. Meta describes a training policy of 64 active GPUs and
eight local spares per NVL72 domain plus additional reserve racks.
The job policy and the live spare list are outside this model.

## Switch the regional topology

In each building the endpoint cables stripe over four leaves. Each leaf
offers 14.4 Tb/s down and 18 × 800 Gb/s up, with nine links to each
of two spines. Each spine has 36 downlinks and eight uplinks, two to each
of four BAG switches. The building offers **4.5∶1** from the fabric to
BAG. Each BAG has four links toward the spines and four outward. The
inter-building cut is 16 × 800 Gb/s or 12.8 Tb/s in each direction.

| `SPREAD` in [design.json](design.json) | West BAG `p` port `k` reaches | First query | Second query |
| --- | --- | ---: | ---: |
| 1, default | East BAG `k` port `p` | 1 edge | 19 edges |
| 0, planar | East BAG `p` port `k` | 9 edges | 19 edges |

Build the other variant into a fresh graph. For the first query, check
the far endpoint of `study/local_bag[0]/paths[1]/regional`. With planar
wiring a shortest unconstrained witness must also cross a spine to reach
the adjacent BAG. For the second query, count seven physical cables
and twelve internal hops through six forwarding switches. The `backend`
domain covers all 216 ports in both variants. A forwarding witness
establishes connectivity. It does not prove a production routing policy,
delivered bandwidth, bounded congestion or independence under failure.

On the default build, inspect `witness[9].owner` in the second reach
result. The path uses `study/local_bag[0]/paths[0]/regional`. The trace
excludes that cable for one query. It still takes 19 edges, now entering
East BAG 1 via `study/local_bag[0]/paths[1]/regional`. Repeat the reach
query to check that the saved graph still uses the original cable.

[Meta's February 2026 BAG design](https://engineering.fb.com/2026/02/09/data-center-engineering/building-prometheus-how-backend-aggregation-enables-gigawatt-scale-ai-clusters/)
describes both permutations and a typical 4.5∶1 oversubscription. Its
illustrated NSF case uses 4.98∶1. Meta reports building fabrics up to
20,736 GPUs and regional paths from 2 to over 100 km. This model omits
the wider hub-and-spoke deployment, switch chassis internals, buffering
and control software. Compare the earlier [DSF sketch](../meta-dsf-inspired/README.md).

The 18 km separation, 20 km regional stocks, 15 m drops, 5 m switch leads
and dual-fiber LC terminations are configured. Meta discusses short-reach
2 × 400G FR4 and long-distance 800G-ZR optics. No particular optical
system or path budget is asserted. Cable reach remains unassessed.
Switch coordinates are schematic.

Both Meta articles were retrieved 2026-12-13.
