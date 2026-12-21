# TLA+ Formal Specifications

Bounded specifications for CompuTwin fabric contracts. TLC checks the configured
finite models; this is not a proof that the Rust implementation refines them, nor
a proof for arbitrary topology sizes. Implementation evidence comes separately
from mapped tests and proptest suites in `fabric-verify`.

## Specifications

### Formal product-requirements oracle (`prd/CompuTwinPRD.tla`)

`prd/` contains the repository-wide behavioral PRD. Unlike the focused
algorithm models below, it models the legal evidence-preserving transitions
from bytes through intent, resolution, structure, `FabricDef`, materialization,
GraphIR, analysis, plans, artifacts, and the read-only viewer. Every transform
first produces an untrusted finite candidate; TLC explores corrupt relation and
binding candidates and proves the independent decision boundary rejects them.
The model also fixes the exact-vs-inference boundary, layer ownership,
validation receipt chain, fail-closed output rules, and eventual candidate
decision.

The machine-readable `prd/requirements.json` maps every formal requirement to
concrete source and validation evidence. The ordinary checker validates that
the oracle is closed and traceable; strict mode additionally fails while the
current implementation has any declared partial/gap requirement:

```bash
python3 formal/tla/prd/check_traceability.py
python3 formal/tla/prd/check_traceability.py --run-mapped-tests
python3 formal/tla/prd/check_traceability.py --require-conformance
```

`make test-tla` runs the checker self-tests, the mapped implementation tests,
and every configured TLC model.

See `prd/PRD.md` for source precedence and construction contracts, and
`prd/findings.md` for the currently known counterexamples.

### Structural HDL boundary (`StructuralHDL.tla`)

This supplementary contract keeps captured/current HDL, specification and Tcl
identities separate from parsed specification/Tcl identities and candidate
hardware facts and cable endpoint relations. Its two-cable relation permits a
count-preserving endpoint swap, so count equality alone cannot establish valid
wiring. Source errors, rejected relations, known infeasibility and acceptance are
distinct outcomes. Feasible candidates must be accepted.

`StructuralHDL.requirements.json` maps four explicitly partial requirements to
configured invariants and concrete native Rust regressions. The checker validates
those mappings, finds concrete feasible-acceptance and invalid-candidate-rejection
witnesses, and requires accept-all, reject-all, omitted-source-binding and
count-only-connectivity mutants to fail their specific behavioral invariants.

```sh
python3 formal/tla/test_structural_hdl.py
python3 formal/tla/check_structural_hdl.py --audit-only
python3 formal/tla/check_structural_hdl.py
```

The canonical TLA gate runs these controls and the ordinary safety/liveness model.
This finite abstraction does not prove parser correctness, cryptographic binding,
every constraint family, or native implementation refinement. It grants no
checked authority to diagnostic system-model receipts. The existing global PRD
and YAML-era formal obligations remain intact until the frontend cutover is
explicitly reconciled.

### Reconciliation (`Reconciliation.tla`)

Formal specification of the `fabric-reconcile` drift-detection algorithm.

| File | Purpose |
|------|---------|
| `Reconciliation.tla` | TLA+ spec: desired/observed sets, lens-aware classification, safety invariants |
| `Reconciliation.cfg` | TLC model checker configuration (3-link model) |

Completed classifications equal the independent matched/missing/unexpected/skipped
sets exactly. Unexpected observations are retained under every lens; only
ObservedOnly suppresses missing desired links. `NoDiffLost` checks eventual
classification and is enabled alongside termination. The gate's all-skipped
mutation must fail `ExactClassification` with a counterexample.

`cargo test -p fabric-verify --test reconciliation_invariants` exhausts all
192 desired/observed/lens combinations for the same three-link set abstraction,
checking exact missing/unexpected identities and matched counts against source
set membership. This does not cover attribute conflicts, stale evidence, duplicate
link multiplicity, or all implementation behavior.

### Intent Expansion (`IntentExpansion.tla`)

