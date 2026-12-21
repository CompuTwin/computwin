# Cut-sheet sample inference

Configured native translation of `examples/cutsheets/sample_infer.intent.yaml`.
One compute rack holds eight 2U computers with one 400G OSFP/MPO12 NIC each, under
an 8-position MPO12 panel at the top of the rack. Each computer patches 1 m to
its panel position, trunks 3 m to the same position on the leaf-rack panel, and
drops 1 m to leaf ports 0 to 7. Leaf ports 16 to 23 run 6 m direct to spine
ports 0 to 7. All 32 leaf and 32 spine ports carry installed optics, cabled or not.

The original's `device_rules` and `infer_defaults` are cut-sheet ingestion name
rules for cut-sheet inference. They are not part of the expanded topology or the
native system model.

`design.v` instantiates `rt_cutsheet_infer_datacenter` from `libraries/devices/cutsheet_onboarding.v`.
Tcl supplies the source rack origins and top-down rack units, including the
panels. Panel geometry, device depth, connector coordinates, chip inventory and
vendor part numbers remain unknown.

```sh
computwin validate examples/designs/cutsheet-sample-infer/design.v --format json
computwin build examples/designs/cutsheet-sample-infer/design.v -o /tmp/cutsheet-sample-infer.graph
computwin inspect /tmp/cutsheet-sample-infer.graph
```

`crates/fabric-engine/tests/verilog_cutsheet_onboarding_source.rs` compares the
native model with the frozen original.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`, `../../../libraries/devices/cutsheet_onboarding.v`
- Library roots: none
- Specifications: `specifications/configured/cutsheet-sample-infer.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/cutsheet-sample-infer/design.json` passes.
