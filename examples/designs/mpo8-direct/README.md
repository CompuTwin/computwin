# mpo8-direct

Native translation of `examples/customize/wiring-patterns/mpo8_direct.intent.yaml`. Uses reusable device and rack modules, explicit
panel faces and physical cable instances. Configured 25G QSFP-DD MPO8
optics are source facts, not a vendor product claim. Chip inventory, electrical
lanes and connector geometry remain unknown; cable reach is unassessed.

Run from the repository root:

```sh
computwin validate examples/designs/mpo8-direct/design.v
computwin build examples/designs/mpo8-direct/design.v -o /tmp/mpo8-direct.graph
computwin inspect /tmp/mpo8-direct.graph
```

The resolved source uses eight uplinks per leaf. MPO8 is a whole connector; eight optical strands do not establish an electrical lane width.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/mpo8-direct.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/mpo8-direct/design.json` passes.
