# Named 200MW AI hyperscale (hand-authored structure)

Source-free native translation of
`examples/hyperscale/ai_hyperscale_200mw.structure.yaml` (removed in 9e4c0467; `git show 9e4c0467^:examples/hyperscale/ai_hyperscale_200mw.structure.yaml` prints it).
The design only sets parameters of the shared
[device library](../../../libraries/devices/hyperscale_200mw.v) and
[fabric composition](../../../libraries/topologies/hyperscale_200mw_fabric.v):
`ROWS=8`, `RACKS=22` compute racks per row, `LEAF_RACKS=6` per plane and row,
`UPLINKS=30`, `SPINES=48` per plane. Dimensions beyond the original are rejected
at elaboration (authored envelope or spine port capacity).

```sh
computwin validate examples/designs/hyperscale-200mw-structure/design.v
computwin build examples/designs/hyperscale-200mw-structure/design.v -o /tmp/hs200-structure.graph
```

The structure original is not the projection of the 200MW intent, so it is
translated and compared on its own. It has the same inventory and wiring as the
intent project (1,408 compute trays, 1,408 NVLink switch trays, 96 leaf and
96 spine switches, 368 racks, 272 panels), with two differences. Its compute
panel template has no rack slot, so the panel's rack elevation stays unknown
here; the legacy expansion places it at the rack base by default. Its leaf rack
template is slotless, so leaf and leaf-panel elevations follow the generated
positions (U46 and U47). It authors the two plane reachability domains
explicitly, as `DC/HALL:plane0` and `DC/HALL:plane1`.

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
- Specifications: `specifications/configured/hyperscale-200mw.json`, `specifications/configured/hyperscale-200mw-plane-structure.json`
- Constraints: `constraints.tcl`, authored per module with `current_block`: rack units in the rack modules, positions relative to the row and the hall (rack in row, row in hall), and the hall's plane reachability domains, named `DC/HALL:plane<P>` in the model (they were `plane<P>` before RT-ARCH-814 step 4b.3a)
- Expected outcome: `computwin validate examples/designs/hyperscale-200mw-structure/design.json` passes.
