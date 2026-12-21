# IBM Blue Gene/L midplane

A 512-node midplane with all three torus axes closed. A node here means
one compute ASIC with **two** 700 MHz PowerPC 440 cores. One node card
contains 16 dual-ASIC compute cards. Sixteen node cards give 256 compute
cards, 512 ASICs, 1,024 processor cores and 256 GiB of configured DRAM.
The memory conversion treats IBM's 512 MB configuration as 512 MiB of
binary-addressed memory per ASIC. Other memory options existed.

```sh
g=/tmp/bgl.graph
computwin build examples/designs/blue-gene-l-midplane/design.v -o "$g"
computwin target brief "$g" --json
computwin reach "$g" 'boards[0]/cards[0]/chips[0]/node/local' \
    'boards[9]/cards[2]/chips[0]/node/local'
```

The configured ordering equates `32*board + 2*card + chip` to
`x + 8*y + 64*z`. It leaves the actual link-chip pinout and software rank
map open. The query runs from (0,0,0) to (4,4,4), the opposite site on
the 8 × 8 × 8 torus. The 12 neighbor steps give a 40-edge witness.
The saved inventory counts 1,536 bidirectional neighbor pairs plus 512
local [injection edges](../../showcase/README.md#reading-a-logical-path).
The [periodic stencil example](../../showcase/README.md#map-a-periodic-stencil)
can use this graph with one rank per ASIC. All 3,072 directed face
messages should connect immediate neighbors.

IBM's ASIC had six 1.4 Gbit/s torus ports. The collective tree, global
interrupts, service card, four link cards, variable I/O population and
Ethernet are outside the point-to-point graph. Choices between virtual-node
and coprocessor modes affect usable application cores. Neither choice
is a property of the physical processor count. The [full-scale sketch](../showcase-blue-gene-l/README.md)
covers the 32 × 32 × 64 topology with generic rack packing.

## Sources retrieved 2026-12-13

- [IBM RC24146, 2 January 2007, p. 5](https://dominoweb.draco.res.ibm.com/reports/rc24146.pdf#page=5) for card hierarchy, options and partition size.
- [IBM RC25151, 20 April 2011, p. 5](https://dominoweb.draco.res.ibm.com/reports/rc25151.pdf#page=5) for node-card and midplane populations.
- [IBM Research, The Blue Gene/L supercomputer](https://research.ibm.com/publications/the-blue-genel-supercomputer) for ASIC and network architecture. Its earlier memory configuration differs from the one selected here.