Bounded contract for ideal integer tier arithmetic corresponding to parts of
`crates/fabric-expand/src/intent_resolution/mod.rs`. It checks port splits,
bottom-up demand, minimal switch counts, and acceptance/rejection against input
feasibility. This is not a refinement proof of native Z3 resolution or the
complete compiler. Machine-width overflow, floating-point rounding, physical
packing, per-plane policy, and other solver constraints are outside this model.

| File | Purpose |
|------|---------|
| `IntentExpansion.tla` | TLA+ spec: port splits, demand propagation, count derivation, rejection logic |
| `IntentExpansion.cfg` | 2-tier exploration |
| `IntentExpansion_3tier.cfg` | 3-tier exploration |
| `IntentExpansion_negative.cfg` | Negative test: `ports=1` must always be rejected |
| `IntentExpansion_boundary.cfg` | 400 cases spanning zero/small ports and zero/fractional oversubscription |
| `TierSelection.tla` / `TierSelection_bounded.tla` / `TierSelection.cfg` | RT-ARCH-077 bounded production selection: count lattices, rack multiples, minimum switches, shared balanced vs isolated plane ownership, preferences, and the RT-ARCH-076 lexicographic objective |

**Invariants verified:**
- **PortConservation** — `downlink + uplink = ports` for every tier
- **TopTierShape** — top tier has all downlinks, zero uplinks
- **NonZeroPorts** — no degenerate zero-port allocations when accepted
- **OversubHonored** — port split matches `floor(ports × oversub / (oversub + 1))`
- **EndpointCapacity** — leaf tier can serve all endpoint NICs
- **CascadingCapacity** — each tier absorbs all uplink demand from below
- **CapacityLowerBound** — every accepted count serves its demand (universal; production counts may exceed the ceiling)
- **UnconstrainedCountMinimal** — counts equal the ceiling only under `UnconstrainedAutoClos` (this module's whole state space); not a production optimality claim
- **DemandChain** — demand propagates correctly bottom-up
- **RejectionJustified** — rejected configs violate independently derived input feasibility
- **AcceptanceSound** — accepted configs satisfy all basic constraints

Feasibility uses the input inequality `ports × oversub >= oversub + 100`
for every non-top tier, plus the minimum port count, without trusting emitted
downlink/uplink values. Previously a splitter that emitted zero downlinks could
justify rejecting every valid input and pass all 324 cases in the two-tier
configuration. `check_intent_contracts.py`, included in `make test-tla`, requires
concrete named counterexamples for that mutation and unconditional rejection.
It verifies all ten assignments in each deterministic static counterexample;
parser errors and incomplete traces cannot count as successful controls.

### Expansion Pipeline (`ExpansionPipeline.tla`)

An abstract incremental allocator assigns pending NICs to free ports in their
declared plane. Its empty initial state assumes no valid output. TLC checks every
allocation ordering, acceptance/rejection decisions, and eventual completion
under weak fairness. The per-NIC and per-target index-to-plane functions model a
bounded contract, not every production placement policy.

| File | Purpose |
|------|---------|
| `ExpansionPipeline.tla` | TLA+ spec: port allocation, NIC coverage, plane isolation, destination uniqueness |
| `ExpansionPipeline.cfg` | TLC model checker configuration |
| `ExpansionPipeline_negative.cfg` | Demand exceeds per-plane capacity; allocation must terminate by rejecting |

**Invariants verified:**
- **PortAllocationUniqueness** — no `(device, port)` pair used twice across patterns
- **NicCoverage** — every source NIC selected by a pattern is consumed exactly once
- **PlaneIsolation** — every modeled NIC connects to a target in its own plane
- **NonEmptyOutput** — satisfiable patterns always produce at least one connection
- **DstPortUniqueness** — destination ports are not double-allocated

### Mate-Key Reconciliation (`MateKeyReconciliation.tla`)

Formal specification of the mate-key pairing contract. This deliberately
models arbitrary bounded source/target key assignments rather than any specific
Starlark key-generation algorithm. The contract is that every real key either
has exactly one source and one target, or reconciliation rejects the assignment.

| File | Purpose |
|------|---------|
| `MateKeyReconciliation.tla` | TLA+ spec: stranded keys, same-side collisions, no-match sentinels, cable/strand counts |
| `MateKeyReconciliation.cfg` | TLC model checker configuration |

**Invariants verified:**
- **AcceptedKeysPaired** — every accepted real mate key has exactly one source and one target
- **RejectedIffContractViolation** — stranded keys and collisions are rejected
- **NoSentinelCables** — no-match sentinels never produce physical cables
- **NoPortReuse** — accepted connector entries are consumed by at most one cable
- **ConnectionCountMatchesPairedKeys** — one physical cable per accepted real paired key
- **CableCountMatchesConnectionCount** — cable count is derived from accepted pairs
- **StrandCountMatchesCableCapacity** — strand count is derived from cable count and connector capacity

### Panel Allocation (`PanelAllocation.tla`)

An incremental through-panel allocator consumes shared front/back occupancy.
It checks capacity, balance, route completeness, and justified terminal decisions;
it does not model physical cable geometry or validate Rust routing.

| File | Purpose |
|------|---------|
| `PanelAllocation.tla` | TLA+ spec: panel capacity, balance, route completeness |
| `PanelAllocation.cfg` | TLC model checker configuration |
| `PanelAllocation_negative.cfg` | Oversubscribed input must reach explicit rejection, with nonempty exploration |

**Invariants verified:**
- **PanelCapacity** — no panel receives more cables than its port count allows
- **PanelBalance** — allocator form of R4 route-allocation balance: each allocation records both faces, so per-panel front/back termination counts agree. The runtime R4 formula, its separation from E4, and non-vacuity evidence are in `PanelBalanceSemantics.tla` below
- **RouteCompleteness** — every through-panel connection has both front and back legs

### Panel Balance Semantics (`PanelBalanceSemantics.tla`, RT-ARCH-114)

Normative semantics `panel-balance/v1` for two independent runtime checks.
**E4:PanelPortConservation** is declared catalog-relative active-pair capacity
conservation: declared front positions × front active pairs equals declared
back positions × back active pairs, and populated faces lie inside a declared
face of a known, unique panel. **R4:PanelBalance** is route-allocation balance:
every patched panel-face termination has an allocated termination at a
position the authored wiring maps it to on the opposite face; missing wiring,
absent or duplicate panels, and ambiguous cable groups fail closed. Neither
predicate consults the other's facts.

| File | Purpose |
|------|---------|
| `PanelBalanceSemantics.tla` | E4/R4 predicates evaluated over an incremental allocation of one bounded fixture |
| `PanelBalanceEnforcement.tla` | Nondeterministic declaration + allocator; each invariant held only by its own guard |
| `panel_balance_fixtures.json` | Neutral fixtures projected into TLA+ constants and Rust inputs (`panel_balance_closed_loop.rs`) |
| `check_panel_balance_semantics.py` | Fixture verdict pairs, guard-removal counterexamples, reachability witness, traceability (+ `--self-test`) |

### Panel Domain Allocation (`PanelDomainAllocation.tla`)

Formal model for shared patch-panel allocation across independent wiring
domains. It requires downstream and upstream domains to allocate from the same
physical occupancy set so domain-local capacity cannot hide panel-face reuse.

| File | Purpose |
|------|---------|
| `PanelDomainAllocation.tla` | TLA+ spec: shared occupancy for multiple domains on one panel |
| `PanelDomainAllocation.cfg` | TLC model checker configuration for cross-domain panel-face reuse |
| `PanelDomainAllocation_negative.cfg` | Combined domain demand exceeds shared panel capacity |

**Invariant verified:**
- **NoPanelFaceReuse** — a physical panel face is consumed by at most one cable endpoint globally, across all domains

The three allocation models derive occupancy through actions rather than
assuming valid final assignments in `Init`. All have feasible/infeasible
completion properties. `python3 formal/tla/check_allocation_contracts.py` runs an
independent plane oracle and mutations that cross planes, reuse a physical face,
or reject every feasible panel candidate. Each mutation must produce the expected
invariant counterexample; syntax errors, empty searches, and unrelated failures
do not pass the control. `make test-tla` includes these checks and all six configs.

### Pipeline Composition (`PipelineComposition.tla`)

Bounded abstract lowering contract with separate resolve, materialize, graph
candidate, and validation actions. Endpoint/NIC and switch-port identities,
connections, and both cable strands survive the stages; crossbar nodes and edges
are explicit graph additions. Tier sizing remains in `IntentExpansion`.

| File | Purpose |
|------|---------|
| `PipelineComposition.tla` | Identity, strand, exact-count, and acceptance obligations across stages |
| `PipelineComposition.cfg` | Feasible uncorrupted candidate must reach acceptance |
| `PipelineComposition_negative.cfg` | Missing vertex, missing strand, and rewired edge must reach rejection |

`StageIdentity`, `ExactGraph`, and `ExactCounts` check the actual modeled sets and
counts. `DecisionCorrect` checks the terminal outcome against the input fault;
`Termination`, `SuccessfulCompletion`, and `CorruptRejection` require useful
completion under weak fairness. Rejecting every candidate cannot pass.

This is a small abstract contract, not a refinement proof of the Rust pipeline.
It models fixed-capacity switches with at least two ports, distinct NICs, and
two-strand cables. It does not cover all connector, panel, or grouped-endpoint
semantics. Rust composition and graph coverage tests provide separate evidence.

### Graph Reachability (`GraphReachability.tla`)

Bounded device-level model of two physically disjoint domains. Each compute has
its own pair of leaves, so paths between computes require a spine. Switch
crossbars are contracted into devices; computes can be path endpoints but cannot
forward other computes' traffic. The model explores no failure, every single
physical cable failure (both strands), and every single leaf or spine failure.

| File | Purpose |
|------|---------|
| `GraphReachability.tla` | Domain isolation, whole-cable failure, and compute reachability |
| `GraphReachability.cfg` | Two domains, each with two computes, four leaves, and two spines |

`ComputeReachability` requires every compute to reach every other compute in its
domain in every modeled failure state. `DomainIsolation`,
`NoFailedNodeReachability`, `WholeCableFailure`, and `FailureScopeValid` check the
failure and isolation semantics. These bounded results do not prove arbitrary
N-1 resilience, directed packet routing, or exact Rust GraphIR behavior; compute
dual-homing here represents a whole device rather than an individual NIC vertex.

`python3 formal/tla/check_graph_contracts.py` requires named counterexamples for
removing all spine cables, fabricating a vertex count, and rejecting every valid
candidate. The static reachability counterexample includes concrete initial
assignments; transition counterexamples require nonempty state-count summaries.
Syntax errors and incomplete or unrelated failures do not pass. `make test-tla`
runs these controls, their output-parser tests, and all three normal configs.

The companion `ExteriorPlaneReachability` models two groups of two exterior
switches. Each left side carries two pods and each right side carries one.
Each pod has two terminals. The model keeps landing pins 1, 3, 13, 14 and 15
per exterior switch, two named transit cables and one spare lead. It checks
three cases: no fault, the single cut `bridges[0]/transit`, and one wrong
landing. Pod internals are collapsed to their intact connection to a landing.

The intact model reaches all 30 declared pairs. The cut loses exactly the
eight pairs across the first group's exterior switches, including
`groups[0]/a/s` to `groups[1]/a/s`. Moving the spare cable's landing from
`outside_1/p13` to `outside_3/p14` preserves the 30 pairs and joins all 36
cross-domain pairs. The graph checker requires both named counterexamples
when the cable failure or wrong landing is ignored. A separate public Rust
test compares the physical source and saved-model outcomes with the
independent GraphIR and these bounded expectations.

### Physical Isolation (`PhysicalIsolation.tla`)

Bounded contract for native full-isolation leaf placement: each logical plane
owns physical rack slots, potentially with unequal rack populations. Separate
actions emit each plane's racks and attach trays only to that plane's racks.
The configured rack budget is exact inventory, so either missing or excess
inventory is rejected. This replaces the old diagonal per-tray formula, which
allowed different trays to assign the same rack to different planes.

| File | Purpose |
|------|---------|
| `PhysicalIsolation.tla` | Disjoint physical slots, exact inventory, plane-owned attachments, and fair completion |
| `PhysicalIsolation.cfg` | Two planes with one or two racks each, exact three-rack budget; feasible unequal cases and inconsistent cases |
| `PhysicalIsolation_negative.cfg` | One rack cannot serve both active planes; every input must be rejected |

`NoRackReuse`, `ExactInventory`, `AttachmentUsesOwnedRack`,
`PlaneRackOwnership`, and `PerTrayRackDiversity` constrain output rather than
merely asserting per-tray diversity. Decision and temporal properties require
valid input to reach acceptance and inconsistent input to reach rejection.
`check_physical_isolation.py` adds an independent cross-tray ownership oracle
and requires named counterexamples for lost offsets, cross-plane attachments,
and reject-all behavior.

The historical `fabric-expand` fixture has been retired and is not executed by
the native formal gate. Native domain-isolation regressions live in
`crates/fabric-engine/tests/verilog_domain_isolation.rs`; they are separate
implementation evidence and do not by themselves prove the abstract model
refines the native engine.

The model contracts switches into racks and gives each tray one attachment per
active plane. It does not prove solver sizing, all NIC multiplicities, Fiddle
placement heuristics, dedicated-row policies, spatial route lengths, or complete
Rust refinement. The native fixture is separate implementation evidence.

### Simulation Transition (`SimulationTransition.tla`, RT-ARCH-054)

Bounded refinement contract for packet/chaos simulation over checked GraphIR.
A run binds a graph digest, scenario, explicit seed, timing policy, one
aggregation window and one reachability domain, and is executed twice. An
unseeded run draws entropy and wall-clock timing draws a tick offset. The
independent decision accepts a run claiming reproducibility only when both
executions produced identical events and statistics from typed persisted
identities, and every aggregate states its exact window, domain and source
graph.

| File | Purpose |
|------|---------|
| `SimulationTransition.tla` | Seed/timing/identity/aggregation choices, two executions, and the independent decision |
| `SimulationTransition.cfg` | Every policy combination; both decision outcomes must be reached |
| `SimulationTransition_negative.cfg` | Unseeded runs under every timing/identity/aggregation choice; every claimed run must be rejected |
| `SimulationTransition_untyped.cfg` | Seeded fixed-step runs with path-reconstructed identities; replay is identical yet every claimed run must be rejected |
| `check_simulation_contract.py` | Deletes each policy clause from the decision and requires the named invariant to fail |
| `check_simulation_refinement.py` | Engine-to-spec refinement: maps `fabric-chaos` and `fabric-sim` run traces onto the spec and has TLC check them; spec mutations must be killed by engine traces; `--rust-mutations` applies Rust source mutations that must also be killed |

Refinement check. `crates/fabric-chaos/tests/simulation_refinement.rs` and
`crates/fabric-sim/tests/simulation_refinement.rs` run `fabric_chaos::run` /
`fabric_sim::run` (execute twice, then the Rust `decide`) and emit
`computwin.sim-refinement-trace/v1` documents with an independently computed
oracle block (graph digest, persisted identities, domain, requested window and,
for packet runs, per-placement window counters from an un-reset execution). v3
(RT-ARCH-756) keys packet observations by placement (the owning device's
nearest typed Rack, else the owning device, so rackless designs run),
separates deliveries (`packets_delivered`) from forwarding, adds
`packets_blackholed` for packets discarded at vertices that cannot accept
them, and states the packet domain's `link_model` (`unit-capacity`: one packet
per link direction per tick, no rate or size timing). v1 and v2 traces are
historical and refused as refinement inputs; the driver checks that on
relabelled copies of every fresh trace. The
driver's abstraction function (documented in its module docstring) maps each
trace to five abstract states; a generated module `EXTENDS SimulationTransition`
and TLC checks `Init /\ [][Next]_vars` plus the positive configuration's
invariants over that behaviour. A trace the spec cannot produce fails. The
check is a trace-inclusion check: spec mutations that only enlarge the spec's
behaviours cannot be detected by it, so the gate's spec mutations strengthen
or alter the spec. `execute` produces only typed, window/domain-labelled
records; the `path-identity` and `unlabelled-aggregate` traces are foreign
records (an engine record re-declared the way another producer would label it)
so the trace set still exercises the spec's rejecting configurations. The same
scope reaches every other aggregate: `fabric_sim::stats::aggregate_by_tier` and
`aggregate_by_placement` read the engine's own statistics and state its execution
window and persisted domain (RT-ARCH-171: caller-supplied statistics go through
`aggregate_unattested_by_*`, which state the domain and no window; no caller can
choose a window), and the viewer's `/api/sim/v2/aggregate` entries state both; chaos `ReconSnapshot`s state their one-tick window and reconciliation
domain.

