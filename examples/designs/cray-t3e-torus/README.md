# Cray T3E processing-element torus

A compact 4 × 4 × 4 partition of the Cray T3E network.
Each site has a DEC 21164 processor, memory of unspecified size, a local
processor interface and a router with ±X, ±Y and ±Z links. There are
64 local injections and 192 bidirectional neighbor relationships.
The full [configured showcase](../showcase-cray-t3e/README.md) orders the
long axis differently.

```sh
g=/tmp/t3e.graph
computwin build examples/designs/cray-t3e-torus/design.v -o "$g"
computwin target brief "$g" --json
computwin reach "$g" 'pe[0]/node/local' 'pe[3]/node/local'
computwin reach "$g" 'pe[0]/node/local' 'pe[42]/node/local'
```

`pe[x + X*(y + Y*z)]` uses X-fastest order. The first query wraps one
step in −X. The second visits (2,2,2) in six neighbor steps. They have
seven and 22 [graph edges](../../showcase/README.md#reading-a-logical-path).
For other sizes sum `min(|Δ|, extent−|Δ|)` over the three axes.

The [periodic stencil comparison](../../showcase/README.md#map-a-periodic-stencil)
reconstructs this numbering from the fabric. It shows why the same rank
order can be inefficient on a different 4 × 4 × 4 machine.

## The 2,048-processor torus

[design-population.json](design-population.json) selects the 8 × 32 × 8
arrangement in the Cray paper. The 2,048 local injections and 6,144
neighbor links give 8,192 logical connections. One row of eight
processors wraps in X. The Y stride is eight processors and the Z stride
is 256. Use the cluster for this size.

```sh
d=examples/designs/cray-t3e-torus/design-population.json
g=/tmp/t3e-full.graph
computwin build "$d" -o "$g"
computwin validate "$g" --sources "$d" --format json
computwin target brief "$g" --json
computwin reach "$g" 'pe[0]/node/local' 'pe[1156]/node/local'
```

Processor 1,156 is at (4,16,4), exactly opposite the origin. Its distance
is 24 neighbor steps. The [domain limit](constraints-2048.tcl) includes
local injections and forwarding, giving `3 × (4+16+4) + 4 = 76` graph
edges. Swapping the Y and Z extents would keep the diameter but change
which ranks are immediate neighbors.

Here every axis is tied at half its length. Either direction is shortest
on each axis, and the 24 steps can interleave. This gives
`2³ × 24! / (4! × 16! × 4!) = 411,863,760` shortest router sequences
in the graph. Check for four X steps, sixteen Y steps and four Z steps.
An actual routing policy can restrict which sequences are legal.

The paper describes a 375 MHz signaling clock and roughly 500 MB/s of
payload per link, adaptive routing and virtual channels. A particular
shortest witness does not predict that routing algorithm, channel choice,
barrier scheduling or congestion. The lower-bandwidth I/O interface and
fault bypasses are omitted.

Source retrieved 2026-12-13 from Steven Scott and Gregory Thorson, Cray
Research, [The Cray T3E Network, Hot Interconnects IV, 1996](https://courses.grainger.illinois.edu/cs533/sp2025/reading_list/t3e.pdf),
figures 1–2 and the physical network description.
