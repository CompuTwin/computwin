# Native onboarding-four-planes

Configured translation of original onboarding example 02. Exact original-model, trust/persistence and actual source-free CLI checks pass; final public qualification remains pending.

`design.v` instantiates reusable modules in `libraries/devices/onboarding.v`; `design.json` loads explicit configured facts and Tcl constraints. Set `ROWS` to 1 or 2 for 8 or 16 computers. Every computer has 4 independently cabled Ethernet NICs. Larger populations fail the explicit authored capacity guard.

Rack coordinates and U placement follow the configured source. Unprovided chip inventory, device depth, connector XYZ, and vendor part numbers remain unknown. Configured optics retain their original catalog keys; these are not vendor qualification claims. Source-to-native hierarchy mapping and exact incidence are independently checked by `verilog_onboarding`.

From the repository root:

```sh
computwin validate examples/designs/onboarding-four-planes/design.v --format json
computwin build examples/designs/onboarding-four-planes/design.v -o /tmp/onboarding-four-planes.graph
computwin inspect /tmp/onboarding-four-planes.graph
```

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`
- Specifications: `specifications/configured/onboarding.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/onboarding-four-planes/design.json` passes.
