# Configured greenfield fill

This native source preserves the distinct `examples/customer-evals/gpu-generation-mix/nvl72_greenfield_fill.intent.yaml` scenario: two rows of four 48U compute racks, 18 one-U trays per rack, four declared GPUs per tray, nine NVLink switch trays per rack, one two-U cooling manifold and eight one-U power shelves per rack. Rack power is the source-configured 142kW aggregate; individual shelf wattage remains unknown despite its source label.

Four independent rails use four 800G OSFP-XD optical assemblies per computer, each with two MPO8 terminal faces. Exact source wiring uses 20 leaf and 12 spine switches, source-configured NVIDIA-SN5600 labels and 64 dual-face cages per switch. These are source configuration facts, not a newly researched vendor architecture. No CPU packages or switch ASIC counts are inferred. The 10,368 GPU-to-tray link incidences retain source one-meter intent while rate, electrical lanes and physical assemblies remain unknown. Passive panels explicitly preserve unknown ratings with transparent connectivity.

```sh
computwin validate examples/designs/nvl72-greenfield-fill/design.v --format json
computwin build examples/designs/nvl72-greenfield-fill/design.v -o /tmp/nvl72-greenfield-fill.graph
```

The HDL expresses layout fill, reusable full-pair incidence and tier striping. Its exact terminal specification and Tcl dimensions belong to the same authored configuration. A changed layout requires coherent terminal bindings and placement inputs; the independent source regression checks the original fill control. Qualification is in progress; this project is not yet claimed source-equivalent or fully gated.

## Measured resource budgets

`design.json` authors wall-clock `resource_budgets` because the defaults leave
less than the required 4x headroom on the canonical gate host (galatheus/epyc (linux x86-64, 96-CPU pod), 2026-10-18).
Each value is at least 4x the worst release (gate profile) need and 2x the
worst debug need; the resolver also caps elaboration at a quarter of the
remaining resolution time, so `resolution_seconds` is at least 4x
`elaboration_seconds`.

| Budget | Default | Measured need | Authored |
| --- | --- | --- | --- |
| `elaboration_seconds` | 300 | Yosys elaborate pass 59.6-60.1 s | 300 |
| `constraint_seconds` | 300 | Tcl child 0.85-0.92 s (profile-independent) | 300 |
| `resolution_seconds` | 300 | 83 s release, 186 s debug; 4x elaboration | 1000 |

Deterministic limits (instances, output bytes, Tcl commands/memory/output) keep
their defaults. A smaller budget still rejects as a resource limit.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `examples/designs/nvl72-greenfield-fill/specifications.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/nvl72-greenfield-fill/design.json` passes.