### MCP resident lifecycle (`ResidentLifecycle.tla`, RT-ARCH-769)

Models one `computwin-mcp` resident session over the private resident pool,
under the shipped ReportOnly policy: one snapshot slot and pool key, one
resolve, two reads, one release, client cancellation, bounded client close
retries, worker death, a permanent process-group settle failure and one
retryable scratch-cleanup failure. The header names the functions in
`crates/fabric-mcp/src/resident_sessions.rs` and `resident.rs` it follows.
Terminal native replies, deadlines, LRU eviction and idle expiry are not
modelled.

`FIX = TRUE` is the shipped protocol: a resolve reserves its pool key when it
begins, retiring a minted key the pool no longer holds settles `ok` and revokes
an open that has not run, settlement succeeds only on `ok`, and no entry is
keyless. `FIX = FALSE` is the earlier protocol and keeps its counterexamples.

| Configuration | FIX | Checked by | Expectation |
|---|---|---|---|
| `ResidentLifecycle.cfg` | TRUE | gate | all 15 safety invariants, every failure mode |
| `ResidentLifecycle_cancel_only.cfg` | TRUE | gate | safety invariants, cancellation only |
| `ResidentLifecycle_leak.cfg` | TRUE | gate | `FalseQuarantineClears` |
| `ResidentLifecycle_unfixed.cfg` | FALSE | `check_resident_lifecycle.py` | violates `SessionQuarantineIsReal` |
| `ResidentLifecycle_unfixed_report.cfg` | FALSE | `check_resident_lifecycle.py` | violates `QuarantineReportIsReal` |
| `ResidentLifecycleNoCancel.tla` / `.cfg` | FALSE | `check_resident_lifecycle.py` | violates `QuarantineReportIsReal` without cancellation |
| `ResidentLifecycle_leak_unfixed.cfg` | FALSE | `check_resident_lifecycle.py` | violates `FalseQuarantineClears` |

