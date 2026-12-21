# DGX H100 SuperPOD structure counterpart

For published capacity and the UFM reservation see the
[H100 deployment comparison](../nvidia-dgx-h100-superpod/README.md).
For a system where an agent can follow a network port back to its GPU,
use the [B200 rail map](../nvidia-dgx-b200-superpod/README.md).

Native entrypoint for the independently pinned `examples/reference/nvidia/dgx-h100-superpod/dgx_superpod_h100.structure.yaml` (removed in 9e4c0467; `git show 9e4c0467^:examples/reference/nvidia/dgx-h100-superpod/dgx_superpod_h100.structure.yaml` prints it).
The [intent counterpart](../nvidia-dgx-h100-superpod/README.md) and this project share hardware
specifications and reusable HDL modules. Their manifests select separate plane
fact specifications: the intent declares logical plane ordinals, while this
structure leaves those ordinals unknown. Display names do not supply missing facts.

Use the local [manifest](design.json), [Verilog entrypoint](design.v) and
[constraints](constraints.tcl). From the repository root:

```sh
computwin validate examples/designs/nvidia-dgx-h100-superpod-structure/design.v
computwin build examples/designs/nvidia-dgx-h100-superpod-structure/design.v -o /tmp/nvidia-dgx-h100-superpod-structure.graph
computwin inspect /tmp/nvidia-dgx-h100-superpod-structure.graph
```

This is a configured comparison model, not newly verified manufacturer data.
Hardware population, wiring, optics, placement and geometry retain the exact
original's scope; unsupported or absent physical facts stay unknown. Reusable
modules and hardware specifications remain shared, while source-specific facts
are selected explicitly. The runtime entrypoint does not load the original YAML.

The independent source oracle checks both counterparts separately, including exact
hierarchy and known-versus-unknown plane ordinals:

```sh
cargo test --locked -p fabric-engine --test integration_5 verilog_nvidia_gb300_dgx_source:: -- --test-threads=1
```

RT-ARCH-178 records the observed mismatch and this repair. Source-parity execution
for the new counterpart and final exact-candidate `make test-k8s` are pending;
static discovery checks do not qualify runtime behavior.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`, `../../../libraries/devices/nvidia_dgx_superpod.v`, `../../../libraries/topologies/nvidia_dgx_superpod_fabric.v`
- Library roots: none
- Specifications: `specifications/configured/nvidia-dgx-h100-superpod.json`, `specifications/configured/nvidia-dgx-h100-superpod-plane-structure.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/nvidia-dgx-h100-superpod-structure/design.json` passes.
