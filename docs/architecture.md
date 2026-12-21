# Architecture

CompuTwin Core is the local-first engine. It has two halves that share one
system model. The design side (`fabric-verilog`, `fabric-engine`,
`fabric-graph`, `fabric-model`, the `computwin` CLI and the viewer) builds
structural Verilog, Tcl constraints and JSON specifications into a checked
system model. The system model side (`fabric-dev-context`, the
`contracts/` schemas, the `packages/` clients and VS Code extension and the
`python/` packages) serves that model to coding agents so they can write code
for the modelled machines. CompuTwin Enterprise should depend on Core as a
normal versioned module and orchestrate the same primitives at
organizational scale.

The native boundaries below describe the current product;
see [Verilog design conventions](contracts/verilog-design-conventions.md) for
the authoring contract.

## One model at every scale

The v1 target is one physical model from the site down to the board, the
package and the die (RT-ARCH-799).
The model has a small set of constructs, and every scale uses the same ones:

| Construct | What it is | Datacenter example | Board and die example |
| --- | --- | --- | --- |
| Containment | The Verilog module hierarchy; each module names a specification with `rt_spec`, whose `kind` and `allowed_parents`/`allowed_children` constrain nesting | hall → row → rack → computer | board → package → die → core |
| Terminal | A connection point on a component, with a connector and modes; a mode has a protocol | switch port, panel position | header pin, package ball, die pad, RTL port |
| Connection | A two-port module between terminals, with a medium and a length that is exact or explicitly unknown; a cable states the connector of each end on its own two terminals (RT-ARCH-974) | fiber or copper cable, trunk | board trace, package trace |
| Pass-through | A panel: terminals joined by a wiring map | patch panel, shuffle | series part such as an AC coupling capacitor |
| Reachability domain | A named set of terminals that must reach each other, checked with and without failures | data plane, management network | JTAG or USB recovery path |
| Specification fact | A sourced, typed fact on a component; unknown stays unknown | switch port count, rack power | pin function, rail current |

A scale does not get its own kinds, checks or code paths. When a board, a
package or a die cannot be expressed, the fix is a missing permission or
vocabulary entry on one of these constructs. Power follows the same rule: it
is a protocol on terminals and a medium on connections, not a second graph
(RT-ARCH-387). The limits of this model are the open children of
RT-ARCH-799.

The fabric (computers, switches, panels and cables) and the internal topology
(boards, packages, dies and their links) share a physical graph in
`model.sqlite`. Repeated placements refer to a common module definition.
Connections identify the terminals they join, and board and package
conductors belong to their containing component. A bare board or
package is its own root. A `trace` path can cross a die, a package, a board
trace and a NIC cage to a cable through the same physical adjacency.
Reachability, failure simulation, N-1, bridges, partitions and hop bounds use
that adjacency. A path passes through a part only where the part
forwards: it owns a hub that its terminals join, as a switch's crossbar and an
internal link's net do. A CPU package, a die, a NIC and a computer have no hub,
so a host does not bridge its NICs and a package is an endpoint for signals.
The checks that measure the reachability contract are stated over its
endpoints (the members of a persisted domain), so terminals and links inside a
device neither make nor hide a partition, a bridge or an isolated port. `trace`
prints a medium and a length for every cable and every conductor (a board trace), and
`trace -v` lists the other hops (attachments and internal forwarding) with their owner
and no medium or length.

## Conceptual Packages

```text
Design side
cmd/computwin      -> crates/fabric-cli
pkg/source        -> crates/fabric-verilog (admission, elaboration, specifications, restricted Tcl)
pkg/design        -> crates/fabric-design
pkg/engine        -> crates/fabric-engine (lowering, composition, constraints)
pkg/route         -> crates/fabric-route (routing harness); crates/fabric-engine/src/pathway_router.rs (CompuTwin's own pathway router)
pkg/graph         -> crates/fabric-graph and crates/fabric-model
pkg/validate      -> crates/fabric-validate and crates/fabric-verify; crates/fabric-report-wire (the validation-report/v1 wire codec)
pkg/diff          -> crates/fabric-reconcile
pkg/failure       -> crates/fabric-analysis and crates/fabric-chaos
pkg/artifacts     -> crates/fabric-artifacts
pkg/trust         -> crates/fabric-trust
pkg/workspace     -> crates/fabric-workspace
pkg/viewer        -> crates/fabric-viewer-core, crates/fabric-viewer, crates/fabric-sim (viewer routes), apps/desktop/

System model side
computwin target  -> crates/fabric-cli (one-shot queries and JSON-lines sessions)
pkg/devcontext    -> crates/fabric-dev-context (language-independent queries)
pkg/contracts     -> contracts/development, contracts/memdev, tools/development-contract-codegen
pkg/clients       -> packages/ (Node clients, VS Code extension), python/, native/memdev_observe
```

