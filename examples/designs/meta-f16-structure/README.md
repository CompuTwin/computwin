# Meta F16 structure counterpart

The [2019 F16 publication](https://engineering.fb.com/2019/03/14/data-center-engineering/f16-minipack/)
places the 16 uplinks at rack scope. It cannot determine this fixture's
individual plane ordinals. For a worked example of why physical
permutation matters, compare the [two BAG layouts](../meta-prometheus-bag/README.md).
Source retrieved 2026-12-13.

Native entrypoint for the independently pinned `examples/inspired/meta_f16.structure.yaml` (removed in 9e4c0467; `git show 9e4c0467^:examples/inspired/meta_f16.structure.yaml` prints it).
The [intent counterpart](../meta-f16-inspired/README.md) and this project share hardware
specifications and reusable HDL modules. Their manifests select separate plane
fact specifications: the intent declares logical plane ordinals, while this
structure leaves those ordinals unknown. Display names do not supply missing facts.

Use the local [manifest](design.json), [Verilog entrypoint](design.v) and
[constraints](constraints.tcl). From the repository root:

```sh
computwin validate examples/designs/meta-f16-structure/design.v
computwin build examples/designs/meta-f16-structure/design.v -o /tmp/meta-f16-structure.graph
computwin inspect /tmp/meta-f16-structure.graph
```

This is a configured comparison model, not newly verified manufacturer data.
Hardware population, wiring, optics, placement and geometry retain the exact
original's scope; unsupported or absent physical facts stay unknown. Reusable
modules and hardware specifications remain shared, while source-specific facts
are selected explicitly. The runtime entrypoint does not load the original YAML.

The independent source oracle checks both counterparts separately, including exact
hierarchy and known-versus-unknown plane ordinals:

```sh
cargo test --locked -p fabric-engine --test integration_6 verilog_meta_f16:: -- --test-threads=1
```

RT-ARCH-178 records the observed mismatch and this repair. Source-parity execution
for the new counterpart and final exact-candidate `make test-k8s` are pending;
static discovery checks do not qualify runtime behavior.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/meta-f16-inspired.json`, `specifications/configured/meta-f16-inspired-plane-structure.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/meta-f16-structure/design.json` passes.
