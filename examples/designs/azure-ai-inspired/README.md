# Azure-inspired AI cluster

For a concrete service boundary, [Microsoft's ND H100 v5](https://learn.microsoft.com/en-us/azure/virtual-machines/nd-h100-v5-series)
pairs each of eight H100 GPUs with its own 400 Gb/s InfiniBand connection
for a 3.2 Tb/s VM total. Query [`nd_h100_v5`](../cloud-accelerator-nodes/README.md)
for that shape. Keep the Ethernet switching and 800G optics below
specific to this configured experiment. Microsoft guide dated 2026-09-25,
retrieved 2026-12-13.

Configured translation of the repository's non-authoritative inspired example:
72 compute racks, 576 eight-GPU computers, eight logical NVLink switch trays per
compute rack, four Ethernet planes, and installed 800G OSFP-XD/MPO12 optics.
This is not a specification of an actual Azure deployment or vendor product.

The default project uses shared generated topology/device modules. Set
`COMPUTE_RACKS` in `design.json` to specialize the rack population within the
configured 72-rack hall. Tcl declares rack elevation, placement and per-plane
reachability. The source's physical isolation policy is `none`.

```sh
computwin validate examples/designs/azure-ai-inspired/design.v
computwin build examples/designs/azure-ai-inspired/design.v -o /tmp/azure-ai.graph
computwin inspect /tmp/azure-ai.graph
```

NVLink incidences retain the configured 300mm physical intent while mechanical
realization, link rate, ASIC internals and GPU memory stay unknown. Generic
legacy display geometry is not hardware evidence; native device dimensions and
cable reach stay unknown. Installed spare switch optics remain in inventory.

Implementation is awaiting full original-model comparison and source-free CLI
validation.

## Measured resource budgets

`design.json` authors wall-clock `resource_budgets` because the defaults leave
less than the required 4x headroom on the canonical gate host (galatheus/epyc (linux x86-64, 96-CPU pod), 2026-10-18).
Each value is at least 4x the worst release (gate profile) need and 2x the
worst debug need; the resolver also caps elaboration at a quarter of the
remaining resolution time.

| Budget | Default | Measured need | Authored |
| --- | --- | --- | --- |
| `elaboration_seconds` | 300 | Yosys elaborate pass 11.6-19.7 s | 300 |
| `constraint_seconds` | 300 | Tcl child 1.83-1.94 s (profile-independent) | 300 |
| `resolution_seconds` | 300 | 108 s release, 614 s debug | 1300 |

Deterministic limits (instances, output bytes, Tcl commands/memory/output) keep
their defaults. A smaller budget still rejects as a resource limit.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Include roots: `libraries/topologies/`
- Specifications: `specifications/configured/azure-ai-inspired.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/azure-ai-inspired/design.json` passes.
