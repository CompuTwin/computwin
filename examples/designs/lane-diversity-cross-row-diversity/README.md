# Cross-row lane diversity

This configured design preserves the original 128 computers in two rows, eight
network planes, 48 switches and 40 panels. Each computer has eight independent
200G QSFP-DD NICs, and each NIC owns one MPO8 face. NIC index `n` selects plane
`n`; each row has two 64-port leaves per plane, and each plane has two 64-port
spines that stripe all four row leaves round-robin over 24 m uplinks.

It reuses the one-face lane library of the lane-per-connector design with
`PRODUCT=1`, `NICS=8`, `ROWS=2` and `SPINES=2`. Device specifications preserve exact
face capacity, cage membership and authored rack height. Tcl supplies the original
rack positions, occupied U ranges and per-plane reachability. Chip internals,
vendor part numbers and endpoint geometry remain unknown. The source describes
configured hardware, not a vendor deployment.

```sh
computwin validate examples/designs/lane-diversity-cross-row-diversity/design.v
computwin build examples/designs/lane-diversity-cross-row-diversity/design.v -o /tmp/lane-cross-row.graph
computwin inspect /tmp/lane-cross-row.graph
```

Implementation and independent comparisons are present; runtime qualification is
pending.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/lane-diversity-cross-row-diversity.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/lane-diversity-cross-row-diversity/design.json` passes.
