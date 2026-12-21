# Agent CLI guide

Start with [Use CompuTwin with your coding agent](site/cli/docs/learning/coding-agent.md)
for a complete task and an example of the evidence to request.
[Set up the CLI](site/cli/docs/learning/setup.md) from the same checkout as
these examples. Run from the repository root. Use the native Verilog project
as the source of truth for the design.
The [quickstart](quickstart.md) walks through both small native examples.
The [learning path](wiki/learning-path.html) progresses from those examples to
the custom RISC-V datacenter, with scoped agent tasks and human review.

## One model from the site to the die

The same model covers a site, a hall, racks, nodes, boards, packages and dies. Containment is
the module hierarchy; a cable, a power cord or a board trace is a two-port module between
terminals; power is a medium on those connections (a feed, a PDU, a PSU and a cord join power
terminals, and `validate` adds the power rows `P1:DownstreamPowerBudget`,
`P2:PowerLinkCompatibility` and `P3:PowerLoadSourced`); a die's terminals are the ports of its
RTL module. `ports GRAPH PART` lists the ports of any part (a device, board, package or die),
`trace` follows a path through all of them, and `simulate --fail-vertex` shows what loses power.
`examples/designs/site-to-die/` is the reference (its README and `cases.json` list the
acceptance cases); `computwin library list power` names the bundled power parts. Routed copper
and cables are checked against the model by the routing harness (`route`, below).

## Build and inspect

```sh
computwin validate examples/designs/minimal-leaf-spine/design.v
computwin build examples/designs/minimal-leaf-spine/design.v -o /tmp/computwin-minimal.graph
computwin inspect /tmp/computwin-minimal.graph
computwin analyze /tmp/computwin-minimal.graph --reachability
```

Read `design.json` before changing a project: it declares the top, sources,
library directories, specification files, constraints and parameters. Edit the
Verilog, JSON facts or Tcl requirements, then validate and rebuild. Never fill
missing hardware facts from device names or assumptions.

`inspect` returns the same normalized JSON for a project, its built
directory, and its `model.sqlite` file. Start at `terms.root_term` and look up
that numeric ID in `terms.definitions`. Each definition gives its placement
count as a decimal string. Its ordered `cells` give each local name and child
term ID. Two cells that reference the same term still have distinct paths.
A variant references its base definition and identifies the contexts where it
applies. Context edges use half-open ranges of the parent's cell ordinals.
Physical hierarchy rows and authored order and row facts stay with their
declaring term. The `switches` rows give each switch's path and selected tier,
including `RT_SWITCH_TIER` overrides. In stored row paths, the JSON escape
`\u0001` denotes the owning placement. The producer's `hierarchy_context`
references this catalog with `{"$ref":"#/terms"}`. A conflict in the saved
hierarchy evidence appears in `producer_facts_unavailable`. To read immediate
children of an individual placement, pass its path to the viewer's
`/api/hierarchy/children` endpoint. `info` reports graph statistics.
Keep `model.sqlite` beside its seal at `trust/model.sqlite.json`. A sealed
model can be inspected without the original HDL or elaborator. Archives from the
retired writer keep their original `system-model.json` and `trust/system-model.json`
inspection format. The normalized inspection reports model facts in
`producer_facts`. Its `link_configurations` groups cables by mode, rate and
length, with decimal-string counts per group. A failed fact read gives the
fact name and reason in `producer_facts_unavailable`. Repeated
`physical_route_context` selectors use `coverage: "term_placements"`.
Each class gives its declaring term and first placement, relative selector
and typed binding, and the decimal number of placements it covers.
`pin_count` counts the distinct absolute pins across those classes. Saved findings in
`inspect` have diagnostic authority. Use `validate --require-checked` to
verify a report from the sealed model.

`constrained_net_cables` maps each selector in root coordinates to its cables. When
the design includes supported `current_block` selectors, this fact has a `root`
map and a `blocks` map. Each key in `blocks` is a term ID in `terms.definitions`.
Its selectors and cable paths are relative to that term. Use the same map at
each placement of the term, preserving indexed aliases such as `bus[9]`.
A named selector that leaves a uniquely placed block uses absolute paths
in the `root` map. A repeated export that closes in an enclosing term
uses that term’s relative map. When its wiring closes at the root, it uses
absolute paths there. A fork carries separate alias paths when the saved
wiring proves distinct boundary wires. Distinct local names of one
exported wire keep their own identities. Terminal-free tap cells keep
their selected aliases when the seal retains the exact declared crossings.
A supported root selector set can name an exported net. Its `sets` entry
preserves the authored selector digest. The corresponding `nodes` paths
and cable paths are relative to the term where the selected wire closes.
If a node has `groups`, each group gives one cable list relative to that
closure and a digest under `members`. Follow the member nodes' child
`runs` and local `aliases` to recover every selected name that uses that
cable list. For ranked
stock, every selected member must reach an explicitly ranked request cable
through the saved wiring. The original declaring block and source
occurrence are in `constraint_evaluation`.

`constraint_evaluation` gives the Tcl evaluator profile and version, the
source document digests, and evaluated obligations with their source
occurrences. A block lists its original definition, placement count, and
relative clauses once. `retained_root` indexes the root clauses also used
by the saved check readers.

A root `RT_ROW` selector set keeps its original pattern, digest, and source
occurrences in `constraint_evaluation`. When every member is proved by the
same typed Row's saved rack rows, the term catalog supplies its effective
named hierarchy clauses with the same target identities as individual
declarations.

`fixed_port_aliases` explains named `RT_PHYSICAL_PORT` assertions on fixed
interfaces. Each class identifies the declaring term and placement count.
Its bindings give the authored clause, typed owner, interface, HDL index,
slot position and physical terminal. A scoped owner is relative to the
declaring term. Indexed aliases require a retained HDL range. Earlier seals
without that range report the reason in `producer_facts_unavailable`.

`cable_route_assignments` reports the policy and ordered directed pathway
segments for each assigned cable class. Each class has a representative root
cell chain, a range per level, and a decimal placement count. A range is
`[start, end)` in the parent term's cell order, or `null` for every cell
with the representative's child term. `assignment_count` counts the distinct
assigned cables.

`rack_unit_constraints` reports effective authored `RT_RACK_U` obligations
with their scopes and source origins. For a concrete target, use the class
with the longest matching `cells` suffix under its `term`. Obligation target
and scope are relative to that term's placement. Each class's `instances`
and the overall `target_count` count distinct targets after overlaps merge.

`placement_frame_constraints` reports authored `RT_POSITION_MM`,
`RT_ROTATION_DEG` and `RT_ORIENTATION_AXES` with their scopes and origins.
Values are local to the authoring frame. Positions use millimeters, vertical
turns use microdegrees, and each axis component `[a, b]` gives the exact
number `a + b * phi`. A root clause has no `scope`. A block clause's scope is
relative to the reported term placement. World rack poses reflect the
composed translations and turns of the frames.

Board topology rows in each term show the components with a placement or
explicit no-connect terminals. A placement gives `x_nm`, `y_nm`,
`rotation_udeg` and `side`. No-connect names are the resolved package
terminal names. `reference_designators` rows identify the part and its
designator, with a `board` path relative to the term. An empty board path
means the term itself. For a null path, use the nearest typed board above
the term, or the design scope if it has none. Authored HDL selector names and
source locations remain available in `constraint_evaluation`.

`info`, `ports`, `trace`, `validate`, `analyze` and `simulate` also accept
the `model.sqlite` path printed by `build`. Each reads the same sealed
model as when passed its directory.

