# Designer-authored reusable shuffle parts

This configured example instantiates one fixed three-position shuffle panel twice
and one fixed MPO8-to-four-LC harness twice. Verilog controls instance placement
and external connections; immutable part specifications carry each manufactured
part's internal mapping and revision. These demonstrator parts have no asserted
vendor identity or vendor-qualified pinout.

The panel maps front positions `[0,1,2]` to back positions `[1,2,0]`. Two panels
in series therefore map `[0,1,2]` to `[2,0,1]`. Each harness maps common active
pairs `[0,1,2,3]` to LC branches `[1,2,0,3]`, using explicit strand positions.
Each instance reuses the same part definition with its own external connections.

For explicit structural Verilog wiring, use the adjacent `explicit.json`
manifest. `explicit.v` uses a parameterized `structural_shuffle` module and a
generate loop with constant-index net assignments. `TO0`, `TO1`, and `TO2`
select the destination position for each source position; the defaults express
`0 -> 1`, `1 -> 2`, `2 -> 0`. The second instance demonstrates named parameter
overrides. Changing that instance to `.TO0(2), .TO1(0), .TO2(1)` composes the
inverse and restores `0 -> 0`, `1 -> 1`, `2 -> 2`.

```sh
computwin build examples/designs/designer-shuffle/explicit.json -o /tmp/explicit-shuffle.graph
```

Both forms produce the same 19 endpoint pairs, checked against a hand-enumerated
oracle in the engine regression below. They describe different physical builds:
the explicit version connects each endpoint pair with one patch lead, using net
aliases to select its endpoints. Net assignments do not create physical panels,
connectors or cable segments. The manufactured version uses two fixed panels
and three patch leads per composed route. Their BOMs and segment counts therefore
differ; endpoint equivalence does not imply physical-model equivalence. Both
forms reuse the two immutable manufactured harnesses unchanged. To manufacture
or reuse a fixed shuffle panel or cable, use the part/specification path below;
parameterized net wiring does not redefine a manufactured part's internal map.
Run this variant through `explicit.json`, since direct `.v` entry points resolve
the directory's default `design.json` manifest.

Edit `mapping.json` for explicit permutations, or implement `mappings()` in
`mapping.py` for designer code. Run the offline generator from the repository
root with Python 3.10 or newer:

```sh
python3 scripts/generate_shuffle_parts.py --code examples/designs/designer-shuffle/mapping.py
python3 scripts/generate_shuffle_parts.py --code examples/designs/designer-shuffle/mapping.py --check
```

Omit `--code` to generate from the explicit JSON maps. Change the part identity
or revision when changing a manufactured mapping. Generation writes the reusable
Verilog declarations, configured specification and a consistency lock containing
input, generator and output hashes. `--check` reruns the selected code and rejects
stale bytes. Normal build and source-free reopening hash-check the lock and every
declared byte without executing Python. The lock records consistency, not proof
that arbitrary code executed faithfully.

The eight computers form one connected fabric through two harness leaves and
two side-local backbone switches. Six panel-end switches connect the backbone
sides only through the three composed panel paths; there is no direct bypass.
The model contains 10 switches, 19 logical connections and two manufactured
harness assemblies with 16 explicit strands in total.

The mixed panel/harness repair RT188
and connected-example repair RT190
pass independent review and focused qualification. All 71 affected tests pass;
the final CLI regression also verifies that a second disconnected rack fails
exactly the two global reachability error checks. Validation, build and inspection
after deleting all authoring sources pass. Validation remains diagnostic-only
and honestly warns that reach is unassessed for 17 authored cables. The final
repository-wide public gate remains pending.

Run the mapping regression with
`cargo test --locked -p fabric-engine --test integration_7 verilog_designer_shuffle:: -- --test-threads=1`
and the CLI journey with
`cargo test --locked -p fabric-cli --test integration_5 verilog_designer_shuffle:: -- --test-threads=1`.
With the pinned HDL toolchain, the CLI workflow is:

```sh
computwin validate examples/designs/designer-shuffle/design.v
computwin build examples/designs/designer-shuffle/design.v -o /tmp/designer-shuffle.graph
computwin inspect /tmp/designer-shuffle.graph
```

RT180
retains broader cable/polarity and cut-sheet lifecycle qualification. This
example does not supply arbitrary binary-cable pin mapping or extract
manufacturing maps from general Verilog logic.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`, `../../../libraries/devices/designer_shuffle_parts.v`, `../../../libraries/devices/designer_shuffle_support.v`
- Library roots: none
- Specifications: `specifications/configured/designer-shuffle-parts.json`, `specifications/configured/designer-shuffle-support.json`
- Constraints: none
- Expected outcome: `computwin validate examples/designs/designer-shuffle/design.json` passes.
