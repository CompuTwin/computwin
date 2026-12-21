# Switch-side MPO8 breakout

This configured design preserves the original 64 computers, two network planes,
four switches and six panels. Each computer has two independent 400G OSFP optics.
Each switch has 64 installed 800G OSFP-XD optics, each exposing two MPO8 faces.
Those faces remain separate physical cable ends within one installed optic.

`COMPUTE_RACKS` generates one through four 16-computer racks. Device specifications
preserve exact face capacity, ordered cage membership and authored rack height.
Tcl supplies the original rack positions, occupied U ranges and per-plane
reachability. Chip internals, vendor part numbers and endpoint geometry remain
unknown. The source describes configured hardware, not a vendor deployment.

```sh
computwin validate examples/designs/lane-diversity-breakout-2xmpo8/design.v
computwin build examples/designs/lane-diversity-breakout-2xmpo8/design.v -o /tmp/lane-breakout.graph
computwin inspect /tmp/lane-breakout.graph
```

Implementation and independent comparisons are present; runtime qualification is
pending.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/lane-diversity-breakout-2xmpo8.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/lane-diversity-breakout-2xmpo8/design.json` passes.