`build` writes a single normalized system model, `model.sqlite`. Repeated modules
share their structural definition. Placements and context-specific facts identify
the individual instances. Small designs and the 2 GW design use the same layout.
The `trust/` directory holds the integrity seal and authority record.
`--require-checked` adds a certificate admitted by rebuilding from the sources.
Saved models support source-free checked validation when the reader can
independently derive the complete saved report.

Native validation reports diagnostic evidence. A successful build is not a
proof of checked source refinement. Report warnings, particularly missing
physical cable-reach evidence, rather than hiding them. The CLI's strict
checked-authority option fails closed where that authority is unavailable.

Error messages lead with the root cause on every surface. Text errors print
`Error: <cause>` first and the outer context after it; the `validate --format
json` compile-failure document and `computwin.target-error.v1` messages read
`<cause> (context, outermost first: a; b)`. Act on the first clause.

When `validate --format json` cannot compile a design it prints a
`computwin.authoring-error.v1` document instead of a report. Its `class` says
what to fix: `authoring_error`, `invalid_constraint` and `incomplete_facts`
mean fix the design or its facts; `infeasible` means the authored hard
requirements cannot all hold; `resource_limit` means a configured budget
stopped the run. For `environment_error`, check the host and toolchain.
An invalid `COMPUTWIN_YOSYS` override, an unreadable input or a watchdog
expiry can all cause this class of error. The source-built CLI can use its
embedded Yosys fallback when the override is unset.

Every document carries at least one diagnostic whose message leads with the
cause. An unreadable declared file is named first and referenced by its path
relative to the design. Only that reference omits `sha256` because no bytes
were read. Every other source reference carries the digest of the cited bytes.

The exit status of `validate` is its verdict, the same one every format
reports: exit 0 and `Result: PASS` only when the checks pass (no Error
findings), every `--deny-warning` check has no failed warning, and the
`--require-checked` policy is met. JSON `passed` and validation-report `passed` are that
verdict; a `Result: FAIL` line names each unmet part.

`validate --format json` prints one `computwin.validate-json/v1` document;
its first field is `"format": "computwin.validate-json/v1"`. A failed check's
`recommendation` carries only an `explanation`.

`validate --format validation-report-v1` prints one
`computwin.validation-report/v1` line: the exact finding ledger (every count is
a decimal string) and the run's verdict. `passed` is the verdict: true only
when `checks_passed` (no Error findings), `authority.policy_satisfied` (the
`--require-checked` policy against the `evidence_level` the run produced) and,
when `--deny-warning` was given, `warning_denial.policy_satisfied` all hold.
`warning_denial` is `null` without `--deny-warning`; otherwise it lists the
denied checks and each violated one with its count.

When a design declares power budgets, text `validate` prints a
`Power budgets:` block with one line per budget: used power and cap, the
percent of cap with one decimal rounded up (at most 99.9% while headroom is
left), headroom and the power basis. A
budget using strictly more than 80% of its cap is marked with a warning sign
and `above 80% of cap`; exactly 80% is not. The threshold is a reporting
heuristic, not a hardware rating, and a near-cap budget is still feasible.
`--format json` carries the same rows as `power_budgets` (used, cap,
headroom, `percent_of_cap_tenths`, `near_cap_threshold_percent`, `near_cap`)
beside `isolation_findings` (plane contract violations accepted with
`RT_CONTRACT_SEVERITY warning`). `validate` of a built graph reports the same
budgets and findings as `validate` of its source.

To read the exact members of one reported scope from a sealed SQLite model,
run `computwin inspect MODEL --power-budget SCOPE --member-limit 1000`.
The member limit defaults to 1000. The command returns the basis, used
power and cap, then one row per selected cell with its specification and
power in milliwatts. It reads the first reported placement when a budget
applies to repeated scopes. The model seal and the grouped assessment
are checked before the rows are returned. An older seal without the
membership fact reports that exact membership was not stored.
Each accepted finding is a failed `verify.IsolationIndependence` warning and
each near-cap budget a failed `verify.PowerBudgetNearCap` warning: both are
counted in `summary.failed_warnings` and can be denied with `--deny-warning`.

Fiber links are assessed against the optical loss budget and reach of their two ends
(RT-ARCH-817; vocabulary and arithmetic in the design conventions). Per path class the model
carries the link count, the state (`within_budget`, `over_budget` or `unknown`, never a pass for
unknown), loss, length, budget, reach, margins and the unstated terms; `inspect` serves them as
`optical_budgets`. `build` and `validate` take `--constraints strict|warn`: `strict` (default) fails
when a link is over budget, `warn` records the finding as a warning (printed by `build` and
`validate`, `optical_findings` in `validate --format json`, `optical_budgets.constraints` in the
model) and builds. It governs assessments of a finished model only; constraints that decide the
model always fail.

On a saved physical model, `computwin validate MODEL --format json` includes
`authored_replay`. It counts fixed-port clauses checked against their installed
bindings and cable-failure clauses requiring Lean evidence. Each entry in
`unsupported_clauses` identifies an individual clause by owner, target, rule,
expected value and source location. The engineering findings are in `checks`.

