# Getting-started 06: checked resolved design

Configured native translation of `examples/getting-started/06-checked-resolved-design.intent.yaml`.
Two compute racks each hold one 2U computer with one 100G QSFP/LC NIC. Each
computer patches 2 m to its own in-row leaf (port 0), and each leaf's port 1 runs
4 m to one two-port spine in a separate spine row. Every port carries the source's
installed `optic` catalog entry.

`design.v` instantiates `rt_gs06_datacenter` from `libraries/devices/cutsheet_onboarding.v`.
`COMPUTERS` selects one or two complete computer/leaf legs; other values fail
the explicit two-port-spine guard. Tcl supplies the source rack origins and
top-down rack units. Device depth, connector coordinates, chip inventory and
vendor part numbers remain unknown.

The original's purpose is the legacy intent-to-certificate chain. This native
project reproduces the source model, but native builds record `diagnostic_only`
authority and mint no checked certificate. The separate checked-authority
boundary stays covered by `crates/fabric-cli/tests/verilog_minimal_structured_cabling.rs`.

```sh
computwin validate examples/designs/onboarding-checked-resolved/design.v --format json
computwin build examples/designs/onboarding-checked-resolved/design.v -o /tmp/onboarding-checked-resolved.graph
computwin inspect /tmp/onboarding-checked-resolved.graph
```

`crates/fabric-engine/tests/verilog_cutsheet_onboarding_source.rs` compares the
native model with the frozen original.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`, `../../../libraries/devices/cutsheet_onboarding.v`
- Library roots: none
- Specifications: `specifications/configured/onboarding-checked-resolved.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/onboarding-checked-resolved/design.json` passes.
