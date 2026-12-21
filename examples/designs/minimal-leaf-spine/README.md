# Minimal leaf/spine

Build eight single-port computers, two leaves and one spine:

```sh
computwin build examples/designs/minimal-leaf-spine/design.v -o /tmp/minimal-fabric.graph
```

`design.json` selects the real Verilog top, shared libraries, specifications and
`constraints.tcl`. The design explicitly composes eight 2 m server cables and
eight 8 m uplinks. Each leaf uses ports 0–3 for computers and ports 8–11 for the
spine; spine ports 0–3 belong to the first leaf and 4–7 to the second.

Change module parameters and connections in Verilog. Correct missing physical
facts in the selected specification. Tcl requirements bind exact physical ports;
they cannot override an immutable pin map. No workload sizes are estimated.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/illustrative.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/minimal-leaf-spine/design.json` passes.
