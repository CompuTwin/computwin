# Facility evolution 05_segment_limited_split

Full original engine comparison, source-free persistence and the CLI journey
pass. Final public qualification is pending. This project is step04 plus the
original's three `max_bundle_kg_per_m: 1.00` segment limits with
`split_policy: auto`. The shared materializer splits each 8-cable leaf→spine
trunk into four sub-bundles, exactly as for the original. The measured trunk
override keeps its `trunk_override` mass source in every sub-bundle.

How bundle limits apply to unassigned routes is tracked in RT-ARCH-135. The
native and original projections share that semantics, so any correction applies
to both.

```sh
computwin validate examples/designs/facility-evolution-05_segment_limited_split/design.v
computwin build examples/designs/facility-evolution-05_segment_limited_split/design.v -o /tmp/facility-05_segment_limited_split.graph
```

No route is assigned. The DXF path is provenance only, and the source
room-height contradiction and out-of-bounds uplink geometry remain visible.
Connector coordinates and vendor model identities remain unknown.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/facility-evolution-05_segment_limited_split.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/facility-evolution-05_segment_limited_split/design.json` passes.
