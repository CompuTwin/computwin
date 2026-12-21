# Configured A100 gpu-target

This is the complete original `examples/customer-evals/gpu-generation-mix/a100_brownfield_gpu_target.intent.yaml` (SHA256 `63d76bcbb3d3e764f784f93bcb2365486430f195fc6a78396cf97f4e351996f2`), independently expanded in the source oracle. The authored sizing input produces 8 compute racks, 32 configured six-U computers and 256 declared GPUs. Each computer has eight 200G QSFP56 NICs; GPU capacity, internal lane rates and individual equipment power remain unknown. A100-SXM4 is a source label, not independent vendor certification.

The source uses eight physically isolated rails. Each rail has 1 64-port leaves, each with 32 active downlinks and 32 active uplinks starting at port 32, plus one 64-port spine. Installed unused optics remain present. Passive panels are explicitly transparent with unknown electronic ratings; compute panels remain 2U and leaf panels are 2U. All original physical Ethernet segments and exact GPU/NVSwitch logical incidences retain their source lengths and ownership.

Sizing is computed from the configured source constants in HDL. The power strategy uses 360 kW divided by 30 kW aggregate compute-rack consumption; this excludes unknown network-equipment consumption and is not a whole-hall electrical assessment. The GPU strategy uses 256 GPUs divided by 32 GPUs per compute rack. Bindings and physical assembly are specific to these complete original configurations; changing a target requires matching bindings, placement and capacity qualification rather than silently accepting a different machine.

Validate: `computwin validate examples/designs/a100-brownfield-gpu-target/design.v`. Build: `computwin build examples/designs/a100-brownfield-gpu-target/design.v -o /tmp/a100-gpu-target.graph`. The source-free saved model remains diagnostic-only; full source and final public qualification are pending.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `examples/designs/a100-brownfield-gpu-target/specifications.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/a100-brownfield-gpu-target/design.json` passes.
