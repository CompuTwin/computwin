# Failure-analysis fabric

This project composes configured machines, installed optics, passive panels and
explicit cables using reusable Verilog modules. Hardware facts come from the
original authored example, not a vendor deployment. No chips or electrical lanes
are inferred from equipment names. Source display geometry is omitted; explicit
rack coordinates and source-derived bottom-up U placements are retained.

Eight computers have one400G NIC each. Four32-port leaves connect to two
32-port spines. Alternate spine paths do not make the single-homed computers
redundant. The source calls computers GPU nodes but supplies no chip inventory.

The entry point is `design.v`; `design.json` declares its libraries, specifications
and Tcl constraints. Full independent source comparisons and the source-free CLI workflow pass on
the recorded immutable candidate. The full final-candidate public gate has not run.

```sh
computwin validate examples/designs/failure-demo/design.v
computwin build examples/designs/failure-demo/design.v -o /tmp/failure-demo.graph
computwin inspect /tmp/failure-demo.graph
```

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `examples/designs/failure-demo/specifications.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/failure-demo/design.json` passes.
