# GB200 NVL72 Aria 800G

RT-ARCH-178 now gives the independently authored structure [its own native counterpart](../gb200-aria-800g-structure/README.md), preserving unknown plane ordinals instead of importing intent facts. Earlier shared-project qualification below predates that exact fact comparison; fresh counterpart and final public qualification remain pending.

Configured native translation of `examples/reference/nvidia/gb200-nvl72/gb200_nvl72_aria_800g.intent.yaml` and `examples/reference/nvidia/gb200-nvl72/gb200_nvl72_aria_800g.structure.yaml`:
one row of eight compute racks, four six-leaf racks and eight spines per plane. The original is a configured RackTwin reference, not an NVIDIA
deployment, vendor SKU or panel-density specification.

Each NVL72 compute rack holds 18 compute trays and nine NVSwitch trays. NIC faces
cable directly (6m) to one leaf rack per plane. Each leaf rack and each spine rack holds
one 288-position, 3U panel. Leaf uplinks patch to the leaf panel, trunk 15m straight to
the spine panel and patch to spines through the rotating-tier distribution. The
switch part identifier `ARIA-SW-800G-64-TH5-ACF` is copied verbatim from the original.
It is not a vendor product claim.

Each NVSwitch tray wraps two vendor-sourced GB200 NVSwitch ASICs
(`specifications/nvidia/nvl72.json`), and each GPU package is the vendor GB200 GPU.
Every GPU has one link to each of its rack's 18 ASICs (RT-ARCH-119). The
tray-terminal-to-ASIC map is a configured assignment, not vendor connector wiring.

```sh
computwin validate examples/designs/gb200-aria-800g/design.v
computwin build examples/designs/gb200-aria-800g/design.v -o /tmp/gb200-aria-800g.graph
computwin inspect /tmp/gb200-aria-800g.graph
```

Tcl supplies the original's rack positions, occupied U ranges and reachability
domains. Legacy display geometry, device geometry and connector coordinates are not
hardware evidence, so they are not reproduced. Link rates are left unknown where the
original does not state them.

`crates/fabric-engine/tests/verilog_nvidia_gb200_source.rs` compares the native
model against the full frozen original.

## Measured resource budgets

`design.json` authors `resource_budgets.resolution_seconds` because the typed
NVSwitch ASIC wrappers (RT-ARCH-119) leave the 300 s default without headroom
for a debug build. The value is at least 2x the worst debug need and 4x the worst
release need. Needs are the wall time of `computwin validate` with eight NVL72
projects validating concurrently on galatheus (2026-10-18): debug on epyc, release
on tinkara.

| Budget | Default | Measured need | Authored |
| --- | --- | --- | --- |
| `constraint_seconds` | 300 | Tcl child 0.54-0.55 s (epyc, profile-independent) | 300 |
| `resolution_seconds` | 300 | 16.0 s release, 287.6 s debug | 600 |

RT-ARCH-143 added the elaboration and constraint rows, each at least 4x the
need measured on the canonical gate host, galatheus/epyc, on 2026-10-18.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Include roots: `libraries/topologies/`
- Specifications: `specifications/configured/gb200-aria-800g.json`, `specifications/nvidia/nvl72.json`, `specifications/configured/gb200-aria-800g-plane-intent.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/gb200-aria-800g/design.json` passes.