A reachability domain may bound its latency with `RT_MAX_LATENCY_PS` (integer picoseconds, like
`RT_MAX_HOP_COUNT`; RT-ARCH-818). Cables state `propagation_delay`, device modes
`forwarding_latency` and `optic_latency`, passive parts `internal_latency`. The result is
`latency_bounds` in the model (`inspect`): per domain the two furthest terminals, the margin or
shortfall, and one row per path class. A missing figure makes the result unknown, never a pass;
`--constraints strict|warn` applies as for the optical budget (`latency_findings` in `validate
--format json`). `RT_MAX_LATENCY_PATH_SPREAD_PS` bounds, per pair of terminals, the largest latency
minus the smallest over every minimum-hop path (zero means all such paths are equal), and
`RT_MAX_LATENCY_PAIR_SPREAD_PS` bounds the same for the fastest paths of pairs that cross the same
number of switches; both are nonnegative picoseconds, reported (`path_spread`, `pair_spread` per
domain) whenever the domain has any latency property. An unstated figure on a path used by the spread makes the result
unknown. The normalized latency fold estimates work from ordered pairs of terminal groups and
the edge classes on their minimum-hop paths. If the estimate exceeds its budget, the report gives
`not_assessed` and the reason. For an authored spread bound, `strict` rejects that result and
`warn` records a finding. See the [path-spread size guard](contracts/verilog-design-conventions.md#latency-spread-size-guard).

Every `--format` (validate, diff, delta, change log) is parsed by the
argument parser: values are case-insensitive, `human` is an alias of `text`,
and an unknown value is a usage error (exit 2) that prints no output. When a
design does not compile, every machine format (`json`,
`validation-report-v1`) prints the authoring-error document.

### Validate switch resilience

To test whether a fabric survives the removal of any one switch, build the design and
run the two opt-in checks against its saved model:

```sh
computwin build examples/designs/designer-shuffle/design.v -o /tmp/designer-shuffle.graph
computwin validate /tmp/designer-shuffle.graph/model.sqlite --format json \
  --checks graph.fabric_only_n_minus_1_resilience,graph.fabric_only_n_minus_1_per_nic_resilience
```

The per-device check lets a device use any surviving NIC to reach its peers in the domain.
The per-NIC check requires each NIC to retain its paths. For this example, both checks
report `switches_tested: 10` and `failed_switches: 4`. Expect a failing validation exit
status. The JSON findings identify the switch removals and their reachability witnesses.

## Query a target for code development

For runnable queries against real architecture families, use the
[public machine guide](../examples/showcase/README.md). In the
[LUMI-G example](../examples/designs/lumi-g-group/README.md), use
`connections` on a module's adapter to obtain the exact fabric port
before asking `reach` for a witness. The
[Python example](../examples/showcase/node_resources.py) resolves a component
under its exact owner, follows paginated results and keeps unknown capacities
visible. The [placement example](../examples/designs/cray-ex-cabinets/README.md)
groups a cabinet's devices by their captured chassis and counts compute slots.
The [stencil comparison](../examples/showcase/README.md#map-a-periodic-stencil)
reads the installed neighbors in a frozen session and verifies the snapshot
before printing its proposed rank map.
The [Node example](../examples/designs/cray-1-vector/stride.mjs)
reads one target snapshot before evaluating memory access patterns.

Use the compact target summary to see model identity and modeled counts:
`target describe` without `--json` prints the identity, authority, runtime
state, the stand-in and omission lines and one line per hardware group with
its count. `target brief` and `target guide` print one compact screen the same
way (no null facts, no specifications, no evidence references); everything they
hold is in `--json`. Device paths in every `target` output use the `/` spelling
that `target inspect`, `target query`, `trace` and `ports` accept. For larger data, export selected native records to a file and read the receipt rather
than putting the records in the agent context:

```sh
computwin target describe /tmp/computwin-minimal.graph --json
computwin target brief /tmp/computwin-minimal.graph --json
computwin target export /tmp/computwin-minimal.graph --kind device --kind relation --output /tmp/computwin-target.jsonl
```

For a complete scoped read, use one-shot queries or inspect an exact identity:

```sh
computwin target query /tmp/computwin-minimal.graph --operation list --arguments '{"kinds":["device"],"page_size":100}' --json
computwin target inspect /tmp/computwin-minimal.graph --entity '{"kind":"device","path":"EXACT_DEVICE_PATH"}' --json
```

Replace `EXACT_DEVICE_PATH` with an identity returned by the list operation;
labels and prefixes are not selectors. `query` supports `list`, `inspect`,
`connections`, `dependencies` and `validate` with the existing development-v1 argument
shapes. The command supplies its actual captured snapshot and contract version;
arguments must not supply `snapshot` or `contract_version`. Without `--json`,
both commands print a compact human form (a cable list shows each cable's endpoints, medium and length; a device's connections one line per relation; a cable and a conductor inside a device, such as a board trace, a bus bar or a rail, are each one line with both ends, medium and id, and the header names the entity at every scale, RT-ARCH-799); `--json` emits the complete reply as compact JSON. In `target session` every request line is one JSON object with `protocol_version`, `id`, `operation` and `arguments`; `computwin target session --help` shows one that runs as printed, and the queries need `contract_version` and the ready line's `target.snapshot` inside `arguments`.

### Caller context

What the model does not know (the instruction set, the toolchain, the memory interface, how the
nodes communicate) the caller can hand in as one JSON document, in a file:

```json
{"format":"computwin.caller-context.v1","isa":"rv32i","os":"bare metal","toolchain":"clang 17",
 "memory_interface":"memory-mapped, 32-bit","communication":"message passing"}
```

`computwin target guide MODEL --context FILE` and `computwin target query MODEL --operation OP
--context FILE` (in a session, supply `context` in the arguments)
return it as `caller_context`: `supplied_by: caller`, `verified: false`, the document, its `sha256`
(keys sorted, no whitespace) and `contradictions`. The compact guide prints it under `Caller
context (supplied by the caller, unverified; sha256:...)`. Every field but `format` is optional and
unknown fields are rejected. The document is never merged into model facts: no model field, count
or digest changes with it, and the runtime stays unknown until a verified runtime contract says
otherwise. A claim that disagrees with a model fact of the same answer (the ISA of a validated
runtime contract) is listed with the model's value and `resolution: model_fact_stands`. The
first-use session in the [quickstart](quickstart.md#first-use-by-a-coding-agent) runs these
commands as written.

One-shot commands cannot resume a cursor from another process: cursors belong
to the session that created them. They reject a `cursor` argument. If a query
needs another page, it fails with nonzero status and no result on stdout rather
than printing a partial page or an unusable cursor. Narrow the selection, choose
a suitable `page_size`, use `target session` for cursor paging, or export bulk
records to a file. A one-shot command's materialized evidence lives in a
temporary session directory that is deleted when the command exits. Without
`--evidence-output`, every reference to it in a one-shot reply (`describe`,
`inspect`, `query`, `brief`, `guide`) is location-free:
`"evidence": "materialized"` with its `sha256` and `materialized.*` selector,
and no `uri`; `-v` logs a notice saying so. Every `uri` the reply carries names a file that
still exists (the model). Pass `--evidence-output PATH` (a new path) to
`target inspect` or `target query` to publish that evidence at PATH instead:
every source reference in the reply then names PATH's `file:` URI or the model
file, and the command logs `target evidence_bytes=N` on stderr. The caller
owns the file and its cleanup. The evidence is the same for every one-shot
command on one model, so a copy published by one resolves another's
location-free references with the same digest.

Exports are versioned JSON-lines files. The receipt identifies the model
snapshot, selected kinds, record and byte counts, and SHA-256 digest. Each export
also publishes evidence at `<output>.evidence.json` for a materialized session.
For a sealed term model, it publishes the verified model database at
`<output>.evidence.sqlite`. A term export reads the selected entities and relations
from stored placements and cable routes. It writes complete records in canonical
order without constructing a flat graph. The receipt's `evidence` object
names the copy's path, `file:` URI, byte count and digest. Exported records cite
that evidence by digest (`"evidence": "materialized"`, with no `uri`). Only the
receipt names the output and evidence paths. Records use sorted object keys, so
exporting the same model and kinds gives identical bytes at different output
paths. The export refuses to overwrite either file and names the blocking path.
Remove that file or choose another output path. A `relation` row describes
native connectivity. A messaging API requires separate evidence. Unknown hardware
and runtime facts remain unknown. The brief groups modeled hardware and identifies
source evidence. It explicitly reports runtime semantics as unknown until a
verified runtime contract is supplied; it is not a complete target
programming guide.

Materialized evidence references in a `target session` belong to the session
and disappear when it closes. To keep the exact evidence associated with a
one-shot brief, choose a new output path on a volume with enough space:

```sh
computwin target brief /tmp/computwin-minimal.graph --json --evidence-output /tmp/computwin-evidence.json
```

The brief's `evidence` receipt maps its original session URI to the saved file
and records its snapshot fingerprint, byte count and SHA-256 digest. The caller
owns that file and its cleanup. Check the receipt against the brief's snapshot
and source reference, then verify the saved bytes before using a selector. The
artifact is written to the selected file, not embedded in the brief. A receipt
does not authenticate a reference supplied by an untrusted source.

For custom analysis, install `python/computwin_topology` in the host Python
environment and keep one session open while making queries or writing exports:

```python
from computwin_topology.target import TargetSession

with TargetSession('/tmp/computwin-minimal.graph', executable='./target/debug/computwin') as target:
    summary = target.describe()
    brief = target.brief()
    page = target.query('list', page_size=100)
    receipt = target.export(['device', 'relation'], '/tmp/selected-target.jsonl')
```

The SDK uses the CLI process and checks snapshot identity. It does not run on
the target chip. Process bulk artifacts with
code; report compact conclusions, unknowns and relevant evidence to the agent.

`computwin target guide <model> --json` and `target.guide()` return a compact
programming guide. Without a verified runtime contract, the guide marks runtime
semantics unknown and does not invent build or execution commands. For the
modeled RISC-V hall's functional Life demo, request its named contract:

```sh
computwin target guide /tmp/life-hall.graph/model.sqlite --runtime-contract riscv-hall-life-v1 --json
```

Or call `target.guide(runtime_contract='riscv-hall-life-v1')` in a Python
session. The guide checks the selected model against the pinned profile and
chip contract and returns their identities alongside the snapshot. It provides
RV32I memory and execution details and the existing demo build, capture and run
commands. The backend is functional simulation with host-mediated transport;
it does not establish physical execution or timing. Firmware images are not
supplied to this guide and are validated separately by the Life runner. To build
and run a newly authored program on one complete modeled chip, follow the
[generic program instructions](../examples/workloads/riscv-life/GENERIC.md).
The guide and SDK use `computwin.target-programming-guide.v1` with numeric
version 1; the SDK and Life runner reject any other identity. For a
model with explicitly declared cuts, pass `--declared-cuts /path/to/cuts.json`
or the SDK's `declared_cuts` argument; the guide includes the file's SHA-256.

A `target` command accepts the built graph directory or the path to its model file.
For a detached term model, keep `model.sqlite` and `trust/model.sqlite.json`
together in the same directory structure. The saved pair opens without the HDL
inputs or the elaborator.

A sealed term model (`model.sqlite`) is read as terms at any size. An entity
is found down its cell chain, and a list pages by address (the
cursor names an address, so resuming costs the depth), and a reply's `source_refs` name
the sealed model with the selector `{collection: "term.<table>", index: <row key>, path:
<address>}`. Lists sort by kind and then by the identity's natural address order. A
missing part can suggest matching paths from the verified sealed cells, even when the
expanded graph is absent.

Rust clients open a normalized database with
`fabric_dev_context::resolve::resolve_machine`, which returns a `TermSession`.
Use `session.machine()` to page entities or look up a placement. The lower-level
`native::decode_native` opens a `TermMachine` from captured database and seal bytes.
Clients opening `system-model.json` from the retired writer use
`resolve::resolve_archive`. A directory containing both formats selects the SQLite
publication, including when its seal is present and its database is missing.

For an archive from the retired writer, `target` builds a cache at `<graph>/query-index/`.
The first `target` command on that archive builds the index and
writes it; later commands and sessions read it, which opens a hyperscale model in
seconds instead of minutes. `list`, `connections`, `dependencies`, `describe` and
`brief` are answered from the index without decoding the model; `inspect`, `export`
and `guide` decode it on first use. The index is bound to the sealed model, its seal
and this build of the engine, and carries its own checksum. An index that does not
match, or is damaged, is never used: the command rebuilds it, replaces it and says
why on stderr (`query index rebuilt: ...`). A model directory that cannot be written
opens without an index. `COMPUTWIN_QUERY_INDEX=off` ignores the index and writes
none; `COMPUTWIN_QUERY_INDEX=verify` also rebuilds everything from the model and
refuses an index that differs. The index changes how fast a command opens, never what
it prints. The cache can be deleted and rebuilt.

For repeated local queries, `computwin target session <model> --frozen` opts into
a captured snapshot. Its ready response reports `snapshot_mode: "frozen"`.
Queries describe the retained snapshot without checking whether source files
changed since capture. Send a `verify` request at an integrity
boundary; if the model, seal or evidence changed, verification fails and the
session becomes stale. Exports check integrity before publication. The default
session mode remains strict and checks source freshness for each query: before
the query it checks file identity, size and directory membership, and after it
re-hashes the source and evidence bytes before replying. Frozen
mode requires a platform with native file identity checks. Evidence
references are not proof of current on-disk bytes until verification succeeds.
The local target-session JSON-lines envelope uses `protocol_version: 1` for
ready messages, requests and replies. Any other version is rejected, with no
fallback. A request line with a duplicate or
unknown envelope key, or that is not one JSON object, gets an `INVALID_ARGUMENT`
reply with `id: null`, and the session stays open. The enclosed development query
payloads use contract version 1 and are decoded exactly as one-shot queries and
the target session decode them: duplicate keys are rejected and integral spellings such as
`2.0` are integers. Selected exports return a
`computwin.target-export-jsonl.v1` receipt with numeric version 1 and
`query_contract_version`, the development query contract that every exported
record follows. Evidence exports return
`computwin.target-evidence.v1` receipts with numeric version 1. Both live and
offline SDK verification reject any other identity.

`target brief --json` and SDK/session `brief` return
`computwin.target-programming-brief.v1` (numeric version 1); the SDK rejects any other identity.
The description, brief and both receipts have JSON Schemas in
`contracts/development/v1/` (`target-*.schema.json`); CompuTwin checks each
document against its schema before returning it.
`target describe --json` and SDK/session `describe` return
`computwin.target-description.v1` with numeric `version: 1` and
`query_contract_version: 1`. The description includes grouped model-derived
hardware facts, representative evidence references, and explicit unknown runtime
state; default CLI output presents these facts readably. When any component
(device, rack, cable or rack equipment) carries authored stand-ins, the description
has a top-level `stand_ins` summary: entry, instance-fact, component and
specification counts, then per specification its instance count and each
authored selector with its concrete facts (pointer, display path, authored
value), the real part and the reason. Default output prints the same lines as
`computwin validate`, and `target inspect` lists a component's own stand-ins
under `detail.stand_ins`. Those values substitute for parts CompuTwin cannot
express; never treat them as known hardware facts. Every inspected property a
stand-in covers reports `state: "stand_in"` (with its value, evidence and a
`stand_in` object naming the selector, the expanded fact pointer, the real part
and the reason) instead of `known`; a whole-component stand-in covers every
specification-derived property, while the model's own record identity
(rack, placement, hierarchy and specification identity) stays known. In
`hardware_groups` (describe, brief and guide), a group whose specification carries stand-ins has
`specification.state: "stand_in"` with the same id, digest and definition a
known one has. Likewise a top-level
`omissions` summary (per-specification entries and per-part `totals`) and
`detail.omissions` name real parts the model leaves out; add them to any count
of the physical system. The description and the brief (CLI and session) also
carry `isolation_findings`, the plane contract violations the design accepted with
`RT_CONTRACT_SEVERITY warning`, and `power_budgets`, one row per authored
budget with used power, cap, headroom, `percent_of_cap_tenths`,
`near_cap_threshold_percent` and `near_cap`; both are the rows
`validate --format json` reports, and each is present only when non-empty.
Default `target describe` prints them after the stand-in and omission lines,
as `validate` does. Racks are entities too: list them with
`{"kinds":["rack"]}`, inspect `{"kind":"rack","path":<rack id>}` for their
stand-ins and omissions, and export them with `--kind rack`.
A list's
`hierarchy_scope` (an exact captured row, rack or other scope identity) selects
devices, racks, panels and rack equipment inside that scope; ports and cables
use their exact owner filter instead.
A rack is a transparent container: its specification states what it is (kind, facts, geometry)
and declares no terminals or interfaces, so a rack lists no ports of its own; the ports of
the design are the terminals of the parts inside it, reached through the rack's wires. Physical
structure is containment, the connection graph runs between part terminals through cables, and a
container is never a node of that graph. A rack specification that declares terminals is an error;
a rack port bit that reaches nothing, or more than one terminal, inside the rack is an error.

A part's properties come back in the list page too (RT-812). `list` with
`{"kinds":["internal_component"],"include_properties":true}` adds `properties` and
`evidence` to each item: the object `inspect` serves for that entity, entry for
entry, with an `evidence` array its `evidence_index` values point into. That array holds
only the entries the item's returned properties reference, in the order inspect's array
first uses them, with each `evidence_index` renumbered to match, so a property resolves to
the same evidence record as in `inspect` though the index number can differ; an item whose
properties reference no evidence has no `evidence`. It works for every
kind and pages like any list; the page byte budget counts the added bytes, so a page
holds fewer items. The full specification JSON (`specification`) is the one entry left
out, because many parts share a specification: each item carries `specification_id`
and `specification_sha256`, and `"properties":["specification"]` returns the text.
`properties` (needs `include_properties: true`) keeps only the names listed, such as
`["specification_id","footprint","placement_x_mm","placement_y_mm","placement_rotation_deg","placement_side"]`;
a name that no listed entity serves is absent from every item, not an error.

Board facts and nets come back in one request each, not one `inspect` per
terminal (RT-ARCH-812). `list` with `{"no_connect":true}` returns exactly the
terminals declared `RT_NO_CONNECT`, as `internal_port` entities (owner path,
component id, port) in canonical order and paged like any list; `kinds`, if given,
must be `["internal_port"]`, and `false` is the same as leaving it out. A net is a
declared reachability domain (`create_network_domain` with
`RT_REACHABILITY_TERMINALS`; on a board, one per net of two or more pads), so
`{"kinds":["reachability_domain"]}` lists them by name, each with its
`member_count`, sorted by name. The names carry the prefix the model adds
(`domain:net_GND`); take the identity from the list. `inspect` of
`{"kind":"reachability_domain","name":NAME}` returns `members`, the domain's
terminal paths (`board/U1/2`: owner, component, pin), sorted, with the
`member_count` property. A domain has no connections, and a design that declares
none lists none; the implicit global scope has no name and is not listed. A
pcbmodel net's forwarding junction is an `internal_component` of the owning
board and stays listable as one. `export --kind reachability_domain` writes the
detail records. Cable assemblies
are inspectable as `{"kind":"cable","id":...}`. `connections` on an assembly,
on a port one of its terminals lands on, or on that port's device returns one
`cable_assembly` relation listing every terminal with its role and state; a
mated terminal keeps its authored bind and lane port paths and names each
resolved port (null when a path is not one port entity, such as a panel face). A `branch` or
`merge_input` terminal also carries `common_lane`: `index`, the zero-based lane of the common end
it carries, and `lane_port_path`, that lane's port path when the common end is mated. Session-ready metadata
remains the development resolve payload. The SDK rejects resolve-only
descriptions and any other description version. Evidence references owned by
a session expire when it closes; preserve evidence explicitly for later use.

Every error reply carries `error.code` and `error.message`. The SDK
raises `TargetError` with that code on `.code` while preserving the message and
exception type. Locally detected transport failures have no server code. JSON
one-shot commands keep failed stdout empty and exit nonzero; their final stderr
line is a `computwin.target-error.v1` JSON object with `version: 1`, `status: error`
and the same typed error fields. Default readable commands print the code and
message on stderr. Argument-parser usage errors retain normal exit-2 diagnostics.
Codes come from typed input/query/session causes, never from message text.
`INTERNAL` means CompuTwin's own output failed its query contract: a CompuTwin
defect, not an input problem, and not retryable. `INVALID_ARGUMENT` means the
caller's own arguments are wrong (for example `--declared-cuts` without a
runtime contract, or an export output that already exists, named by path).
`CONTRACT_UNSUPPORTED` means the target cannot satisfy the requested runtime
contract, and the message names what the target lacks. `SOURCE_NOT_FOUND`
names the model path it looked for. Messages lead with the root cause, then
the context from outermost inward. Other unclassified failures use
`RESOLUTION_FAILED`.

The CLI processes requests serially. Native callers sharing a session must
finish outstanding reads before treating verification as a boundary: a read
that began before a failed verification may still return the captured snapshot.
Reads started after that failure reject the stale session.

## Save a workspace

```sh
computwin design examples/designs/minimal-leaf-spine/design.v -w /tmp/computwin.workspace
computwin change log -w /tmp/computwin.workspace --format json
computwin artifacts -w /tmp/computwin.workspace -o /tmp/computwin-artifacts
computwin verify-artifacts --workspace /tmp/computwin.workspace /tmp/computwin-artifacts
```

Workspace metadata is `workspace.json`. Desired state retains the complete
native model and integrity companion. History preserves chip facts and internal
links as well as external cables. A fact-only edit can create a revision even
when the cable delta is empty. Repeating unchanged input does not create a new
revision. A timeline in any other format is rejected without migration; save the design
into a new workspace.

Each revision is recorded in the timeline (HEAD-desired) before the model, and
then its seal, are rewritten. If a save stops before the model is replaced, the
previous model stays current: commands read it, and `design`, `change apply` and
`change revert` report that it diverges from HEAD-desired until `capture`
records it. If a save stops after the model is replaced but before its seal, or
before a first save wrote either file, commands read the recorded revision, and
the next `design`, `change apply` or `change revert` rewrites both files. A
model whose seal is missing or does not match is accepted only when it is
byte-identical to the recorded revision; anything else is rejected. The
timeline index, the audit log and the observed and plan slots are not one
crash-atomic transaction, so keep the entire workspace together.

## Observe and reconcile

`gather` records observed CSV or NetBox data separately from desired state.
Each CSV row needs a physical medium: a `medium` column (`fiber` or `copper`),
or `--medium` for rows without one. Custom headers use a JSON field map;
parts and price lists are JSON or CSV. A JSON `unit_price` is an exact decimal
string (`"unit_price": "55.99"`, as in
`examples/references/parts/parts_reference.json`); a JSON number with a
fraction is refused, whole numbers may stay integers. Exact desired inventory can supply device
classification for known owners; unfamiliar devices need explicit metadata.
Never infer device kind or dimensions from a name.

NetBox observations need an explicit identity map, because NetBox object IDs
never equal design paths. `gather --provider netbox --url URL --token TOKEN
--netbox-map map.json` keys every observed device and port by the design path
the map gives. The map is JSON in the format `computwin.netbox-map/v1`, and any
other version or a map with an unknown field is refused:

```json
{
  "format": "computwin.netbox-map/v1",
  "decommissioning_cables": "exclude",
  "excluded_termination_types": ["dcim.powerport", "dcim.poweroutlet"],
  "devices": [{"netbox_id": 5, "design_path": "leaf_a"}],
  "ports": [{"object_type": "dcim.interface", "netbox_id": 50, "design_path": "leaf_a/p8"}],
  "cable_types": [{"cable_type": "mmf-om4", "connector_type": "LcDuplex", "medium": "fiber"}]
}
```

`format`, `devices` and `ports` are required. A port's `object_type` is
`dcim.interface`, `dcim.frontport` or `dcim.rearport`. Every device and port on
a gathered cable must be in the map, and every design path must exist in the
workspace's design, or gather stops and names each problem; nothing is saved.
Device class and tier come from the design, never from a NetBox role or name.
`cable_types` gives a connector type and medium for a NetBox cable-type value;
a cable type left out stays unknown. The NetBox cable and port IDs stay in each
observed link's evidence. NetBox cables with status `planned` are counted and
not gathered. A `decommissioning` cable stops gather unless
`decommissioning_cables` is `include` or `exclude`, and an unknown status
always stops it. `excluded_termination_types` is empty unless you author it;
it may list only `dcim.powerport`, `dcim.poweroutlet`, `dcim.powerfeed`,
`dcim.consoleport` and `dcim.consoleserverport`, and cables ending on those are
counted and not gathered. Any other termination type stops gather. Gather
prints these counts. The map itself is JSON only.

To draft the map, run `gather --provider netbox --url URL --token TOKEN
--propose-map proposal.json`. It writes a new file (it never overwrites one)
and gathers nothing. The `computwin.netbox-map-proposal/v1` document has three
parts. `map` holds exact matches only: a NetBox device named exactly like a
design device path, and an interface named exactly like a design port path or
its tail after the device path. `suggestions` holds normalized and inferred
matches, each with its match kind, confidence and ranked candidates; the
candidates report the class and tier the design gives them, and name tokens
only rank them. `unresolved` lists devices, ports, cables and cable types with
no candidate or that need your decision (for example each cable type's
connector and medium). Review the proposal, move the suggestions you accept
into `map`, add `cable_types` and any policy fields, and save the `map` object
as its own file for `--netbox-map`. `gather` rejects a proposal file by its
format.

NetBox REST payloads are read as the NetBox 4.x API documents them: choice
fields such as the length unit, cable type and status are `{value, label}`
objects (a bare string is read as the value), and a device name may be null.
These shapes have not been checked against a live NetBox instance.

Device metadata for `gather --devices` and `diff --devices` is a JSON file in
the format `computwin.cutsheet-devices/v1` (YAML is refused), as in
`examples/cutsheets/sample_devices.json`:

```json
{
  "format": "computwin.cutsheet-devices/v1",
  "switch_tiers": ["leaf", "spine"],
  "devices": [
    {"name": "leaf-01", "type": "switch", "tier": "leaf", "height_u": 1},
    {"name": "node-01", "type": "compute"}
  ]
}
```

`format` and `devices` are required. Each device names a cut-sheet endpoint
device (`name`) and its `type`: `compute`, `switch` (with a non-empty `tier`)
or `patch_panel` (`panel` is accepted too). Only a switch carries a `tier`.
`height_u` is an optional positive rack-unit height, and `switch_tiers` an
optional ordering of the tier names. Unknown fields, duplicate names and a
device with no cut-sheet endpoint are refused.

Cut-sheet import policy is authored on the command line, for `gather` and
`diff` alike. A row with status `decommissioned` stops the import unless
`--decommissioned exclude` (drop and report it) or `--decommissioned include`
(import it as a cable) is given; this mirrors the NetBox map's
`decommissioning_cables`. A row with status `planned` (a cable not installed
yet) stops it the same way unless `--planned exclude` or `--planned include` is
given; `exclude` is what the NetBox path does (it counts planned cables and
does not gather them). `--panels
PANELS.JSON` loads a `computwin.cutsheet-panels/v1` panel contract (panel
identity, faces, capacities, wiring and port-to-position bindings, as in
`examples/cutsheets/sample_cutsheet_panels.panels.json`), and the import fails
on any panel row it does not cover. The import prints how many rows were
gathered, planned (imported or excluded), excluded as decommissioned or blank, which columns were
ignored and, with a contract, the panels and face bindings; `--dispositions-out
FILE` writes the same account as `computwin.cutsheet-dispositions/v1` JSON
(`diff` accepts it only when exactly one input is a CSV). `diff` prints the
account on stderr.

### Constraints per module: `current_block`

A design with many placements of one module (a rack in every row of every hall) states its
constraints once, in `constraints.tcl`, with `current_block <module> { body }` (RT-ARCH-814). The body
runs once per distinct parameterization of the module, with paths relative to the block, and the
build repeats it over every placement:

```text
current_block hs_compute_rack {
    set_property RT_RACK_U 28 [get_cells panel]
}
current_block hs_row {
    set_property RT_POSITION_MM [list 600 0 0] [get_cells {computes[1]/unit}]
}
```

- At the top level, `get_cells {rack/servers[1]/host}` selects that one instance from the design root. Inside `current_block rack`, `get_cells {servers[1]/host}` selects the corresponding instance relative to each rack. Verilog parameters determine the elaborated instances that Tcl can select.
- Exact selectors reach any depth below the block (`rows[3]/row/racks[1]/unit`); `-glob` and
  `-regexp` match the block's own level only, as SDC patterns do without `-hierarchical`. Count what
  a child holds from the block that owns it, or probe exact paths until `get_cells` is empty.
- `RT_POSITION_MM` in a block is relative to that block (a rack in its row, a row in the hall, a hall
  in the floor); a position on a cell that is not a rack is a frame and places nothing itself. A
  clause outside a block is absolute.
- `RT_ROTATION_DEG` turns a cell's frame about the vertical axis, counter-clockwise seen from above,
  in decimal degrees (`set_property RT_ROTATION_DEG 22.5 [get_cells {hall[3]}]`). A frame is "turn,
  then move" in the frame of the block that wrote it, so one hall term placed 16 times around a
  ring takes its position and turn per placement from its parent block. Quarter turns are exact and
  turn a row's rack facing with the rack; other angles are allowed where no rack facing, authored
  connector position or fixed route sits below the frame ("only quarter turns are supported above
  authored face geometry" otherwise). Racks round once, at the end of the chain, to the nearest
  millimeter (ties away from zero); a rack records its `rotation_udeg`.
- `RT_ORIENTATION_AXES` turns a cell's frame in three dimensions: it names where the cell's own `+x`
  and `+y` point in the block's frame, as `{x {1 0 0} y {0 1 0}}`; a component is an integer or a
  pair `{a b}` meaning `a + b*phi` (`phi` the golden ratio), so `{0 {1 1} {0 1}}` is
  `(0, 1 + phi, phi)`. The two vectors must be exactly orthogonal (the engine checks, never fixes);
  `z` is their cross product. It is a frame like `RT_ROTATION_DEG` (turn, then move, relative to the
  block) and excludes it on one cell. Racks that a frame with axes turned store a 3 x 3
  `orientation`; a rack facing, an authored connector position, a fixed route or a rack envelope
  below such a frame is refused ("RT-ARCH-820 stage b"). See `examples/designs/oriented-frames`
  (32 pods on the faces of a buckyball).
- `[current_block]` inside a body is the block itself, usable as a value (`RT_ROW [current_block]`).
- A domain created in a block is named `<scope path>:<local name>` in the model
  (`DC/HALL:plane0`, listed as `domain:DC%2FHALL:plane0`), and a domain may include the domains of
  scopes below it (`get_domains {rows[0]/row:plane0}`): `RT_REACHABILITY_TERMINALS` takes pins and
  such references together. An included domain is a piece, not a domain of its own. A domain is
  owned by the deepest scope that holds all its terminals.
- An error or an obligation inside a body names the line of its command in the body.

The full rules are in the [design conventions](contracts/verilog-design-conventions.md#module-scoped-constraints-current_block).
`examples/designs/hyperscale-200mw/constraints.tcl` and
`tests/fixtures/verilog/hyperscale-2gw/constraints.tcl` are written this way.

### Generate a cut sheet from a design

Save the design to a workspace, then export its cable schedule and BOM.

```sh
computwin design examples/designs/binary-cable-shuffle/design.v -w /tmp/shuffle.workspace
computwin artifacts -w /tmp/shuffle.workspace --cable-schedule --bom -o /tmp/shuffle-cutsheet
computwin verify-artifacts --workspace /tmp/shuffle.workspace /tmp/shuffle-cutsheet
```

For a saved design, pass its sealed `model.sqlite` or its build directory
to the same `computwin design` command. Keep `trust/` beside the database.
Export and verification work after removing the Verilog sources.

Read `cable_schedule.csv` for cable IDs, connector faces, end labels,
connector types, strand counts and lengths. A mapped cable gets one row
for its two physical faces. The sealed manufacturing bundle preserves its
position map and the installed orientation at each placement. Keep the
CSV, `manufacturing.v1.json`, sealed model and manifest together.
`computwin import-manufacturing` verifies this complete set to recover the
exact design. Use `gather` with a separately collected observation CSV.

Mapped binary cables use the manufacturing schedule and BOM bundle for cut
sheets. `render-artifacts` requests labels, face sheets and work orders and
refuses that combination on a mapped design. Use the command above for its
cut sheet, `artifacts --bom` for its BOM, or `costed-bom` for a priced BOM.

### Import source observations

Use `computwin import` to check a provider, preview inventory changes and apply a reviewed selection to an editable design. The offline walkthrough covers open ports, cross-source identity mapping and adding an evidenced cable. [Inventory plugin kit](../examples/import-kit/README.md)

### Start a design from a cut sheet

`computwin init DIR --from-cutsheet SHEET.csv` writes the first design of an
existing datacenter as ordinary source (RT-ARCH-813): `design.v` with one
instance per device and one link instance per cable row (flat), `design.json`,
`specifications.json`, `constraints.tcl` and `TODO.md`. After it runs the Verilog
is the source; nothing re-imports over your edits, and `init` never overwrites.
It takes the import policy above (`--decommissioned`, `--planned`,
`--ignore-column`, `--medium`, `--dispositions-out`); `--panels` is not
supported.

```sh
computwin init hall --from-cutsheet examples/cutsheets/datacenter/leaf-spine-hall.csv \
  --devices examples/cutsheets/datacenter/leaf-spine-hall.devices.json \
  --bind examples/cutsheets/datacenter/leaf-spine-hall.bindings.json
computwin validate hall/design.v
computwin diff hall/design.v examples/cutsheets/datacenter/leaf-spine-hall.csv \
  --local-port-names --wiring-only \
  --devices examples/cutsheets/datacenter/leaf-spine-hall.devices.json
```

Nothing is inferred. A device's class comes only from `--devices` or from the
specification `--bind` gives it; any other device is a stand-in stub whose class
is listed as unresolved in `TODO.md` (its stub is a `computer` placeholder, so
`validate` reports reachability as if it were one). Every device and cable
without a bound specification becomes a stub in `specifications.json`, marked
stand-in as a whole component, with ports only for the terminals a cable uses
and the sheet's port name as the terminal name. `--bind BINDINGS.json`
(`computwin.cutsheet-bindings/v1`: `specifications` files and `devices` entries
of `names` and a `specification` id, as in
`examples/cutsheets/datacenter/leaf-spine-hall.bindings.json`) binds devices to
existing leaf specifications, whose `faceplate_numbering` resolves the sheet's
labels (`swp33s1`) to terminals exactly; a label the numbering lacks, or a
specification with no numbering, rejects the import. Cut-sheet port names are
local to their device, so the same label may recur on every switch. The rack
and U columns (`a_rack`, `a_u`, `b_rack`, `b_u`) and label columns (`a_label`,
`b_label`, `a_faceplate`, `b_faceplate`) are consumed without `--ignore-column`:
the placement is recorded as notes in `constraints.tcl`, since `RT_RACK_U` needs
a rack specification the sheet does not give. `TODO.md` lists the stand-in
specifications to fill, unresolved classes, ports still to map, and what a cable
sheet never carries (power, management, planes and contracts, containment).

A cut sheet states a connector per end (RT-ARCH-974): the columns `connector_a` and
`connector_b` name the connector of the cable's A end and B end (`connector_type` is no
longer a column: a sheet that carries it is refused with "the cut sheet names one connector
for a cable: name the connector of each end in `connector_a` and `connector_b`"). The
spellings `a_connector`, `a_side_connector`, `side_a_connector`, `connector_type_a`,
`a_connector_type`, `source_connector` and `src_connector` resolve to `connector_a`, and
`b_connector`, `b_side_connector`, `side_b_connector`, `connector_type_b`,
`b_connector_type`, `dest_connector`, `dst_connector` and `destination_connector` to
`connector_b`; a custom header maps with `--map` or a field map to one of the two. The
cut-sheet importer (`init --from-cutsheet`, `gather`, `plan`) builds one connector per cable
segment, so a row whose two ends differ is refused by name. The `cable_schedule.csv` of
`artifacts` writes the same two columns.

`diff --local-port-names` is the oracle for the finished design: it reads each
sheet port name as `DEVICE/PORT`, resolved through the design's faceplate
numbering where its specification has one, so a design and its own sheet differ
in nothing, and refactoring the flat Verilog into modules can be checked against
the sheet. `--wiring-only` accepts sheet devices with no `--devices` entry,
because the class of a device is not a wiring fact. Sheet device names must equal
the design's top-level instance names until a refactoring moves them (a later
step).

`plan` compares desired and observed external physical cables. Approval records
bind the exact desired state, observation and comparison settings. Regenerate
and approve the plan after either input changes before producing work orders.
`diff` compares external cables between two Verilog projects, sealed term models,
or cut sheets. A saved operand can be `model.sqlite` or its directory, with the
matching `trust/model.sqlite.json`. Either side can use the sealed pair alone,
including the design used by `--local-port-names`. In `diff --format json` (and in saved plans), a `Missing` or
`Unexpected` diff that shares a port with a diff of the other kind, such as one
half of two swapped cables, lists those diffs in `related` as
`{"kind": "missing" | "unexpected", "src", "dst", "port"}`, where `port` is the
shared port; the field is absent when nothing is related. Chip populations and internal links are outside this projection.
See the site's [observation guide](site/cli/docs/samples/cutsheets.md).

### Try a local observation exercise

First run the workspace save and artifact export in the CLI guide. This copies
its exported cable schedule into a **synthetic observation** so you can learn
reconciliation without claiming that installed cables were surveyed. Run from
the repository root:

```sh
python3 - <<'PYTHON'
import csv
import json

with open('/tmp/computwin-artifacts/cable_schedule.csv') as source:
    rows = list(csv.reader(source))
rows[0][0] = 'circuit'
with open('/tmp/computwin-observed.csv', 'w', newline='') as target:
    csv.writer(target).writerows(rows)
with open('/tmp/computwin-fields.json', 'w') as target:
    json.dump({'field_map': {'circuit': 'cable_id'}}, target)
PYTHON
computwin gather /tmp/computwin-observed.csv --provider csv --field-map-file /tmp/computwin-fields.json -w /tmp/computwin.workspace
computwin plan -w /tmp/computwin.workspace --approve
computwin render-artifacts -w /tmp/computwin.workspace -o /tmp/computwin-rendered
computwin verify-artifacts --workspace /tmp/computwin.workspace /tmp/computwin-rendered
```

The JSON object maps the renamed `circuit` header to `cable_id`. Other headers
retain their canonical names. The schedule's `medium` column gives each row
its medium, so `--medium` is not needed. The end-label and rack/U columns are
not cut-sheet fields; `gather` recognizes them as the exported schedule's own
and records them as ignored. Any other unknown header still fails unless
`--ignore-column` names it. This exercise explicitly approves a local plan
for artifact generation; it provides no organizational or field-work approval.
For real reconciliation, replace the synthetic CSV with independently collected
observations and review the plan before approving it.

## Command scope

| Command | Purpose |
| --- | --- |
| `init` | Write a runnable design from a template (`leaf-spine`, `dual-rack-power`) or from a cut sheet (`--from-cutsheet`). |
| `library` | List and show the bundled library modules a design instantiates. |
| `target` | Query a built model for code development (`describe`, `brief`, `guide`, `query`, `inspect`, `export`, `session`). |
| `route` | Write a route job, check routed copper against it (`check`, `lint`), or run a router you installed (`run`, Freerouting) and check each attempt; nothing is bundled. See the [routing harness contract](contracts/routing-harness.md). CompuTwin's own pathway router for cables runs through the same loop as a library; it has no command yet. |
| `validate` | Check a native project or saved graph. |
| `build` | Build the native system model and graph. |
| `inspect` | Read the model as JSON. |
| `info` | Report graph statistics. |
| `analyze` | Analyze graph connectivity and reachability. `--articulation-points` and `--bridges` count graph vertices and edges (ports and internal crossbars included), not devices; for device failure domains use `simulate --fail-vertex DEVICE`. |
| `simulate` | Evaluate failures against a graph or workspace. `--fail-cable` is repeatable and fails the union of the named cables or other conductors (a board trace, a bus bar, a rail inside a device; `trace --fail-cable` takes them too). A conductor named by `--fail-scope` is counted as a cable, not as a device. `--fail-scope PATH` (repeatable, the union) fails a failure unit: everything under a hierarchy path, that is the vertices of the devices at or below it, every cable whose instance path lies below it and every cable mated to a face of a passive part (a shuffle part, a breakout cassette) at or below it. The path may be a rack, a row, a hall, a plane, a device, a passive part, a cable (the smallest scope) or any path prefix of the design's instances, so a shelf of parts or a frame of cassettes is named by the instance path they share, with no specification for it. A path that names nothing is an error listing the nearest names. The report states how many devices, passive parts and cables the unit failed, then the same device-level result as `--fail-vertex`. `--fail-vertex` of a passive part or of a scope that is not a device points to `--fail-scope`; passive parts are resolved from the sealed model beside the graph, so `--fail-scope` on a part needs the graph as `build` wrote it. `--find-critical` takes a tier: compute, leaf, spine or core. The output leads with the devices cut off (every member lost) and the devices that only lost redundancy, then the pair counts (pairs of terminals in one domain, counted per NIC, so a dual-homed server adds pairs without being cut off); `-v` adds the graph counts. `--find-critical` leads with the same device-level answer for the devices that own the critical vertices. When the design declares plane contracts and the graph has its model beside it, the listed vertices are also judged against them (RT-ARCH-742): `Judged by plane contract(s)` counts them as critical (some pair falls below its minimum planes) or degraded (a plane is lost, every pair keeps its minimum) per plane, and `--fail-cable` and `--fail-vertex` add one `Plane contract` line with the pairs that lose a plane and the pairs left below the minimum. Without a contract the output is unchanged. For one-switch removal across the fabric, see [Validate switch resilience](#validate-switch-resilience). |
| `reach MODEL FROM TO` | Return the forwarding witness between two installed vertex paths in a sealed physical model as JSON. Each hop identifies its owning placement, direction and physical cable segments when present. |
| `trace` | Trace a physical path between explicit endpoints: one line per cable or conductor, paths relative to the prefix they share; `-v` adds the attachment and internal hops. |
| `ports` | `ports GRAPH PART` lists the ports of one part (device, board, package or die), each with the source port or export it comes from. |
| `view` | Launch the Godot desktop viewer and local backend. |
| `diff` | Compare external physical cables between two inputs. |
| `design` | Save desired state in a workspace. |
| `gather` | Capture CSV or NetBox observations; NetBox needs `--netbox-map` or `--propose-map`. |
| `plan` | Produce a reconciliation plan from saved states. |
| `artifacts` | Export cable schedules and BOMs for review. |
| `import-manufacturing` | Verify a complete manufacturing bundle into a new workspace. |
| `costed-bom` | Join BOM items to explicit JSON or CSV prices. |
| `render-artifacts` | Write every construction artifact from desired state, plus work orders when a current approved plan exists. `--dry-run` renders the same set without writing: it lists exactly the files the run would write and fails where the run would fail. Designs with mapped binary cables export only the manufacturing schedule + BOM bundle (`artifacts --cable-schedule --bom`) or a BOM / priced BOM. |
| `verify-artifacts` | Check exported file bytes, completeness and input bindings; `--workspace` also rejects sets that are stale for the workspace. |
| `apply` | Reserved physical actuation entry point; returns unavailable. |
| `capture` | Record current desired or observed state in the timeline. |
| `baseline` | Inspect or pin a local comparison reference; this does not approve a plan. |
| `change` | Apply, revert, log or show desired model revisions. |
| `delta` | Compare the cable projection of two timeline references. |

Use the command's help for argument syntax. Do not treat the reserved physical
actuation command as a working deployment operation. Diagnostic exports and
integrity checks do not authorize field work. Unknown prices stay unpriced.
Manufacturing bundles require supported native panels or mapped binary cables;
the minimal fabric's ordinary cable schedule is not a manufacturing bundle.

## Desktop review

```sh
computwin view examples/designs/minimal-leaf-spine/design.v
```

Install the desktop app or follow [Godot setup](../apps/desktop/README.md).
The app owns the loopback backend's lifecycle. For an API-only session:

```sh
computwin view /tmp/computwin-minimal.graph --no-open --port 3001
```

Stop that session with Ctrl-C or SIGTERM to remove its temporary files. A
built directory requires a consistent graph and sealed model. To open the
SQLite export from `view --output-dir`, pass the `model.sqlite` path directly
and keep `trust/model.sqlite.json` beside it in the exported directory tree.
Neither opening an artifact nor refreshing a session recompiles its sources.
After external edits, validate and use **Open design…** to rebuild the project.

## Reporting

Include exact commands, exit status, warnings, output paths and unmet prerequisites.
Run the narrowest meaningful checks first. The full core gate is `make test-k8s`;
state explicitly when it was not run. Keep generated output under `/tmp`.

## Consumer contract checks

Rust integration test targets use the grouped `integration` binary:

```bash
cargo test --locked -p fabric-dev-context --test integration contract_shapes::
cargo test --locked -p fabric-dev-context --test integration contract_decoder::
```

Validate the development bundle with
`python3 scripts/check_development_contracts.py`; validate the application and
observation bundles with `scripts/check_memdev_contracts.py` and
`scripts/check_observation_contracts.py`. Install their declared requirements in
an isolated virtual environment under `/tmp`. The application and observation
schemas reference the development bundle's common types.
`node scripts/generate_contract_types.mjs --check`
checks generated client artifacts without rewriting them.


The CLI-first source qualification is recorded for `2bc31618` in the
qualification note. Use the
[matching-checkout installation path](install.md#current-source-checkout-clipython-workflow)
for this workflow; the older published 0.1.0 archive qualification remains
separate. The SDK README specifies session/description compatibility and
examples. Cooperative cancellation and process-interrupted export cleanup are
not provided by the session protocol; RT583 retains that deferred work.
