# AI cluster128 onboarding

Native translation of `examples/getting-started/ai_cluster_128.intent.yaml` (removed in 9e4c0467; `git show 9e4c0467^:examples/getting-started/ai_cluster_128.intent.yaml` prints it),
using [reusable modules](../../../libraries/devices/onboarding_cluster.v) and
[configured specifications](../../../specifications/configured/onboarding-cluster.json).
Final public and installed
qualification remains pending.

```sh
computwin validate examples/designs/onboarding-ai-cluster-128/design.v --format json
computwin build examples/designs/onboarding-ai-cluster-128/design.v -o /tmp/onboarding-cluster.graph
computwin inspect /tmp/onboarding-cluster.graph
```

`ROWS=2` gives128 computers in16 compute racks. `ROWS=1` gives64 computers
in eight racks. Each computer has eight explicitly declared GPUs and four400G
NICs; each rack has one NVSwitch tray. Four isolated Ethernet planes retain
32-port leaf/spine devices, exact installed optic catalog identities, source
panel face allocation, configured rack coordinates and authored rack units.
The reusable module explicitly supports one or two rows.

These are configured generic devices. The original's GB200-NVL72 comment does
not establish vendor hardware identity or a per-computer NVSwitch. GPU capacity,
ASIC population, NVLink rate/lanes and mechanical realization remain unknown.
Exact GPU-to-tray logical incidence retains one-meter physical intent; it does
not invent physical NVLink cables or removable cable/BOM entries. Device and
connector world coordinates remain unknown. Output authority is diagnostic_only.

Source rack elevations use top-down slot numbering. Native rack placements
normalize those slots to bottom-up U using `rack_units + 2 - source_u - height_u`.
Exact rack ownership and component height are retained; no world coordinates
are inferred from the rack-unit placement.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`
- Specifications: `specifications/configured/onboarding.json`, `specifications/configured/onboarding-cluster.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/onboarding-ai-cluster-128/design.json` passes.
