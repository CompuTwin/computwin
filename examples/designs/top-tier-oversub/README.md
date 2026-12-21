# Top-tier ratio source counterpart

This native model preserves the complete physical output of `examples/customer-evals/validation_failures/top_tier_oversub.intent.yaml`: 16 computers, 6 switches, 10 racks, 8 passive panels, 208 installed 100G QSFP-DD optics and 64 physical fiber segments. The configured source supplies these facts; they are not claims about a vendor product. Electrical lane mapping, device power, passive panel rate limits and unprovided product part numbers remain unknown. The panels explicitly declare transparent signal continuity, so known link operating modes pass through without inventing a panel electronic rate.

The original `spine.oversub: 2.0` is deliberately preserved here as provenance. The legacy `intent.top_tier_oversub` and `verify.OversubRatio` source-review warnings describe an ignored field on a tier with no uplinks. Removing only that field yields identical complete materialized output. Native HDL expresses that actual wiring; it does not manufacture a hard bandwidth constraint or a synthetic stderr warning. The old filename does not establish a rejected topology.

Original and ratio-removed builds both succeed diagnostically and lack a resolved-design certificate because the source does not declare `fabric.planes` for the checked slice. Native validation likewise remains diagnostic evidence. Cable reach warnings may remain where geometry is not modeled.

Rack locations and bottom-up U positions derive from the original templates and their top-down elevation convention. The engine regression independently checks all physical endpoints, optic ownership, roles, hierarchy and placements, including mutation controls. Source-free CLI validation uses the persisted model after copied authoring files are removed.

Run `computwin validate examples/designs/top-tier-oversub/design.v` or build with `-o /tmp/top-tier-oversub.graph`.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `examples/designs/top-tier-oversub/specifications.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/top-tier-oversub/design.json` passes.
