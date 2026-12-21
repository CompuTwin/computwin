# Fill-in GPU node

Two generic compute placeholders, each with one NIC boundary. The original GPU template supplies no GPU chip inventory, memory capacity or NVLink membership; its name does not supply those facts.

The [shared modules](../../../libraries/devices/machine_templates.v) and
[configured specifications](../../../specifications/configured/machine-templates.json)
retain logical owners `Lab/FillIn/node0/accelerator` and `Lab/FillIn/node1/accelerator`. The adjacent
[manifest](design.json) declares those exact inputs and explicit Machine validation
scope. External ports may remain unattached; no external network or internal
wiring is invented.

The original `examples/templates/gpu-node.yaml` (removed in 9e4c0467; `git show 9e4c0467^:examples/templates/gpu-node.yaml` prints it) required a
4U rack display envelope and 1U slots. Those are explicitly placeholder geometry,
so the native model omits physical rack/tray ancestry, positions and device heights
while retaining the full logical paths in ordinary HDL scopes. The NIC keeps the
original expansion's `up` topology hint. Everything outside that envelope matches
the complete original expansion field by field. Physical dimensions,
capacities, OS IDs, distances and device ordinals remain unknown. Edit the reusable
specification and module with real configuration or sourced hardware evidence when
those facts become available.

From the repository root with the [pinned tools](../../../tools/verilog/README.md):

```bash
computwin validate examples/designs/fill-in-gpu-node/design.v
computwin build examples/designs/fill-in-gpu-node/design.v -o /tmp/racktwin-fill-in-gpu.graph
computwin inspect /tmp/racktwin-fill-in-gpu.graph
computwin view /tmp/racktwin-fill-in-gpu.graph --no-open
```

Expected inventory: two computers, no internal chip inventory, no racks and no cables. Saved-model reads
need no HDL source or elaborator. Validation and client inspection remain
`diagnostic_only`; configured membership is not OS discovery or measured performance.

## Source-envelope entrypoint

`source-envelope.json` is a second entrypoint in this project. It places the
same configured machine in the original's authored display envelope: the
`Lab` datacenter, a 4U rack at the origin and 1U tray and device slots
(`source-envelope.v`, `source-envelope.tcl` and
`source-envelope.specifications.json`). The original disclaims that
envelope as display geometry, so it is carried as configured source facts,
never as OEM or hardware facts. The default `design.v` entrypoint above is
unchanged and keeps height and placement unknown.

```sh
computwin validate examples/designs/fill-in-gpu-node/source-envelope.json
cargo test --locked -p fabric-engine --test integration_7 verilog_machine_envelope_sources::
```

The second command compares the complete expanded original with this entrypoint,
including the envelope.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`, `../../../libraries/devices/machine_templates.v`
- Library roots: none
- Specifications: `specifications/configured/machine-templates.json`
- Constraints: none
- Expected outcome: `computwin validate examples/designs/fill-in-gpu-node/design.json` passes.