## Stable Contracts

```text
design.v + design.json + JSON specifications + constraints.tcl
    -> fabric-verilog -> fabric-engine -> model.sqlite + seal + authority record
Observed CSV + explicit field map -> ObservedTopology
Saved system model + ObservedTopology -> ReconcilePlan
Saved system model + FailureScenario -> BlastRadiusReport
```

The current cross-kind `ReconcilePlan` contract compares normalized endpoint
key multiplicity and exact length. It is not a `GraphIR`-to-`GraphIR` diff and
does not establish equality of connector, medium, strand, cable/segment,
lifecycle, bundle, ordered panel-route, or provenance facts.

Core owns deterministic parsing, structural elaboration, graph generation, validation,
local diffing, local failure analysis, local rendering, and the embedded
read-only viewer. It can also emit diagnostic artifact and work-order
projections. Its lifecycle surface is single-user and local: workspace event
history, a locally designated baseline pointer and manually invoked gathering
of observed state (CSV or NetBox) with configuration and credentials
supplied by the user. A Core baseline designation or event entry is not an
organizational approval or audit record.

Enterprise owns multi-user orchestration, persistence, authentication,
authorization, workflow state, durable approvals and organizational audit,
scheduled reconciliation, managed credentials and secrets, continuous
integration operations, controlled work-order issuance, agents, marketplace,
and deployment packaging.

## Versioned Document Codec Boundary

Serde data types are in-memory models, not product decoders. Native JSON input
crosses [`fabric_model::codec`](../crates/fabric-model/src/codec.rs).
`parse_json_value` consumes exactly one JSON value and rejects duplicate keys
and trailing content. `decode_json_value` rejects ignored fields and reports
malformed scalar/enum values with their data path;
`validate_runtime_fabric_identities` rejects duplicate semantic identities.
Callers own the envelope identity, supported versions and semantic checks.
The generic codec does not admit a legacy authoring language.

Current native boundaries include:

