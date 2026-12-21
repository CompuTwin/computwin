# AI training onboarding

This configured native translation of
`examples/getting-started/05-complex-ai-training.intent.yaml` (removed in 9e4c0467; `git show 9e4c0467^:examples/getting-started/05-complex-ai-training.intent.yaml` prints it)
uses [reusable modules](../../../libraries/devices/onboarding_ai.v) and
[typed specifications](../../../specifications/configured/onboarding-ai.json).
Final public and installed qualification remains pending.

```sh
computwin validate examples/designs/onboarding-ai-training/design.v --format json
computwin build examples/designs/onboarding-ai-training/design.v -o /tmp/onboarding-ai.graph
computwin inspect /tmp/onboarding-ai.graph
```

`GPU_BUDGET` defaults to 512. Each configured rack has eight computers with eight
GPUs each. Integer division selects complete racks: 256 selects four racks;
400 selects six racks and 384 GPUs, including partial rows; 512 selects eight.
The declared two-hall, two-row, two-rack facility rejects a population above eight
racks. At least two complete racks are required: a64–127 budget cannot cover
both compute halls and all four planes, matching the original rejection.
Budgets below one complete rack also fail. This is ordinary generated HDL,
without a guessed population or an invented power cap.

Configured 72kW rack consumption remains an explicit power fact with configured
basis in the persisted component bindings. Separate client-native rack power
projection is not claimed. Ethernet retains the original four-plane three-tier
incidence, physical panel paths and configured optics. Logical GPU-to-NVSwitch
incidence preserves one-meter physical intent, with unknown mechanical
realization and no invented removable cable/BOM. ASIC population, GPU capacity,
NVLink rate and electrical lane count remain unknown. Authored rack coordinates
and U placements are distinct from absent device and connector world geometry.

Output authority remains `diagnostic_only`; this example does not establish the
checked-source chain described by the separate original onboarding06.

Source rack elevations use top-down slot numbering. Native rack placements
normalize those slots to bottom-up U using `rack_units + 2 - source_u - height_u`.
Exact rack ownership and component height are retained; no world coordinates
are inferred from the rack-unit placement.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`
- Specifications: `specifications/configured/onboarding.json`, `specifications/configured/onboarding-panels.json`, `specifications/configured/onboarding-ai.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/onboarding-ai-training/design.json` passes.
