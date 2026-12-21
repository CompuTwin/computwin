# GB200 single-hall leaf, 32 lane planes

Configured native translation of
`examples/reference/nvidia/gb200-nvl72/gb200_single_hall_leaf.intent.yaml`: one
row of ten NVL72 compute racks and sixteen leaf racks, with 32 lane-unit planes,
one leaf per plane and four spines per plane. The original is a configured
RackTwin reference, not an NVIDIA deployment, vendor SKU or panel-density
specification. Its 32 LC-duplex positions per U are a draft RackTwin assumption.

Each 48U compute rack holds 18 trays and nine NVSwitch trays. A tray has four
GPU packages and four 800G OSFP-XD optics. Each optic has two MPO8 faces carrying
four 100G Tx/Rx lanes, so a tray has 32 lanes, and lane `n` is the endpoint of
plane `n`. GPU-to-switch incidences are native rack-owned logical links with the
source's 300 mm intent.

Each NVSwitch tray wraps two vendor-sourced GB200 NVSwitch ASICs
(`specifications/nvidia/nvl72.json`), and each GPU package is the vendor GB200 GPU.
Every GPU has one link to each of its rack's 18 ASICs (RT-ARCH-119). The
tray-terminal-to-ASIC map is a configured assignment, not vendor connector wiring.

The cabling, by lane:

- Each tray face patches with a 1 m MPO8 assembly to an 18U breakout panel. The
  panel fans 144 MPO8 front faces 1:4 to 576 LC-duplex back positions.
- Each lane runs on its own 6 m LC trunk to the 12U leaf-rack panel (90 MPO8
  front, 360 LC back) of leaf rack `n/2`.
- A 1 m MPO8 patch then reaches leaf `n%2`.
- Leaf uplink faces cable 15 m MPO8 directly to the plane's four spines.

Panel and spine positions follow the original's decimal (string) ordering,
computed by constant functions in `gb200_single_hall_order.vh`.

```sh
computwin validate examples/designs/gb200-single-hall-leaf/design.v
computwin build examples/designs/gb200-single-hall-leaf/design.v -o /tmp/gb200-single-hall-leaf.graph
computwin inspect /tmp/gb200-single-hall-leaf.graph
```

Tcl supplies the original's rack positions, occupied U ranges and one
reachability domain per lane plane. The following are not hardware evidence and
are not reproduced:

- legacy display geometry, device geometry and connector coordinates;
- optic electrical lane-to-silicon mapping;
- NVLink rate and lane count.

`ROWS` and `RACKS` are fixed to the original's evidenced shape; other values fail
at elaboration.

`crates/fabric-engine/tests/verilog_nvidia_gb200_single_hall_source.rs` compares the
native model against the full frozen original.

## Measured resource budgets

`design.json` authors `resource_budgets.resolution_seconds` because the typed
NVSwitch ASIC wrappers (RT-ARCH-119) leave the 300 s default without headroom
for a debug build. The value is at least 2x the worst debug need and 4x the worst
release need. Needs are the wall time of `computwin validate` with eight NVL72
projects validating concurrently on galatheus (2026-10-18): debug on epyc, release
on tinkara.

| Budget | Default | Measured need | Authored |
| --- | --- | --- | --- |
| `elaboration_seconds` | 300 | Yosys elaborate pass 23.4-24.6 s (epyc) | 300 |
| `constraint_seconds` | 300 | Tcl child 1.74-1.75 s (epyc, profile-independent) | 300 |
| `resolution_seconds` | 300 | 43.4 s release, 534.1 s debug | 1100 |

RT-ARCH-143 added the elaboration and constraint rows, each at least 4x the
need measured on the canonical gate host, galatheus/epyc, on 2026-10-18.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Include roots: `libraries/topologies/`
- Specifications: `specifications/configured/gb200-single-hall-leaf.json`, `specifications/nvidia/nvl72.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/gb200-single-hall-leaf/design.json` passes.
