# Named 200MW AI hyperscale (intent)

Source-free native translation of
`examples/hyperscale/ai_hyperscale_200mw.intent.yaml` (removed in 9e4c0467; `git show 9e4c0467^:examples/hyperscale/ai_hyperscale_200mw.intent.yaml` prints it).
The design only sets parameters of the shared
[device library](../../../libraries/devices/hyperscale_200mw.v) and
[fabric composition](../../../libraries/topologies/hyperscale_200mw_fabric.v):
`ROWS=8`, `RACKS=22` compute racks per row, `LEAF_RACKS=6` per plane and row,
`UPLINKS=30`, `SPINES=48` per plane. Dimensions beyond the original are rejected
at elaboration (authored envelope or spine port capacity).

```sh
computwin validate examples/designs/hyperscale-200mw/design.v
computwin build examples/designs/hyperscale-200mw/design.v -o /tmp/hs200.graph
```

The model has 1,408 NVL72-style compute trays (72 GPU owners each, two
400G NICs), 1,408 NVLink switch trays, 96 leaf (64 ports) and 96 spine
(32 ports) switches in 368 racks, with 272 patch panels: one 16-position
compute panel per compute rack (placed at U32, the original's source U17) and
one 30-position leaf panel per leaf rack. NIC `n` serves plane `n`; each row
has six leaf racks per plane, and each plane has 48 spines in its own spine row.
Compute panel faces follow the original's mate-key rotation (rack-dependent
offset 0, 2 or 4), and leaf panel faces follow its decimal-string ordering.
Each tray keeps 576 NVLink incidences as logical internal links.

Configured, not vendor facts: the original names no compute, switch, panel or
optic product, so every part stays unknown. The OSFP 400G cages with `osfp_400g_mpo12`
optics, MPO12 fiber faces, cable lengths (1 m panel patches and leaf patches,
3 m compute-to-leaf trunks, 50 m leaf-to-spine), 0.3 m NVLink intent, rack
pitch (0.6 m) and row pitch (2.4 m) are the original's RackTwin assumptions.
NVLink rate, electrical lanes and ASIC identity stay unknown. Power, cooling
and facility fields of the original are not translated.

```sh
cargo test --locked --release -p fabric-engine --test verilog_hyperscale_source -- --include-ignored
cargo test --locked --release -p fabric-cli --test verilog_hyperscale_source -- --include-ignored
```

These compare the complete original expansion and run the source-free CLI
workflow. The full-population cases are ignored by default because they are heavy
(811,008 NVLink incidences, hours in release)
for the measured time, memory and current engine boundary.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`, `../../../libraries/devices/hyperscale_200mw.v`, `../../../libraries/topologies/hyperscale_200mw_fabric.v`, `../../../libraries/topologies/rotating_tier.v`
- Library roots: none
- Specifications: `specifications/configured/hyperscale-200mw.json`, `specifications/configured/hyperscale-200mw-plane-intent.json`
- Constraints: `constraints.tcl`, authored per module with `current_block`: rack units in the rack modules, positions relative to the row and the hall (rack in row, row in hall), and the hall's plane reachability domains, named `DC/HALL:plane<P>` in the model (they were `plane<P>` before RT-ARCH-814 step 4b.3a)
- Expected outcome: `computwin validate examples/designs/hyperscale-200mw/design.json` passes.
