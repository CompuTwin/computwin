# Ranked ToR device variant

This illustrative variant retains the baseline eight-server rack, chip topology,
NUMA assignments and 24 exact cable connections. A finite `TOR_PROFILE` domain
selects either the baseline 1U ToR specification or an explicitly authored 2U
specification with the same ports and one ASIC. The extra rack height is a
configured example fact, not a vendor product claim or inferred capability.

The populated `rt_tor32` module selects its `rt_spec` using a constant parameter
expression. Both choices retain `rack/tor_a_switch` and `rack/tor_b_switch` paths
and their `asic` children. The switches occupy U39 and U41 so either profile
fits the 42U rack. Server placement is unchanged.

`RT_ALLOWED_DEVICES` is hard specification membership on exact cell collections.
`RT_PREFERRED_DEVICE` ranks those identities in the written order; it requires
the same registered objective in `design.json`. Reversing that preference chooses
the other feasible profile. Moving ToR B to U40 makes the 2U choice infeasible;
the resolver selects the permitted 1U choice even when 2U is preferred. A fixed
`TOR_PROFILE` never becomes a free choice. Unknown specifications or required
height facts are diagnostics, not guessed replacements.

Run `computwin validate examples/designs/rack-to-chip-ranked/design.v`.
Resolution records every candidate and separate device assessments with the
exact device path, selected specification ID and preference rank. No physical
routing/reach qualification is implied: the baseline's missing route geometry
remains unassessed.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/illustrative.json`, `specifications/illustrative/rack-device-choices.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/rack-to-chip-ranked/design.json` passes.
