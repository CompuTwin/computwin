# Connection Machine CM-2 router subcube

A CM-2 router serves **16 bit-serial data processors**. This example keeps
the low six bits of a full 12-bit router address and fixes the others.
CompuTwin exposes 64 sites, 64 routers, 1,024 processors and a connected
piece of the original Boolean cube. The [large showcase](../showcase-cm-2/README.md)
uses stand-in rack and cable hardware for a different comparison.

```sh
g=/tmp/cm2.graph
computwin build examples/designs/cm-2-subcube/design.v -o "$g"
computwin target brief "$g" --json
computwin reach "$g" 'chips[0]/node/local' 'chips[63]/node/local'
```

- For processor `p`, address the router at `p >> 4` and local slot `p & 15`.
  Processor 117 is `chips[7]/node/processors[5]/pe`.
- Dimension `k` connects router `i` to `i XOR (1 << k)`. A shortest path
  flips each differing bit once. The sample query crosses six cube edges.
  The witness has 22 graph edges including injection and forwarding.
- Set `DIMENSIONS` in [design.json](design.json) from 1 to 12. For `d`
  dimensions there are `2^d` sites and `d × 2^(d−1)` undirected adjacencies.
  The default has 192 adjacencies plus 64 local injections.

## All 65,536 processors

Run [design-population.json](design-population.json) on the
cluster for all twelve dimensions.
The 4,096 routers have 24,576 neighbor links. Counting the local
injections brings the total to 28,672. The population of
`cm2.data_processor.v1` in the brief is sixteen times the router count.

```sh
d=examples/designs/cm-2-subcube/design-population.json
g=/tmp/cm2-full.graph
computwin build "$d" -o "$g"
computwin validate "$g" --sources "$d" --format json
computwin target brief "$g" --json
computwin reach "$g" 'chips[0]/node/local' 'chips[4095]/node/local'
```

Processor 65,535 belongs to `chips[4095]/node` at `processors[15]/pe`.
Its router address differs in all twelve bits from router zero. Count
twelve neighbor steps or 40 graph edges. A shortest route can flip the
bits in any order, giving `12! = 479,001,600` shortest router sequences.
For example, one saved witness changed bits `0, 1, 10, 11, 2, 3, …, 9`.
Check that each bit changes once, since the order can vary. In a verbose
`computwin trace` the 14 cable segments include two injections. The
reported 14 mm is a consequence of the logical adapter specification.

The model selects the message router network. Virtual processors, front ends,
sequencers, floating-point units, local memory options, broadcast, scan and
nearest-neighbor grid behavior are outside this graph. The [shared logical
adapters](../../showcase/README.md#reading-a-logical-path) carry no physical
cabling or throughput claim.

Source retrieved 2026-12-13 from Thinking Machines, [Connection Machine
Model CM-2 Technical Summary, HA87-4, April 1987](https://bitsavers.org/pdf/thinkingMachines/CM2/HA87-4_Connection_Machine_Model_CM-2_Technical_Summary_Apr1987.pdf),
chapter 4, especially the router example on page 21.
