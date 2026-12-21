# Torus fabric

Build a 3 × 2 torus of six illustrative 16-port switches:

```sh
computwin build examples/designs/torus/design.v -o /tmp/torus.graph
```

The design uses `rt_torus_links` from the shared
[topology library](../../../libraries/README.md). Each attachment is a complete
100G duplex LC link with explicit 2 m cable stock. Router index is `row*X+column`;
ports 0, 1, 2 and 3 are east, west, north and south. Other ports remain unused.

The two-row dimension deliberately has two distinct cables between each vertical
neighbor pair, one for each direction on separate physical ports. Both dimensions
must be at least two. This example has twelve cables, including wraparound links.

Change `X` and `Y` in the top-level parameters or the adjacent project manifest.
Physical port counts, rates and connectors come from the device specification;
these dimensions do not imply missing hardware facts.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/illustrative.json`
- Constraints: none
- Expected outcome: `computwin validate examples/designs/torus/design.json` passes.
