# Fixed binary shuffled cable

Use this example to distinguish a manufactured position map from the
orientation of each installation. Trace both cables, then recover the
map from a verified manufacturing bundle.

This configured demonstrator uses one ordinary two-ended MPO8 fiber cable part,
`configured.binary-shuffle-part.v1`, revision `1`, twice. The fixed manufactured
map cycles ordered active pairs `[1, 2, 0, 3]`. `z_forward` attaches zeta to the
left switch; `a_reverse` attaches alpha to the left switch and therefore carries
the inverse. Neither instance overrides the part's immutable manufacturing map.
The support switches and endpoints keep the complete example connected.

The eight authored position pairs are `0→1, 1→2, 2→0, 3→3, 4→5, 5→6, 6→4, 7→7`.
This first supported profile uses the existing MPO8 ordered pairs `(0,4)`, `(1,5)`,
`(2,6)`, `(3,7)`. Pair splitting, within-pair polarity swaps, partial population,
other connector profiles and binary maps combined with multi-ended assembly
maps are rejected. Vendor identity and electrical lane pinout remain unknown;
this is an explicitly configured part, not a claim about a vendor product.

Run from the repository root with Python 3.10 or later:

```sh
# Explicit JSON mapping; changing fixed facts requires a new revision or id.
python3 scripts/generate_binary_shuffle_part.py
# Editable deterministic designer code in mapping.py:
python3 scripts/generate_binary_shuffle_part.py --code
python3 scripts/generate_binary_shuffle_part.py --code --check
```

Both modes emit the same canonical part specification and reusable HDL stub.
The committed lock selects code mode. Generation checks input, code and output
bytes, including the generator's own hash; it records consistency, not proof that
arbitrary code executed faithfully. The generated files are portable between
macOS authoring and Linux compilation. Normal build and source-free reopen
hash-check the lock and every declared byte without executing Python.

After installing the pinned HDL toolchain:

```sh
computwin validate examples/designs/binary-cable-shuffle/design.v
computwin build examples/designs/binary-cable-shuffle/design.v -o /tmp/binary-shuffle.graph
computwin inspect /tmp/binary-shuffle.graph
computwin validate /tmp/binary-shuffle.graph
computwin reach /tmp/binary-shuffle.graph left/l0 right/l1
computwin reach /tmp/binary-shuffle.graph left/m0 right/m2
```

Both witnesses have one edge. On `z_forward` the left switch uses the
`zeta` end and lanes 0 through 3 reach `right/l1`, `right/l2`, `right/l0`,
`right/l3`. On `a_reverse` the left switch uses `alpha` and its lanes reach
`right/m2`, `right/m0`, `right/m1`, `right/m3`. Inspect `witness[0].owner`
to distinguish the two placements.

## Recover the manufactured part

```sh
d=$(mktemp -d /tmp/binary-shuffle.XXXXXX)
computwin design /tmp/binary-shuffle.graph -w "$d/design.workspace"
computwin artifacts -w "$d/design.workspace" --cable-schedule --bom -o "$d/bundle"
computwin verify-artifacts --workspace "$d/design.workspace" "$d/bundle"
computwin import-manufacturing "$d/bundle" -w "$d/recovered.workspace"
computwin artifacts -w "$d/recovered.workspace" --cable-schedule --bom -o "$d/recovered"
cmp "$d/bundle/manufacturing.v1.json" "$d/recovered/manufacturing.v1.json"
cmp "$d/bundle/cable_schedule.csv" "$d/recovered/cable_schedule.csv"
```

The schedule has one row per physical cable. Read
`parts.binary_shuffle_part.binary_map.strands` in `manufacturing.v1.json`
for all eight ordered positions. Keep the entire bundle, including the
model, seal and manifest. CSV alone cannot reconstruct the pinout. This
export is for diagnostic review. To change the design, edit the sources
and regenerate it. For a field survey, gather the observation separately.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`, `../../../libraries/devices/binary_shuffle_part.v`, `../../../libraries/devices/binary_shuffle_support.v`
- Library roots: none
- Specifications: `specifications/configured/binary-shuffle-part.json`, `specifications/configured/binary-shuffle-support.json`
- Constraints: none
- Expected outcome: `computwin validate examples/designs/binary-cable-shuffle/design.json` passes.
