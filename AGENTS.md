# Repository Guidelines

CompuTwin has two halves that share one system model. The design side models
computer systems as structural Verilog plus Tcl constraints and builds them
into a checked system model; it is the `computwin` CLI plus `computwin view`.
The 0.1.0 release qualified it for datacenter fabrics. The v1 target is one
physical model from the site down to the board, the package and the die
(RT-ARCH-799). The system model side serves that model to
coding agents through the `computwin target` CLI (`crates/fabric-dev-context`,
`contracts/`) and the VS Code extension with its Node and Python clients
(`packages/`, `python/`, `native/memdev_observe`), so agents can write code for
the target system. Its production acceptance and editor release are later work,
not retired scope.

## Scope rules
- Author designs in Verilog (`design.v`) with a `design.json` manifest,
  `specifications.json` hardware facts and `constraints.tcl`. See the
  [design conventions](docs/contracts/verilog-design-conventions.md).
- YAML, Starlark, the intent/structure/mate-key path, and the MCP server are
  gone, both inputs and outputs. Don't add them back; side inputs are JSON or CSV.
- Both halves are product. Do not remove, weaken or skip the system model
  side (fabric-dev-context, contracts, packages, python, the C
  observation library) as "unused"; it is a product entry point, not dead code.
- Routing reads more inputs: a router's own exchange files (Specctra
  DSN/SES for board copper) and, for CompuTwin's own pathway router, a model
  snapshot. CompuTwin runs a router the user installed, such as Freerouting,
  as a separate process and checks every router's result against the model
  ([routing harness contract](docs/contracts/routing-harness.md)). Never
  bundle, link or download a router; Freerouting is GPL-3.0 (RT-ARCH-796).
- Every build publishes the same normalized `model.sqlite`. Store each shared
  structure once and preserve placement-specific identity and facts. Derive
  graph views on demand. Instance counts and unsupported features must never
  select another model writer.
- One model at every scale. Containment is the module hierarchy, a connection
  is a two-port module between terminals, power is a medium on those
  connections, a terminal has modes with protocols (a die's terminals are its
  RTL module's ports), and a reachability domain is a set of terminals. A board, a
  package or a die uses these as a rack does. Before adding a kind, a check
  or a code path for one scale or one protocol, find the existing construct
  and add the missing permission or vocabulary entry to it (RT-ARCH-799).
- Never invent hardware facts. Source them from primary vendor specifications,
  recording the revision, URL and retrieval date. Leave unknown facts unknown.

## Layout

| Home | Owner and purpose |
| --- | --- |
| `examples/designs/` | Runnable top modules, adjacent manifests and project constraints; start with minimal-leaf-spine and rack-to-chip; site-to-die is the reference from site to die |
| `libraries/devices/` | Reusable device wrappers |
| `libraries/topologies/` | Reusable structural topology modules |
| `specifications/` | Versioned component facts, pinouts and supporting vendor evidence |
| `crates/fabric-verilog/` | Source admission, elaboration, specification loading and restricted Tcl evaluation |
| `crates/fabric-engine/` | Native lowering, composition and constraint enforcement |
| `crates/fabric-graph/` | Graph representation, physical model and storage |
| `crates/fabric-model/` | Shared native model types, physical geometry and wiring data |
| `crates/fabric-cli/`, `crates/fabric-viewer/` | Product commands and local viewer services |
| `crates/fabric-route/` | Routing harness: runs a router the user installed and checks its result against the model |
| `crates/fabric-dev-context/` | Language-independent consumer queries and target sessions |
| `packages/`, `python/`, `native/memdev_observe/` | Client implementations, annotations and observations |
| `examples/workloads/` | Client workload policy and execution examples |
| `tools/verilog/` | Pinned authoring tools, installers, launchers and licenses |
| `tools/development-contract-codegen/` | Contract binding generator |
| `tests/fixtures/verilog/` | Native regression fixtures, distinct from curated examples |

## Commands

Start with [Follow one byte](README.md#follow-one-byte) from the repository
root. Use the CLI built from this checkout. The first two traces should show
host TX1 reaching D7 and D6 returning to RX1. [Check the wrong channel](docs/site/cli/docs/learning/coding-agent.md#trace-a-byte-on-a-circuit-board)
before suggesting firmware pins. Report missing evidence, including unknown
trace lengths. For a [saved target](docs/site/cli/docs/learning/coding-agent.md#use-your-own-target),
use its matching CLI and keep the trust files with the model.

The CLI embeds Yosys and Tcl for these examples. Install the
[pinned Verilog toolchain](tools/verilog/README.md) for native development
checks. For a fabric or rack, use a fresh directory for each build.

```sh
rack="$(mktemp -d)/rack.graph"
computwin validate examples/designs/minimal-leaf-spine/design.v
computwin build examples/designs/rack-to-chip/design.v -o "$rack"
computwin inspect "$rack"
computwin view examples/designs/rack-to-chip/design.v
```

The [agent CLI guide](docs/agent-cli-guide.md) covers the rest of the CLI.
The [learning path](docs/wiki/learning-path.html) provides scoped agent tasks
from a first design through the custom RISC-V hall and Game of Life.

## Testing

Run the smallest relevant suite first. Add a failing test before fixing a
defect. Keep the target clients, observations, validation and negative tests
intact. Run large designs only on a suitably provisioned system.

## Style

Use Rust 2021 and cargo fmt. Keep generated graphs outside the source tree.
