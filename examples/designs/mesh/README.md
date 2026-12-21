# Mesh fabric

Build a 3 × 2 mesh of six illustrative 16-port switches:

```sh
computwin build examples/designs/mesh/design.v -o /tmp/mesh.graph
```

The design uses `rt_mesh_links` from the shared
[topology library](../../../libraries/README.md). Each attachment is a complete
100G duplex LC link with explicit 2 m cable stock. Router index is `row*X+column`;
ports 0, 1, 2 and 3 are east, west, north and south. Other ports remain unused.

Boundary ports remain unused; there are seven cables. A dimension of one is
valid, and a 1 × 1 mesh has no cables. Both dimensions must be positive.

Change `X` and `Y` in the top-level parameters or the adjacent project manifest.
Physical port counts, rates and connectors come from the device specification;
these dimensions do not imply missing hardware facts.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/illustrative.json`
- Constraints: none
- Expected outcome: `computwin validate examples/designs/mesh/design.json` passes.
