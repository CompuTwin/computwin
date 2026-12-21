# Mixed-height enterprise

Native translation of `examples/customer-evals/mixed-height/mixed_height_enterprise.intent.yaml` (removed in 9e4c0467; `git show 9e4c0467^:examples/customer-evals/mixed-height/mixed_height_enterprise.intent.yaml` prints it), using [reusable mixed-height modules](../../../libraries/devices/mixed_height.v) and [configured facts](../../../specifications/configured/mixed-height.json).

```sh
computwin validate examples/designs/mixed-height-enterprise/design.v --format json
computwin build examples/designs/mixed-height-enterprise/design.v -o /tmp/mixed-height-enterprise.graph
```

Four compute racks contain 40 computers with exact authored 1U/4U layouts and one 100G NIC each. All source panel slots, installed optic identities and 1m/3m/6m physical paths are retained. GPU chips, memory capacity, NVLink and vendor identities are unknown even where original device names contain `gpu`. Authored rack origins and U remain distinct from unknown device/panel/connector world coordinates. Output authority is diagnostic_only; final public qualification is pending.

## Inputs and expected outcome

- Top module: `design`
- Sources: `design.v`
- Library roots: `libraries/devices/`, `libraries/topologies/`
- Specifications: `specifications/configured/mixed-height.json`
- Constraints: `constraints.tcl`
- Expected outcome: `computwin validate examples/designs/mixed-height-enterprise/design.json` passes.