Gate cost: `ResidentLifecycle.cfg` explores 5,925,351 distinct states (depth
57) since settlement became concurrent with close; with four TLC workers it
took 1 min 47 s on the development Mac while other builds ran. Before that
change it explored 4,664,877 states in 2 min 53 s with one worker. The
prototype model took about 2 min 06 s for about 4.5 million states on the
review machine. `check_resident_lifecycle.py` adds about 1.5 minutes of TLC
(one worker per projection) plus the fabric-mcp test build.

The unfixed configurations are counterexamples. `check_resident_lifecycle.py`
runs each one in the contract-oracle job and requires the violation named
above (`COUNTEREXAMPLES`); `tlc-action-coverage.json` names the script as their
checker, and the script fails if the two lists differ.

The settlement owner polls every retirement and the pool close in the same
round, so a retirement taken during a close settles before the close finishes
(`SL_Take` and `SL_Settled` run in `sl = "close_wait"` too). Trace validation
found that the model had kept the earlier one-at-a-time loop.

#### Trace validation (`ResidentLifecycleTrace.tla`, `check_resident_lifecycle.py`)

Under `cfg(test)` the store in `crates/fabric-mcp/src/resident_sessions.rs`
records each lifecycle decision (`computwin.resident-settlement-trace/v1`:
begin, open and publish outcomes, admit, retire with whether the pool still
held the key, settled, answer, request_close, closed, release). `check_resident_lifecycle.py` builds the
worker, runs the completion tests listed in its `SCENARIOS` with
`COMPUTWIN_RESIDENT_TRACE_DIR` set, projects each trace per entry (the
entry's events plus request_close and closed), and generates one module per
projection that instantiates `ResidentLifecycleTrace` with the failure modes
of its scenario. `TNext` is `Next` with each logged step required to log
exactly the next recorded events; unlogged steps (pool, actor, reads,
cancellation, worker death) do not move the trace position. TLC reports
`TraceNotConsumed` violated exactly when a behaviour logs the whole
projection, which is the acceptance verdict. The checker also requires:

- each projection with its first settle outcome (or its answer's quarantine
  flag) flipped to be rejected;
- the earlier protocol (`FIX = FALSE`) to reject at least one projection
  (the cancel-during-Publish and worker-death traces retire a key the pool
  no longer held);
- every unfixed configuration to report its violation.

A resolve whose future was dropped before its open answered logs neither its
open outcome nor its answer; the projection sets `Abandoned` and the model
treats it as a client cancellation. A close that fails because of another
entry's quarantine cannot be projected onto one entry and is rejected, which
fails closed. Terminal native replies (`REJECTED`) are not modelled and are a
harness error.

```bash
python3 formal/tla/check_resident_lifecycle.py --self-test
python3 formal/tla/check_resident_lifecycle.py                 # emits traces with cargo
python3 formal/tla/check_resident_lifecycle.py --traces DIR    # checks traces in DIR
```

The liveness configurations (`ResolveTerminates`, `ReadsTerminate`,
`ReleaseTerminates`, `CloseReturns`) are too slow for the gate and stay with
the review in `docs/reviews/formal-prototypes/`. Both passed against this spec
on 2026-11-02 with four workers: `ResidentLifecycle_live.cfg` in 3 min 28 s and
`ResidentLifecycle_live_release.cfg` in 39 min 45 s (5,925,351 states, a
29.6 million-state tableau product). Run them by hand:

```bash
cd formal/tla
tlc ResidentLifecycle.tla -config ../../docs/reviews/formal-prototypes/ResidentLifecycle_live.cfg \
  -deadlock -workers 4 -metadir /tmp/tlc-live
```

### Action coverage contract (`tlc-action-coverage.json`, RT-ARCH-069)

Every TLC configuration scheduled by `deploy/diag/run-tla-specs.sh` has exactly
one entry. A `transition` entry names the actions that must each be explored
with nonzero transitions and new states, the actions that must never fire (each
with a reason), and explicit stutter actions. A `single_state` entry declares
that only `Init` produces states. An `existential_witness` entry names the
checker that owns its counterexample. The runner passes `-coverage 1` to TLC and
`deploy/diag/check_tlc_output.py` fails closed on missing, ambiguous, zero-count
or undeclared actions, then writes `action-coverage.json` beside the TLC log
with the exact count for each action. Coverage is evidence of non-vacuity, not
a temporal proof.

## Running the TLC Model Checker

Requires [TLA+ tools](https://github.com/tlaplus/tlaplus/releases) (or the VS Code TLA+ extension).

```bash
# From the repository root
make test-tla
```

Or run individual specs:

```bash
cd formal/tla

# Reconciliation
tlc Reconciliation.tla -config Reconciliation.cfg

# Intent Expansion (2-tier)
tlc IntentExpansion.tla -config IntentExpansion.cfg

# Intent Expansion (3-tier)
tlc IntentExpansion.tla -config IntentExpansion_3tier.cfg

# Intent Expansion (negative test — all states must be rejected)
tlc IntentExpansion.tla -config IntentExpansion_negative.cfg

# Expansion Pipeline (connection allocation invariants)
tlc ExpansionPipeline.tla -config ExpansionPipeline.cfg

# Mate-Key Reconciliation (pairing contract)
tlc MateKeyReconciliation.tla -config MateKeyReconciliation.cfg

# Panel Allocation (cable routing invariants)
tlc PanelAllocation.tla -config PanelAllocation.cfg

# Panel Domain Allocation (shared-panel cross-domain reuse)
tlc PanelDomainAllocation.tla -config PanelDomainAllocation.cfg

# Pipeline Composition (cross-stage invariants)
tlc PipelineComposition.tla -config PipelineComposition.cfg
tlc PipelineComposition.tla -config PipelineComposition_negative.cfg

# Graph Reachability (N-1 resilience)
tlc GraphReachability.tla -config GraphReachability.cfg

# Physical isolation (positive and expected-rejection models)
tlc PhysicalIsolation.tla -config PhysicalIsolation.cfg
tlc PhysicalIsolation.tla -config PhysicalIsolation_negative.cfg

# Simulation transition contract (positive and expected-rejection models)
tlc SimulationTransition.tla -config SimulationTransition.cfg
tlc SimulationTransition.tla -config SimulationTransition_negative.cfg
tlc SimulationTransition.tla -config SimulationTransition_untyped.cfg

# Repository-wide formal PRD oracle
tlc prd/CompuTwinPRD.tla -config prd/CompuTwinPRD.cfg
```

## Conformance Testing

Conformance testing is done via proptest suites in `fabric-verify` rather than
generated Python test files. The previous Python oracle generators
(`gen_expansion_conformance.py`, `gen_conformance_tests.py`) have been removed
to eliminate the maintenance burden of a third hand-maintained implementation
that could drift in lockstep with the TLA+ spec and Rust code.

```bash
# Run all proptest conformance suites
cargo test -p fabric-verify

# Specific suites
cargo test -p fabric-verify --test expansion_invariants    # Connection allocation (E1-E8)
cargo test -p fabric-verify --test cable_routing_invariants # Panel routing (R1-R5)
cargo test -p fabric-verify --test composition_invariants   # Cross-stage (C1-C7)
```

The historical `racktwin validate --proof-report <path>` interface bridged
these models to expanded topologies. Its JSON report covered semantic and graph
checks, expansion and mate-key invariants, cable routing, topology counts and
the associated formal model. That interface was retired; the commands below
record the historical bridge and are not current native CLI instructions.

```bash
make test-proof
cargo run -p fabric-cli -- validate tests/fixtures/diag/wiring --full --proof-report target/proof/diag-wiring.proof.json
```

## Design Decisions

- **Conflict and Stale are not modeled.** These categories depend on per-link
  attributes (cable length, evidence age) rather than set membership. The TLA+
  spec focuses on the partition and coverage properties that interact with the
  lens parameter.

- **"skipped" category.** Links that are in desired but not observed under the
  `observed_only` lens are classified as "skipped" rather than "missing". This
  matches the Rust implementation which simply does not emit a `Diff::Missing`
  for those links.

- **Canonical keys are not modeled.** The TLA+ spec uses abstract link
  identifiers. The canonical key normalization (alphabetical endpoint sorting)
  is a separate concern tested in the Rust unit tests.

- **Mate-key generation is not modeled.** `MateKeyReconciliation.tla` checks
  the end-state contract: all real connector keys are paired exactly once, and
  cable/strand counts follow from those pairs. Whether a particular Starlark
  `_mate_key_fn` generated the intended key strings is a separate algorithm
  conformance concern for Rust tests.
