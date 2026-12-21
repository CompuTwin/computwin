# Named 200MW four-plane structure counterpart

Native entrypoint for the independently pinned `examples/hyperscale/ai_hyperscale_200mw_planar.structure.yaml` (removed in 9e4c0467; `git show 9e4c0467^:examples/hyperscale/ai_hyperscale_200mw_planar.structure.yaml` prints it).
The [intent counterpart](../hyperscale-200mw-planar/README.md) and this project share hardware
specifications and reusable HDL modules. Their manifests select separate plane
fact specifications: the intent declares logical plane ordinals, while this
structure leaves those ordinals unknown. Display names do not supply missing facts.

Use the local [manifest](design.json), [Verilog entrypoint](design.v) and
[constraints](constraints.tcl). From the repository root:

```sh
computwin validate examples/designs/hyperscale-200mw-planar-structure/design.v
computwin build examples/designs/hyperscale-200mw-planar-structure/design.v -o /tmp/hyperscale-200mw-planar-structure.graph
computwin inspect /tmp/hyperscale-200mw-planar-structure.graph
```

This is a configured comparison model, not newly verified manufacturer data.
Hardware population, wiring, optics, placement and geometry retain the exact
original's scope; unsupported or absent physical facts stay unknown. Reusable
modules and hardware specifications remain shared, while source-specific facts
are selected explicitly. The runtime entrypoint does not load the original YAML.

The independent source oracle checks both counterparts separately, including exact
hierarchy and known-versus-unknown plane ordinals:

```sh
cargo test --locked -p fabric-engine --test verilog_hyperscale_source -- --test-threads=1
```

RT-ARCH-178 records the observed mismatch and this repair. Source-parity execution
for the new counterpart and final exact-candidate `make test-k8s` are pending;
static discovery checks do not qualify runtime behavior.

The full named-200MW source cases are intentionally ignored by the default Rust
target because of their large population. Run that target with `--include-ignored`
on Kubernetes for complete source qualification; a default target pass is insufficient.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`, `../../../libraries/devices/hyperscale_200mw.v`, `../../../libraries/topologies/hyperscale_200mw_fabric.v`, `../../../libraries/topologies/rotating_tier.v`
- Library roots: none
- Specifications: `specifications/configured/hyperscale-200mw-planar.json`, `specifications/configured/hyperscale-200mw-planar-plane-structure.json`
- Constraints: `constraints.tcl`, authored per module with `current_block`: rack units in the rack modules, positions relative to the row and the hall (rack in row, row in hall), and the hall's plane reachability domains, named `DC/HALL:plane<P>` in the model (they were `plane<P>` before RT-ARCH-814 step 4b.3a)
- Expected outcome: `computwin validate examples/designs/hyperscale-200mw-planar-structure/design.json` passes.
