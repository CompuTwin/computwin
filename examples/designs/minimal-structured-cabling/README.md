# Minimal structured cabling

Native counterpart of the pinned original
`examples/customer-evals/minimal_structured_cabling/small_fabric.intent.yaml` (removed in 9e4c0467; `git show 9e4c0467^:examples/customer-evals/minimal_structured_cabling/small_fabric.intent.yaml` prints it),
using conventional modules in
[reusable modules](../../../libraries/devices/minimal_structured_cabling.v)
and explicit configured facts in
[configured specifications](../../../specifications/configured/minimal-structured-cabling.json).

```sh
computwin validate examples/designs/minimal-structured-cabling/design.v
computwin build examples/designs/minimal-structured-cabling/design.v -o /tmp/minimal-structured.graph
computwin design examples/designs/minimal-structured-cabling/design.v -w /tmp/minimal-structured-workspace
computwin render-artifacts -w /tmp/minimal-structured-workspace -o /tmp/minimal-structured-artifacts
```

The default has four one-U computers, two 32-port leaves, one 32-port spine,
five racks, four passive two-position panels, eight logical Ethernet links,
16 physical LC-duplex cables and 100 configured SFP optics. Every device port
retains its original 25G configured capacity, including unconnected switch ports.
`COMPUTE_RACKS=1` selects two computers; the default is two compute racks.
The supported population domain is explicitly bounded to one or two racks.
Both populations passed the independent engine oracle, and actual source-free
workspace/artifact workflows passed on the immutable combined candidate.
The final public and installed release gates remain pending.

The source's `sfp_25g_lc` is an opaque catalog identity, not a manufacturer part
number. Panels explicitly use transparent signal semantics and retain unknown rate,
lane count and generation; the 25G facts belong to configured cables and active
endpoints. There is no sourced panel product rating, lane layout, width, depth,
connector XYZ, CPU/GPU inventory,
memory capacity or power fact. Native panel geometry and equipment world
coordinates stay unknown. The old expansion's synthesized panel/device display
geometry is intentionally absent. Authored rack coordinates, one-U equipment,
42U rack capacity, row layout (48 positions per row, one U), and exact top-down
source elevations remain; elevations are converted to bottom-up occupied U.

The explicit identity map keeps `DC/HALL`, maps `ROW_0` to `rows[0]/row`,
`RACK_i` to `racks[i]/rack`, `LEAF_RACK_i` to `leaves[i]/rack`, and
`SPINE_ROW/SPINE_RACK_0` to `spine_row/rack`. Source computers
`server_1u_s0_i` become `nodes[i]/node`; `pp1` becomes `panel` in compute racks and `panel_scope/panel` in leaf racks, with ordered
front/back terminals `fN` and `bN` replacing `pN.front` and `pN.back`.

Outputs carry diagnostic-only authority. The separate sixth onboarding
example's checked source-refinement workflow remains an explicit RT-ARCH-128
gap; this project does not substitute for that certificate chain.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`
- Specifications: `specifications/configured/minimal-structured-cabling.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/minimal-structured-cabling/design.json` passes.
