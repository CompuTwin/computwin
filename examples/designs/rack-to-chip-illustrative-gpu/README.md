# Illustrative GPU capacity and ordinal configuration

This separate rack-to-chip project demonstrates planning from explicitly authored
GPU facts. Its default eight computers include four GPU hosts, each with two GPUs:
40 GiB at configured CUDA ordinal 0 and 80 GiB at configured CUDA ordinal 1.
The other four computers explicitly have zero GPUs. These are illustrative
configuration values, not specifications for a vendor product or observed runtime
hardware. Host assignment remains unknown.

The original [rack-to-chip project](../rack-to-chip/README.md) retains its unknown
GPU capacities and ordinals. This variant uses separate module and specification
identities, preserves the physical instance paths and 24 cables, and reuses the
original placement constraints. The manifest declares all library, specification
and constraint inputs; copy those dependencies when moving the project.

After installing the [pinned HDL toolchain](../../../tools/verilog/README.md), run
from the repository root:

```sh
computwin validate examples/designs/rack-to-chip-illustrative-gpu/design.v
computwin build examples/designs/rack-to-chip-illustrative-gpu/design.v -o /tmp/illustrative-gpu.graph
computwin inspect /tmp/illustrative-gpu.graph
```

GPU capacity and identity bindings are declared in
[illustrative_gpu_components.v](../../../libraries/devices/illustrative_gpu_components.v)
and [the configured specification](../../../specifications/configured/illustrative-gpu-capacity.json).
Change authored inputs and build a fresh model to change those facts. A captured
model is evidence of the authored configuration; do not edit its output to supply
missing facts. A rack capture must include components to support per-GPU planning.
The [fill-in GPU project](../fill-in-gpu-node/README.md) remains the refusal example
when required GPU facts are unknown.

Engine, native capture/planning and final candidate qualification are in progress
under V1-012. Presence in this
catalog does not claim that those checks have passed.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/illustrative.json`, `specifications/configured/illustrative-gpu-capacity.json`
- Constraints: `../rack-to-chip/constraints.tcl`
- Expected outcome: `computwin validate examples/designs/rack-to-chip-illustrative-gpu/design.json` passes.