| Boundary | Current identity | Owner |
| --- | --- | --- |
| Authored build manifest | `computwin.design.v1` | `fabric-verilog`; [project conventions](contracts/verilog-design-conventions.md#project) |
| Normalized system model (`model.sqlite`) | `computwin.model.v1` | [`fabric_engine::model_store`](../crates/fabric-engine/src/model_store.rs) |
| Integrity seal (`trust/model.sqlite.json`) | `computwin.model-integrity.v1` | `fabric_engine::model_store` |
| Historical GraphIR archive | graph format version 1 | [`fabric-graph::identity`](../crates/fabric-graph/src/identity.rs) |
| Coding-agent machine API | development contract v1 | [`contracts/development/v1/`](../contracts/development/v1/) |

The reader verifies the seal and the database's logical contents. The authority
record identifies the evidence behind the build. New builds use the normalized
database at every scale. Readers can also open historical JSON and GraphIR
archives in their original formats. Each format has a fixed v1 identifier.
Source-free queries can run without the Verilog frontend or Tcl evaluator.
[Format identifiers](contracts/verilog-design-conventions.md#format-identifiers)

## Routing harness

CompuTwin does not route; it checks routing. The model states what must be true (a job:
which nets or cables must connect, with optional length budgets and matched groups), a
router produces a result, and `fabric-route` checks the result against the model and
records what produced it. Routers plug in behind one trait: Freerouting, which the user
installs and which runs as a separate process on a Specctra DSN board (`computwin route`),
and CompuTwin's own pathway router for cables and fibers, which runs in-process on a model
snapshot and has no command. CompuTwin never bundles, links or downloads a router. A
router changes router settings only, never the design. The job, result, check and report
formats are fixed at v1; see the [routing harness contract](contracts/routing-harness.md).

## Viewer Boundary

The intended OSS viewer boundary is local-use and read-only:

- one checked system model served from `computwin view <input>`
- a loopback backend in `fabric-viewer` and the native Godot scene in `apps/desktop`
- an embedded editor viewer using the extension-owned bridge and packaged Godot web assets
- fabric, cable, layout, logical-topology, and drift reads
- cable-cut simulation against the generated local graph
- optional desired-vs-observed drift from a workspace or a captured observed JSON document

The server binds IPv4 loopback at `127.0.0.1` and logs the bound port after
startup. The development viewer and its API proxy use the same explicit IPv4
address, avoiding differences in how systems resolve `localhost`. IPv6 loopback
(`::1`) is not bound. The API sends no CORS grants: the native desktop and the
editor extension are non-browser clients, and the embedded webview reaches the
engine only through the extension. Every request must carry exactly one `Host`
equal to `127.0.0.1:<port>` or `localhost:<port>` for the bound port, and any
browser `Origin` must be the matching `http://` origin; anything else is
rejected (HTTP 421 or 403) before routing, which also defeats DNS rebinding.
There is no remote serving mode. See
RT-ARCH-042.

The Enterprise viewer can reuse Core outputs, but owns:

- login, SSO, RBAC, orgs, and workspace isolation
- project storage, editing, review workflows, approvals, audit history, and comments
- scheduled reconciliation, managed integration credentials, and live integration status
- AI workflows plus controlled work-order scheduling, issuance, and approval
- private registries, marketplace surfaces, and deployment concerns

## Enterprise Consumption

Enterprise should not copy CompuTwin Core code. It should depend on a tagged
CompuTwin release and call the public Rust crates or CLI-compatible contracts.
The private repo can add service-specific adapters around these primitives:

```text
cmd/computwin-server
internal/api
internal/auth
internal/orgs
internal/workspaces
internal/postgres
internal/objectstore
internal/reconcile
internal/integrations
internal/workflows
internal/agents
internal/marketplace
deploy
```

## Native design and system-model pipeline

Author structural Verilog in `design.v` with an adjacent `design.json` build
manifest. The manifest declares its top, ordered sources, explicit include and
library roots, specifications, constraints and parameters. Hardware facts live
in versioned JSON specifications; side inputs are JSON or CSV. YAML, Starlark,
intent expansion and mate-key hooks are retired authoring paths.

`fabric-verilog` admits the structural Verilog profile, elaborates it with its native
front end (the pinned Yosys is the reference oracle and the fallback for a module outside
the native subset), preserves authored hierarchy and binds device modules to registered
specifications through `rt_spec`. Its restricted Tcl evaluator resolves authored
selectors and constraints. `fabric-engine` lowers and composes the elaborated
design into the shared native model, enforces the admitted constraints and
builds the checked graph. Every successful `computwin build` writes one normalized
system model in `model.sqlite` with its integrity seal. Repeated modules share a
definition. Each placement has its own address and carries its applicable
constraints. An unsupported construct produces a build diagnostic. Validation
failures prevent a successful checked build. See [the design contract](contracts/verilog-design-conventions.md) and
[the agent CLI guide](agent-cli-guide.md) for supported commands and limits.

The native viewer, CLI target queries, Node/Python clients and
VS Code extension consume that shared model. The model-side entry point is a
product boundary in its own right; it is not a dependency that the design CLI
must import. Agents can query selected devices, connections, dependencies and
validation results without reconstructing HDL inputs. Source and snapshot
identities remain explicit, and declared hardware facts do not imply observed
OS affinity, measured throughput or verified runtime placement.

## Validation reports

`fabric_verify::design_validation::with_design_validation` is the one check
pipeline. The CLI and `fabric-dev-context` both call it; it prepares graph
authority, runs every check and hands a scoped `DesignValidationReport` to the
caller. Its summary has exact totals for every logical check before any page
is read, each finding keeps its native evidence and typed location, and
`fabric-dev-context` pages the full ledger rather than only the rows the CLI
prints. The lossless wire form is
[`contracts/validation-report/v1`](../contracts/validation-report/v1),
written by `computwin validate --format validation-report-v1`.

## Physical component facts

Reusable device modules and topologies live in `libraries/devices/` and
`libraries/topologies/`. A device's registered specification supplies its typed
interfaces and sourced physical facts; HDL attachment width counts modeled
attachments, not bandwidth or implicit electrical lanes. Connections must satisfy
the explicit interface, connector and medium constraints of their specifications.
Missing hardware facts remain unknown.

Authored sources, specification revisions and constraint evidence are retained
through the native model's provenance. Physical position, a suggestive device
name or a cable-strand count cannot substitute for a sourced connector, lane-rate
or runtime fact. See [specification conventions](contracts/verilog-design-conventions.md#devices)
for the authoring boundary and [system-model integrity](graph-format.md) for
persisted model and graph evidence.
