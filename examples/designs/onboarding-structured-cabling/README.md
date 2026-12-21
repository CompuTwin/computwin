# Structured cabling onboarding

This native project preserves the configured population and physical paths of
`examples/getting-started/03-structured-cabling.intent.yaml` (removed in 9e4c0467; `git show 9e4c0467^:examples/getting-started/03-structured-cabling.intent.yaml` prints it).
It uses reusable [panel rack modules](../../../libraries/devices/onboarding_panels.v),
[configured panel specifications](../../../specifications/configured/onboarding-panels.json)
and the identical configured computers, switches and installed optics from
[onboarding devices](../../../libraries/devices/onboarding.v).

```sh
computwin validate examples/designs/onboarding-structured-cabling/design.v --format json
computwin build examples/designs/onboarding-structured-cabling/design.v -o /tmp/onboarding-panels.graph
computwin inspect /tmp/onboarding-panels.graph
```

The default two rows contain 16 four-NIC computers, eight leaves, four spines,
16 racks, 12 passive panels and 448 explicitly installed configured optics.
Four independent 400G planes have 128 logical connections carried by 256
physical cables: 64 one-meter computer patches, 64 fourteen-meter trunks,
64 one-meter leaf patches and 64 eighteen-meter direct leaf-to-spine links.
Panel positions retain exact front/back identity and straight-through
whole-connector continuity. The configured panel row layout is 24 positions
per 1U; compute panels have 16 positions and leaf panels have eight.

`ROWS` in the adjacent manifest accepts one or two complete rows. One row has
eight computers, four leaves, four spines, ten racks, six panels and 128 physical
cables. The wrapper rejects other row counts rather than silently exceeding the
original hall boundary. Tcl retains exact rack origins, rack units and explicit
reachability/isolation domains.

The original dot paths have an explicit HDL identity map: `ROW_n` becomes
`rows[n]/row`, `RACK_n` becomes `racks[n]/rack`, each plane becomes
`planes[n]/plane`, and `pp1` becomes `panel`. Panel front/back endpoints become
`fN`/`bN`; physical cable IDs are authored instance paths. The independent test
compares every physical endpoint pair, length, medium and connector type, plus
all facility and panel ownership relationships, rather than equating generated
cable names.

Configured optic catalog keys remain opaque identities; they do not establish
vendor part numbers. Old resolver defaults for device/panel depth, connector
XYZ and device XYZ are omitted. Authored rack origins and U placements remain
facts. Chip inventory is unknown. These configured specifications do not claim
vendor hardware qualification or checked source refinement.


## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`
- Specifications: `specifications/configured/onboarding.json`, `specifications/configured/onboarding-panels.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/onboarding-structured-cabling/design.json` passes.
