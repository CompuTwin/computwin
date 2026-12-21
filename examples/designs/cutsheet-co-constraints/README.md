# Cut-sheet walkthrough co-constraints

Configured native translation of `examples/cutsheets/walkthrough/co_constraints.intent.yaml`.
Two compute racks each hold two 2U computers with one 100G SFP/LC NIC. Computer
`n` of rack `r` patches 3 m to leaf `n` port `r`. Leaf `l` uplink `k` runs 18 m to
spine `(l+k) mod 2` port `l`, the source's rotated uplink pattern. All 16 ports
carry the source's `sfp_100g_lc` optic.

The original's `device_rules` and `infer_defaults` are cut-sheet ingestion name
rules for cut-sheet inference. They do not change the expanded topology and are not
part of the native system model. Its unused `patch_panels` block creates no
panels because both legs are direct.

`design.v` instantiates `rt_cutsheet_co_datacenter` from `libraries/devices/cutsheet_onboarding.v`.
Tcl supplies the source rack origins and top-down rack units. Device depth,
connector coordinates, chip inventory and vendor part numbers remain unknown.

```sh
computwin validate examples/designs/cutsheet-co-constraints/design.v --format json
computwin build examples/designs/cutsheet-co-constraints/design.v -o /tmp/cutsheet-co-constraints.graph
computwin inspect /tmp/cutsheet-co-constraints.graph
```

`crates/fabric-engine/tests/verilog_cutsheet_onboarding_source.rs` compares the
native model with the frozen original.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`, `../../../libraries/devices/cutsheet_onboarding.v`
- Library roots: none
- Specifications: `specifications/configured/cutsheet-co-constraints.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/cutsheet-co-constraints/design.json` passes.
