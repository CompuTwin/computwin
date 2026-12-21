# Single-trunk lane-diversity fabric

The complete configured source has 64 two-U computers in 4 compute racks, 4 leaves,
2 spines and 8 patch panels. Each computer has one installed 1600G OSFP-XD optic
with one MPO32 face. This is configured hardware, not a vendor product claim.
A single physical cable failure removes the complete computer attachment.

Reusable modules generate rack populations from `COMPUTE_RACKS` (1 through 4).
Tcl preserves rack coordinates, source elevations and fabric reachability.
Chip inventory, product identity and endpoint world geometry remain unknown.

```sh
computwin validate examples/designs/lane-diversity-single-trunk/design.v
computwin build examples/designs/lane-diversity-single-trunk/design.v -o /tmp/lane-single.graph
computwin inspect /tmp/lane-single.graph
```

The complete default passes the focused original comparison, including exact
endpoints, cables, optics and placement. Independent 1/2/3-rack variants and the
source-free CLI build/reopen/export workflow also pass focused tests. The final
public validation gate has not run.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/lane-diversity-single-trunk.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/lane-diversity-single-trunk/design.json` passes.
