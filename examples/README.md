# CompuTwin examples

To write software for a modeled machine, start with
[Use CompuTwin with your coding agent](../docs/site/cli/docs/learning/coding-agent.md).
It gives you a small program to request and a reference result to check.

Start with the [native Verilog projects](designs/README.md). Each project has a
top module at `examples/designs/{name}/design.v` and an adjacent project manifest
declaring its sources, component specifications and optional Tcl constraints.
[Build the matching CLI](../docs/site/cli/docs/learning/setup.md), then run
the following commands from the repository root.

```sh
computwin validate examples/designs/minimal-leaf-spine/design.v
computwin build examples/designs/minimal-leaf-spine/design.v -o /tmp/computwin-first.graph
computwin inspect /tmp/computwin-first.graph
```

The minimal example has eight computers, two leaves, one spine and 16 cables.
The uniform-degree check passes. Cable reach remains unassessed because
the example lacks endpoint placement. See the
[rack-to-chip project](designs/rack-to-chip/README.md) for generated computer,
socket, chip and memory composition, or [NUMA](designs/numa/README.md) for a
standalone machine whose physical dimensions remain unknown.

For code development, start with the [public machine guide](showcase/README.md).
It pairs program-level questions with runnable datacenter and supercomputer
models. Use Python to query a [node inventory](designs/hpc-node-comparison/README.md),
[place a job across chassis](designs/cray-ex-cabinets/README.md) or
[map a stencil to the network](showcase/README.md#map-a-periodic-stencil).
Compare [CRAY-1 memory strides](designs/cray-1-vector/README.md)
from Node or test power and latency bounds in a
[2 GW spherical datacenter](designs/space-datacenter-2gw/README.md).

Reusable modules live in [libraries](../libraries/README.md); immutable hardware
facts and pinouts live in [specifications](../specifications/README.md). The
engine produces a language-independent **system model**. Clients own workload
estimates and execution. Supply missing facts in a specification, with exact
vendor provenance when available; leave unsupported facts unknown.

Every native project must have a local README with its purpose, dependencies,
expected output and a repository-root command. Keep generated graphs and local
workspaces under `/tmp`. A library module alone is not a project entry point.
Native validation currently provides `diagnostic_only` evidence; see the
[CLI guide](../docs/agent-cli-guide.md) for authority policy and supported commands.

## Validate every project

`make -C examples` (its `validate-native` target) runs
`scripts/validate_native_examples.py`, which validates every native project
manifest, including the full CM-2 default, and checks the
[expected-outcome policy](designs/validation-outcomes.json). This is a scale
run; validate a single entry point while iterating. All projects run, including
intentionally incomplete examples: shared OPG256 must report exactly 64
uncovered compute faces. Unexpected success, a different error, or a failed
positive example stops the sweep.

- `make -C examples CLI=computwin` uses the installed binary instead of
  `cargo run`.
- `python3 scripts/validate_native_examples.py --project minimal-leaf-spine -- computwin`
  validates a subset; repeat `--project` for more.

## Other folders

| Location | Contents |
| --- | --- |
| `designs/` | The native Verilog projects and their [catalog](designs/README.md) |
| `showcase/` | [Public machines and programming targets](showcase/README.md), Python inventory and placement clients and the large configured comparisons |
| `cutsheets/` | Observed CSV cut-sheet samples for `gather`; see its [README](cutsheets/README.md) |
| `facility/` | The shared DXF floorplan fixture |
| `references/parts/` | `parts_reference.json`, an example JSON price list with exact decimal strings |
| `reference/ocp/` | An OCP connectivity-map CSV used by the OPG256 and saved-graph conformance tests |
| `customer-evals/` | The costed BOM and procurement demo on `designs/procurement-fabric` |
| `verilog/` | A Verilog module corpus and its checker; canonical projects are in `designs/` |
| `workloads/`, `case_studies/`, `hpcg-placement/`, `llm-topology/`, `portable-stencil/`, `mpi-mapping/` | Client workloads that consume a built system model |
| `machine_models/`, `python-intent/` | Python helpers and an annotated workload used by the clients |
| `dogfood/` | Inert development-host MCP configuration examples |

