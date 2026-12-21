# Named rack elevation onboarding

This owned native project translates the configured
`examples/getting-started/04-rack-elevation.intent.yaml` (removed in 9e4c0467; `git show 9e4c0467^:examples/getting-started/04-rack-elevation.intent.yaml` prints it)
using reusable [rack modules](../../../libraries/devices/onboarding_elevation.v)
and [explicit specifications](../../../specifications/configured/onboarding-elevation.json).
Focused engine and source-free CLI checks pass; final public qualification remains pending.

```sh
computwin validate examples/designs/onboarding-rack-elevation/design.v --format json
computwin build examples/designs/onboarding-rack-elevation/design.v -o /tmp/onboarding-elevation.graph
computwin inspect /tmp/onboarding-elevation.graph
```

Two rows contain eight compute racks with four 1U computers each. Every computer
has four configured 400G Ethernet NICs and eight declared GPUs. Each named rack
places its computers at authored U1–U4, an NVSwitch tray at U5 and its 16-position
panel at U6. Four Ethernet planes use eight leaves and four spines, with 896
installed configured optics. `ROWS` accepts one or two complete rows.

Ethernet retains all 512 physical segments: 128 computer patches and 128 leaf
patches of 1m, 128 trunks of 16m and 128 direct uplinks of 24m. The 256 authored
GPU-to-NVSwitch incidences carry separate 1m physical intent. Their mechanical
realization is unknown, so they have no fabricated physical cable, connector,
removable-cable identity or BOM item. The original resolver's 256 generic NVLink
cables are an explicit semantic delta. The exact endpoint incidence remains.
The leaf-panel face order is explicitly preserved as p0, p1, p10–p15, p2–p9;
patches and rack exports carry this configured permutation. Compute rack 2 also
preserves peer-label order p10, p11, p8, p9 through its patch and trunk faces.

GPU capacity, NVLink rate/electrical lane count, NVSwitch ASIC population and
connector realization are unknown. GPU counts and configured device-level
forwarding are explicit source facts. Opaque optic catalog keys do not imply
vendor part numbers. Native NVLink logical indices occupy 4–11 after Ethernet
indices 0–3; their explicit identity map preserves the original bank-local
NVLink paths and GPU binding. Source-generated world XYZ/device depths are
omitted while authored rack origins and rack-unit placements remain.

Native model authority is `diagnostic_only`. Recorded source-free inspection and
validation pass; final public qualification remains pending. These results do
not promote the source to checked construction authority.

Source rack elevations use top-down slot numbering. Native rack placements
normalize those slots to bottom-up U using `rack_units + 2 - source_u - height_u`.
Exact rack ownership and component height are retained; no world coordinates
are inferred from the rack-unit placement.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`
- Specifications: `specifications/configured/onboarding.json`, `specifications/configured/onboarding-panels.json`, `specifications/configured/onboarding-elevation.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/onboarding-rack-elevation/design.json` passes.
