# Procurement fabric

This project composes configured machines, installed optics, passive panels and
explicit cables using reusable Verilog modules. Hardware facts come from the
original authored example, not a vendor deployment. No chips or electrical lanes
are inferred from equipment names. Source display geometry is omitted; explicit
rack coordinates and source-derived bottom-up U placements are retained.

Sixteen computers have two100G NICs, one per isolated plane. Eight48-port
leaves and four64-port spines preserve the configured source topology. Catalog
optic keys are not purchase identities: the source supplies no part numbers,
so pricing remains unknown.

The entry point is `design.v`; `design.json` declares its libraries, specifications
and Tcl constraints. Full independent source comparisons and the source-free CLI workflow pass on
the recorded immutable candidate. The full final-candidate public gate has not run.

```sh
computwin validate examples/designs/procurement-fabric/design.v
computwin build examples/designs/procurement-fabric/design.v -o /tmp/procurement-fabric.graph
computwin inspect /tmp/procurement-fabric.graph
```

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `examples/designs/procurement-fabric/specifications.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/procurement-fabric/design.json` passes.
