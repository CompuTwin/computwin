# Three-tier Clos fabric

Build a folded Clos with three populated pods of radix four:

```sh
computwin build examples/designs/clos/design.v -o /tmp/clos.graph
```

Each pod contains two edge and two aggregation switches. Four core switches
connect the pods: sixteen devices and twenty-four cables in total. The twelve
edge-to-aggregation cables are 2 m; twelve aggregation-to-core cables are 8 m.
All attachments use the explicitly specified 100G duplex LC profile.

`rt_clos_links` supplies device-independent wiring. The [library interface](../../../libraries/README.md)
documents its four flattened attachment vectors. This example maps downlinks to
physical ports starting at 0 and uplinks to ports starting at 8. Change `K` and
`PODS` in the top-level parameters or adjacent manifest; `K` must be even and
`1 <= PODS <= K`. This wrapper has eight ports per bank, so its maximum `K` is 16.
For larger products, author a wrapper with the correct device pinout.

Edge host-facing ports are available for caller-authored computers and cables;
this example only populates the fabric tiers. No endpoint counts or workloads
are inferred from spare switch capacity.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/illustrative.json`
- Constraints: none
- Expected outcome: `computwin validate examples/designs/clos/design.json` passes.
