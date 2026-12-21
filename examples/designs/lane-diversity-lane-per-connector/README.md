# Lane per connector

This configured design preserves the original 64 computers, sixteen network
planes, 48 switches and 36 panels. Each computer has sixteen independent 100G SFP
NICs, and each NIC owns one LC duplex face. NIC index `n` selects plane `n`; each
plane has two 64-port leaves and one 64-port spine.

Device specifications preserve exact face capacity, cage membership and authored
rack height. The two-level decimal panel order (NIC rank, then row-global computer
rank) and alternating leaf assignment reproduce the original cable schedule.
Tcl supplies the original rack positions, occupied U ranges and per-plane
reachability. Chip internals, vendor part numbers and endpoint geometry remain
unknown. The source describes configured hardware, not a vendor deployment.

```sh
computwin validate examples/designs/lane-diversity-lane-per-connector/design.v
computwin build examples/designs/lane-diversity-lane-per-connector/design.v -o /tmp/lane-per-connector.graph
computwin inspect /tmp/lane-per-connector.graph
```

Implementation and independent comparisons are present; runtime qualification is
pending.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/lane-diversity-lane-per-connector.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/lane-diversity-lane-per-connector/design.json` passes.
