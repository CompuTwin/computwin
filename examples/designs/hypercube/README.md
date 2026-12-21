# Four-dimensional hypercube

Build sixteen illustrative 16-port routers and thirty-two cables:

```sh
computwin build examples/designs/hypercube/design.v -o /tmp/hypercube.graph
```

`rt_hypercube_links` uses ordinary nested generate loops. Router `n` connects
to `n XOR (1 << d)` on physical port `d` at both ends, with each pair instantiated
once. Every cable is an explicitly specified 2 m, 100G duplex LC fiber.

The shared [library interface](../../../libraries/README.md) accepts a physical
attachment bank from any compatible wrapper. Change the top-level `DIMENSIONS`
parameter or its manifest override. This wrapper selects a 16-port device and
requires one distinct port per dimension; unused ports remain available.
Frontend instance, memory and time limits still bound feasible model sizes.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/illustrative.json`
- Constraints: none
- Expected outcome: `computwin validate examples/designs/hypercube/design.json` passes.
