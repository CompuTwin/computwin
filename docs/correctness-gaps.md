# Correctness Gap Analysis

Snapshot last reconciled: 2026-08-08

Document status: historical, bounded verification inventory. This is not a
current release receipt or a claim that an entire subsystem is formally
verified. “Formally specified,” “property-tested,” and “closed” below refer
only to the named model, invariant set, generators, configurations, and
evidence recorded at the stated date. Revalidate those facts against a pinned
candidate and the current canonical gate before using them as release evidence;
see [Known Functional Limitations](known-limitations.md) and the active
architecture tickets.

## Purpose

This document is a transparency artifact for customers evaluating the trustworthiness of RackTwin's fabric design pipeline. Billions of dollars of datacenter capital depend on correct topology generation, cable routing, and drift detection. We document exactly what is formally specified, what is property-tested, what is validated post-hoc, and what remains unspecified, so customers can make informed trust decisions. Each gap includes a concrete engineering plan for closing it.

## Gap Status Register

This register indexes the status claims below. It does not own requirement
status: each row names a requirement in the
[formal PRD catalog](../formal/tla/prd/requirements.json) and, where one owns
the remaining work, an architecture ticket.

<!-- correctness-gap-register:begin -->
| Claim | Status | Requirement | Ticket | Source witness | Validation witness |
|---|---|---|---|---|---|
| Gap 1 | retired | `RT-PRD-EXP-003` | `RT-ARCH-776` | `formal/tla/ExpansionPipeline.tla` → `PortAllocationUniqueness ==` | — |
| Gap 2 | unwitnessed | `RT-PRD-PHYS-001` | `RT-ARCH-105` | — | — |
| Gap 3 | open | `RT-PRD-GRAPH-002` | `RT-ARCH-058` | `crates/fabric-trust/src/lower.rs` → `AmbiguousSourceConnections` | `crates/fabric-trust/tests/lower_validation.rs` → `parallel_same_endpoint_connections_fail_closed` |
| Gap 4 | open | `RT-PRD-TRUST-001` | `RT-ARCH-060` | — | — |
| Gap 5 | retired | `RT-PRD-EXP-003` | `RT-ARCH-776` | `formal/tla/PipelineComposition.tla` → `ExactGraph ==` | — |
| Gap 6 | retired | `RT-PRD-EXP-001` | `RT-ARCH-776` | — | — |
| Gap 7 | closed | `RT-PRD-PAIR-001` | — | `formal/tla/PanelAllocation.tla` → `PanelCapacity ==` | `crates/fabric-verify/tests/cable_routing_invariants.rs` → `cable_routing_invariants` |
| LIVE-VALIDATE-ALL | live | `RT-PRD-CONSTR-001` | `RT-ARCH-052` | `crates/fabric-cli/src/cmd.rs` → `with_design_validation(`<br>`crates/fabric-verify/src/design_validation.rs` → `fabric_validate::validate_all_prepared(` | `crates/fabric-cli/tests/build_gating_tests.rs` → `build_refuses_design_that_fails_validate`<br>`crates/fabric-cli/tests/build_gating_tests.rs` → `build_gate_agrees_with_validate_on_passing_and_failing_projects` |
| LIVE-INVARIANT-INVENTORY | live | `RT-PRD-CONSTR-001` | `RT-ARCH-094` | `crates/fabric-verify/src/lib.rs` → `pub fn production_check_descriptors` | `crates/fabric-verify/tests/check_registry.rs` → `production_registry_is_unique_and_complete` |
| AUDIT-2026-05-24 | historical | `RT-PRD-PHYS-001` | — | — | — |
<!-- correctness-gap-register:end -->

The 2026-05-24 physical assumption audit and the change log are dated
history; their rows record what was found and gated at that time.

## Pipeline Verification Status

```
Intent YAML
    │
    ▼
fabric_expand::resolve_and_structure_*()  [BOUNDED TLA+ MODEL — IntentExpansion.tla]
    │                                       Tier arithmetic: port splits, counts, capacity,
    │                                       rejection. Two 256-case Rust proptests.
    ▼
Structure YAML
    │
    ▼
fabric_expand::expand()                    [BOUNDED MODEL/PROPERTIES — ExpansionPipeline.tla + proptest]
    │                                       Connection allocation invariants: port uniqueness,
    │                                       NIC coverage, plane isolation, dst port uniqueness.
    ▼
FabricDef
    │
    ├──▶ engine lower_fabric_to_graph()     [REPRESENTABLE LOWER FACTS PROVED — Gap 3 partial]
    │       │                               Ports, edge multiplicity, length, ordinal, logical
    │       │                               cable identity, and segment membership are exact;
    │       │                               parallel same-endpoint identity remains RT-ARCH-058.
    │       ▼
    │    FabricGraph                        [PROPERTY-TESTED]
    │       │                               CSR invariants (monotonic offsets, bidirectional
    │       │                               symmetry). Proptest generators.
    │       ▼
    │    Analysis                           [PROPERTY-TESTED]
    │       (BFS, bridges, connectivity)    Reachability symmetry, bridge removal,
    │                                       failure monotonicity. Proptest invariants.
    │
    └──▶ materialize()                     [NOT SELF-VALIDATING — see Gap 4]
            │                               validate.rs defines 30 checks, but
            │                               materialize() itself calls none of
            │                               them. The real gate is one level up:
            ▼                               `racktwin build`/`design`/`import`
         MaterializedView                   run fabric-validate + fabric-verify
                                             invariants (Task VAL-2) before they
                                             will emit output.

Reconciliation:                            [BOUNDED TLA+ MODEL — Reconciliation.tla]
  reconcile(desired, observed)              Classification partition, lens consistency,
                                            and termination. Rust proptest suites use
                                            configured 512-, 64-, and 128-case lanes.

Physical fiber model:                      [PROPERTY-TESTED — Gap 2 closed]
  Strand/Connector/Cable/Bundle             Strand endpoints, connector capacity,
                                            cable integrity, bundle membership.

Cable routing:                             [BOUNDED MODEL/PROPERTIES — PanelAllocation.tla + proptest]
  Through-panel, mate keys, panel balance   Panel capacity, balance, route completeness.

Pipeline composition:                      [BOUNDED MODEL/PROPERTIES — PipelineComposition.tla + proptest]
  Cross-stage invariants                    Endpoint identity, exact graph vertices/edges,
                                            and fault rejection across resolve → materialize
                                            → validate.
```

## 2026-05-24 Physical Assumption Audit

The previous inventory was too optimistic for physical topology correctness.
Several areas marked closed were closed only for abstract/generated contracts,
not for release examples with real breakout transceivers and shared patch
panels. The GB200 Aria reference design exposed assumptions that were not
encoded in TLA+, Rust invariants, or diagnostic gates.

| Assumption | Current check before this audit | Gap exposed by Aria | New/required gate |
|------------|----------------------------------|---------------------|-------------------|
| A compute NIC with an OSFP-XD breakout transceiver materializes one transceiver and two MPO8 connector endpoints | Not checked by the abstract expansion or fiber model | Aria materialized zero compute transceivers and half the expected compute connectors | Rust reference test and diag physical invariant |
| Patch-panel `positions` represent adapter positions for the declared connector type, not arbitrary face count or transceiver cages | Panel capacity checked domain-locally | Compute panels were 72 positions/1U for 144 MPO8 connectors | Rust reference test and diag physical invariant |
| A shared physical panel has one global occupancy set across downstream, upstream, and other wiring domains | `PanelAllocation.tla` checked only one abstract domain | Leaf panel front/back faces were reused across domains, producing duplicate connector IDs | TLA+ `PanelDomainAllocation.tla`; Rust/diag duplicate-use checks |
| 1:1 subscription preserves downstream/upstream physical path counts | Topology-level connection counts and radix checks | Aria had 576 downstream and 1536 upstream physical paths where 1152/1152 was expected | Rust reference test and diag physical invariant |
| Leaf/spine switch overcapacity is unused silicon capacity, not extra trunks or patch-panel capacity | Not directly checked | Leaf and spine patch panels reported 1024 positions per rack instead of the terminated one-to-one path counts | Rust reference test and diag physical invariant |
| Every connector attached to a transceiver keeps parent hierarchy metadata | Viewer showed flat connector lists; invariant did not require physical parent metadata | The viewer could not reliably place or describe breakout connector children | Rust reference test for parented connectors |
| Release/reference examples are part of the normal hard gate | Many checks ran only on synthetic/proptest fixtures or optional diag paths | A release example could regress while abstract tests stayed green | At the 2026-05-24 audit, `make test` ran Rust, TLA+, and diag and diag included Aria reference checks; the current canonical gate is defined by `AGENTS.md` |
| TLA+ execution is mandatory in CI/diag environments | Ignored Rust TLC tests skipped silently when `tlc`/Java was missing | Formal specs could be present but never executed | `make test-tla`, Docker/local runner, and `TLC_REQUIRED=1` support |
| Legacy diag invariant failures are not silently warnings | Some corpus tests still classified non-mate-key violations as warnings | A broken fixture could avoid failing the gate if not listed in strict checks | Converted diag corpus invariant warnings to hard failures |

The Aria reference tests define a frozen regression slice for the allocator and
materialization code. They are not a complete vendor, construction, or
whole-engine physical contract.

## Recorded Verification Inventory

### Bounded Formal Models (TLA+ / TLC model checker)

| Specification | File | Invariants | Test Coverage |
|---------------|------|------------|-------------------|
| Intent expansion tier arithmetic | `formal/tla/IntentExpansion.tla` | `TypeOK` plus 10 domain invariants; ordinary, 3-tier, and negative configs | Canonical TLC runner; two 256-case suites in `intent_expansion_invariants.rs` |
| Reconciliation classification | `formal/tla/Reconciliation.tla` | `TypeOK`, 5 domain invariants, and termination | Canonical TLC runner; `reconcile_invariants.rs` and `reconciliation_invariants.rs` |
| Expansion pipeline allocation | `formal/tla/ExpansionPipeline.tla` | `TypeOK` plus 5 domain invariants | Canonical TLC runner; `expansion_invariants.rs` and typed planner tests |
| Mate-key reconciliation | `formal/tla/MateKeyReconciliation.tla` | `TypeOK` plus 8 pairing/capacity invariants | Canonical TLC runner; mate-key and resolver-v3 Rust tests |
| Panel allocation / cable routing | `formal/tla/PanelAllocation.tla` | 3 domain invariants | Canonical TLC runner; `cable_routing_invariants.rs` |
| Cross-domain panel allocation | `formal/tla/PanelDomainAllocation.tla` | 2 domain invariants | Canonical TLC runner; panel-domain Rust tests |
| Pipeline composition | `formal/tla/PipelineComposition.tla` | 4 domain invariants | Canonical TLC runner; `composition_invariants.rs` |
| Graph reachability under failures | `formal/tla/GraphReachability.tla` | `TypeOK` plus 7 reachability/failure invariants | Canonical TLC runner; reachability/connectivity Rust properties |
| Physical isolation | `formal/tla/PhysicalIsolation.tla` | 2 domain invariants; positive and negative configs | Canonical TLC runner with non-vacuity guards; physical isolation Rust tests |
| Composition-level PRD oracle | `formal/tla/prd/CompuTwinPRD.tla` | 38 invariants and 2 liveness properties | Canonical TLC runner; 36-requirement traceability and mapped-test checker |

At this snapshot, the canonical runner executed 13 configurations across these
specifications, including the IntentExpansion and PhysicalIsolation variants.
Every recorded run was checked for a non-zero state summary and a zero
pending-state queue. Those bounded runs do not prove behavior outside their
configured state spaces.

### Property-Tested (proptest)

| Domain | File | Properties |
|--------|------|------------|
| CSR construction | `crates/fabric-verify/tests/csr_invariants.rs` | Offsets monotonic, offsets bounds, bidirectional symmetry |
| BFS reachability | `crates/fabric-verify/tests/reachability_invariants.rs` | Source included, symmetry, failure monotonic, distance triangle |
| Bridges & articulation | `crates/fabric-verify/tests/connectivity_invariants.rs` | Bridge removal disconnects, non-bridge preservation, articulation removal |
| Reconciliation | `crates/fabric-verify/tests/reconcile_invariants.rs` | Key commutativity, diff partition, lens consistency |
| CLOS structure | `crates/fabric-verify/tests/clos_invariants.rs` | Non-empty structural output and deterministic expansion across plane counts |
| Round-trip | `crates/fabric-verify/tests/roundtrip_invariants.rs` | FabricDef serialize/deserialize fidelity |
| Graph construction and trusted lowering | `crates/fabric-verify/tests/graph_construction_invariants.rs`, `crates/fabric-trust/tests/lower_validation.rs` | Endpoint/strand multiplicity ↔ graph-edge bijection, port-path stability, and exact represented edge length, ordinal, logical cable/failure-domain identity, and public segment membership; parallel same-endpoint source identity remains open |
| Physical fiber model | `crates/fabric-verify/tests/physical_fiber_invariants.rs` | Strand endpoints, connector capacity, cable integrity, no orphan strands, bundle membership |

Generators: `crates/fabric-verify/src/generators.rs` — `ClosParams`,
`build_clos_fabric_def()`, `build_graph_from_def()`, `PhysicalFiberModel`,
`arb_physical_fiber_model()`

### Validated Post-Hoc (`crates/fabric-verify/src/validate.rs`)

The validator surface has grown beyond the original March inventory. The code
currently defines 30 invariant kinds; the list below groups the checks by the
customer-facing risk they cover.

Intent-backed CLI validation now has two explicit authority modes. The exact
one-plane, direct, two-tier resolved-expansion slice is projected independently
only when its authored plane-count domain proves exactly one (`1` or a valid
singleton-one range); `auto` and domains permitting another count are unsupported.
When admitted, it is checked bijectively against `FabricDef`, joined to the exact GraphIR, and
validated through `CheckedResolvedDesign`. Other authored behavior records
`trust.resolved_design_certificate_unavailable` with the unsupported location
and runs only explicitly non-authoritative diagnostics. The checked-in
`examples/getting-started/06-checked-resolved-design.intent.yaml` exercises the
authoritative path; broader examples, including the NVIDIA references, remain
outside it. Authoritative library entry points accept only a
`CheckedResolvedDesign`; unsupported inputs never receive that type.
`racktwin validate` and the `build`/`design`/`import` gate consume the same
mode-specific report. The library-level `materialize()` function is still
deliberately not self-validating. See Gap 4, RT-ARCH-034, RT-ARCH-058, and
RT-ARCH-060.

**Trust/resolution boundary (3):** `CertificateBinding`, `IntentResolution`,
`ValidationIndex`.

**Structural invariants (8):** `ExactComputeCount`, `ExactSwitchCount`,
`EveryComputePortConnected`, `NoDuplicateConnections`, `RadixMatch`, `ConnectionCount`,
`OversubRatio`, and `PortLayoutIntegrity`.

**Physical trace invariants (3):** `MateKeysPaired`, `BindPortsUnique`, and `TraceComplete`.

**Graph-level checks (4):** `FullMeshReachability`, `TierReachability`,
`NoSpineArticulationPoints`, and `HopCountDiameter`.

**Constraint checks (2):** `MaxLatency` and `MaxInsertionLoss`.

**Shuffle preservation (1):** `ShufflePreservation`.

**Additional topology, placement, rendering, and physical feasibility (9):**
`PolarityConformance`, `TopologyConnectionCount`, `DegreeUniformity`, `PositionCompleteness`,
`NoPositionOverlap`, `RenderBudget`, `ConnectorYBounds`, `ConnectorWithinRack`, and
`CableLengthFeasibility`.

### Constraint-Solved (Z3)

| Module | File | Usage |
|--------|------|-------|
| Intent tier resolution | `crates/fabric-expand/src/solver.rs` | Z3 constraints for switch counts, port splits, and rack density |
| Solver regression tests | `crates/fabric-expand/tests/solver_tests.rs` | Public example coverage for solver-backed expansion |

Z3 is the only tier-sizing path used by native intent expansion. The browser
Fiddle cannot link native Z3 and retains an explicitly isolated arithmetic
resolver; structure expansion on both paths still uses deterministic allocation
and post-expansion validation.

---

## Gap 1: Expansion Pipeline ~~Has No Formal Spec~~ RETIRED

**Retired (2026-11-02):** This gap modeled the removed intent expander and its `expansion_invariants.rs` suite. The Rust witnesses were deleted with that path; retiring the TLA+ model is RT-ARCH-776. The text below is the historical record.

**Status: BOUNDED FORMAL MODEL RECORDED (2026-03-29)**

`ExpansionPipeline.tla` specifies connection allocation invariants (port allocation uniqueness, NIC coverage, plane isolation, non-empty output, destination port uniqueness). The Rust `expansion_invariants.rs` suite exercises the materialized properties that `FabricDef` represents authoritatively: port/destination uniqueness, NIC coverage, and non-empty output. Logical plane assignment is tested at the typed planner/domain boundary; the former post-hoc E5 check inferred planes from path spelling, was never called, and has been removed. The Python oracle generators have been removed in favor of proptest-based conformance testing.

**What's now covered:**
- Port allocation uniqueness (no port used twice across patterns) -- `ExpansionPipeline.tla` PortAllocationUniqueness
- NIC coverage (every NIC gets exactly one connection) -- `ExpansionPipeline.tla` NicCoverage
- Plane isolation (clos_planes never crosses planes) -- `ExpansionPipeline.tla` PlaneIsolation and typed CLOS planner/domain tests
- Non-empty output (satisfiable patterns produce connections) -- `ExpansionPipeline.tla` NonEmptyOutput
- Destination port uniqueness -- `ExpansionPipeline.tla` DstPortUniqueness

**What remains unspecified:**
- Connector ID uniqueness (covered by post-hoc validator `check_bind_ports_unique`)
- Cable length correctness (covered by proptest in `cable_routing_invariants.rs`)
- Medium preservation (covered by topology integration tests)

**Original priority:** P0 | **Original effort:** Large (4-6 weeks)

**Next step:** Keep the proptest generators aligned with new expansion features.

---

## Gap 2: ~~Physical Fiber Layer Unspecified~~ CLOSED FOR RECORDED SCOPE

**Unwitnessed (2026-11-02):** the `arb_physical_fiber_model` generator and `physical_fiber_invariants.rs` suite named below were deleted with the intent path, so nothing in the tree checks this closure now. The text below is the historical record.

**Status: PROPERTY-TESTED FOR THE RECORDED INVARIANT SET (2026-05-21)**

`crates/fabric-verify/tests/physical_fiber_invariants.rs` adds direct proptest
coverage for the compositional `Strand`/`Connector`/`Cable`/`Bundle` model,
independent of fixture expansion. The generator in
`crates/fabric-verify/src/generators.rs` creates bundled and unbundled cables
with partial connector occupancy and varied connector capacities so failures
shrink to small physical counterexamples.

**What's now covered:**
- Strand endpoints: every strand has distinct A/B connector positions and both
  ends are materialized in the corresponding connectors
- Connector capacity: occupied positions never exceed connector capacity and
  occupied slots reference existing strands
- Cable integrity: cables reference two real connectors; listed strands point
  back to the cable, share its length, and terminate at its connectors
- No orphan strands: every strand belongs to exactly one cable and appears in
  exactly two connector positions
- Bundle membership: bundle cable lists and cable reverse pointers agree, and
  bundled cables share a consistent route

**Result:** The physical fiber model now has property coverage for the original
Gap 2 invariant set. Formal TLA+ coverage can still be added as defense in
depth if the model grows more complex.

**Original priority:** P2 | **Original effort:** Medium (2-3 weeks)

**Next step:** Keep the physical generator aligned with breakout features as
they land. First-class one-sided and multi-ended cable assemblies remain open
under RT-ARCH-105; heterogeneous panel-cross display metadata remains
direction-dependent under RT-ARCH-106; ordered mixed-width lane-panel schedules
remain open under RT-ARCH-107.

---

## Gap 3: Graph Construction Physical Refinement Is Partial

**Status: REPRESENTABLE PHYSICAL FACTS PROVED; PARALLEL IDENTITY OPEN**

`crates/fabric-verify/tests/graph_construction_invariants.rs` proves an exact endpoint/strand-count
round-trip. Over generated CLOS topologies it builds the `FabricDef`, builds the `FabricGraph`,
extracts the inter-device endpoint multiset, and asserts a bijection with the original
`ConnectionDef`s. Intra-switch crossbar edges are classified separately and reconciled against
`num_edges()`. A second property asserts exact port-path resolution stability.

**What's now covered:**
- Design-connection ↔ graph-edge bijection (no dropped/phantom edges; strand counts match per endpoint pair)
- Crossbar star edges separable and fully reconciled with total edge count
- Port-path resolution correctness and stability (`switch.pN` → stable, unique vertex)
- Exact explicit source port-bank ownership and cardinality
- Exact represented edge length and strand ordinal
- Exact logical cable/failure-domain identity, including collision-witness bytes
- Exact complete public segment membership for multi-segment routes

**Still open:** GraphIR cannot yet distinguish parallel source cable rows that share one endpoint
pair. The lower validator rejects that source shape as ambiguous instead of conflating its cable
identities, so this is a fail-closed representational gap rather than an authority bypass.
RT-ARCH-058 remains In Progress until that identity is represented.

**Original priority:** P1 | **Original effort:** Medium (2-3 weeks)

**Next step:** Complete RT-ARCH-058 with a distinct identity for parallel same-endpoint source
cables; keep internal forwarding outside the physical cable relation.

---

## Gap 4: Validation Is Post-Hoc, Not Constructive

**Current state:** The validator suite in
`crates/fabric-verify/src/validate.rs` separates authority by type.
`validate_all_checked` and the compact checked entry points require a
`CheckedResolvedDesign`. Bare intent/certificate/FabricDef/GraphIR parts can
only enter `diagnose_all_parts` or the other explicitly diagnostic APIs, whose
outcome is marked `NoCheckedExpansionWitness`.

Production constructs that checked unit for the exact native slice implemented
by `project_resolved_expansion_contract`. A supported build persists the full
`root.intent → resolve → expand → lower → certify` chain and graph-directory
validation reopens and rechecks all source, catalog, contract, FabricDef,
GraphIR, and certificate evidence. If projection returns the typed
`UnsupportedSource` result, the CLI emits
`trust.resolved_design_certificate_unavailable` and persists only an
independently rooted `root.fabricdef → lower.fabricdef_to_fabricgraph` receipt.
Projection contradictions and checked-refinement failures are hard errors and
cannot silently downgrade to diagnostics. The same mode-specific report drives
`racktwin validate` and the `build`/`design`/`import` gate. Validation is still
post-hoc at several library boundaries: public model types and some APIs can
construct or consume a bare invalid `FabricDef`, and `materialize()` itself
does not run the CLI gate.

**What gates production today:** `run_design_checks` aggregates three independent check families:

- `fabric-validate` intent, structure, and graph checks selected for the topology family;
- `fabric_verify::invariants::check_all_fabricdef_invariants`, including E1–E8, MK0–MK6,
  R1–R5, and C7 physical/materialization obligations;
- for supported intent-backed inputs, `validate_all_compact_prepared` over the
  complete checked design; or, when projection explicitly reports unsupported authored behavior,
  `diagnose_materialized_compact_prepared`, which runs the applicable exact
  materialized checks but does not make certificate topology, GraphIR
  ownership, or shuffle claims.

The same distinction is enforced at the public verifier API. Raw
`IntentSpec + FabricDef` callers use `diagnose_materialized`, whose
`DiagnosticValidationOutcome` always carries
`NoCheckedExpansionWitness` and requires the explicitly named
`violations_for_diagnostic_review` or
`into_violations_for_diagnostic_review` accessor; it does not dereference to a
bare finding slice. Prepared raw compact validation returns
`DiagnosticCompactValidationOutcome`; it exposes paging and the explicitly
named `diagnostic_checks_passed` convenience query, but cannot dereference to
the checked compact outcome or call its authoritative-sounding `passed`
method. The deprecated `validate_materialized` compatibility name returns the
same authority-bearing diagnostic type rather than a bare finding vector.

The authored hop bound is `RT_MAX_HOP_COUNT`. fabric-engine `verilog_hops.rs`
enforces it at compile and admission, over exact graph-edge hops between the
compute NICs of each hop domain, including the graph edges of switch crossbar
traversal; a violation is a constraint rejection that reads `hop domain ...:
path ... is N graph-edge hops, exceeding M`, and the build refuses. No
validate check measures it: the former `graph.path_length_bound` name was
registered but never run, so filtering on it gave a vacuous pass. It is no
longer a check name, and `--checks` and `--deny-warning` reject it like any
unknown name (VAL-4). The CLI check-name registry is derived from the graph
checks production runs (`fabric_validate::graph::production_graph_checks`).
`analyze --reachability` reports the longest required in-domain shortest path
under `--routing any` or `valley-free` (RT-ARCH-772).

Both `racktwin validate`'s exit code and the build/design/import gate reuse the same criterion — `report.passed` (`failed_errors == 0`; warnings never block) — so "does `validate` pass" and "does the gate pass" can't disagree. `--skip-validation` bypasses the gate on `build`/`design`/`import`, but it is not silent: it prints `WARNING: validation skipped (--skip-validation)` to stderr before proceeding.

**What's tested:** Trust tests prove that only a complete five-link receipt can
construct `CheckedResolvedDesign`; unsupported inputs remain rooted at
`root.fabricdef`. Real resolver → projector → production-expansion mutations
cover hierarchy, placement, ports, optics, connectors, routes, topology, and
supported fixed/range/auto selection evidence; plane-count admission is intentionally
fixed-one/singleton-one only. Focused verifier suites exercise both the
checked APIs and explicit diagnostic outcomes. CLI integration builds the
checked-in example, persists and reopens the complete chain, verifies
unsupported-input warnings and absent trust payloads, and fails closed on
unknown check filters.

**What's missing:**

- Insertion-time invariant enforcement, such as a builder that rejects invalid mutations.
- Broader checked projection support beyond the exact one-plane, direct,
  two-tier slice; unsupported authored behavior remains diagnostic-only and
  receives no intent-derived witness. RT-ARCH-108 owns the missing trust binding
  for dedicated plane-to-leaf-row placement.
- Type-level APIs requiring `Validated<FabricDef>` at every downstream library boundary rather
  than relying on the CLI to establish the checked chain.
- A distinct GraphIR identity for parallel source cable rows sharing the same endpoint pair
  (RT-ARCH-058), plus the other open formal PRD gaps listed in
  `formal/tla/prd/findings.md`.
- Explicit applicability contracts for structure-only and imported inputs that cannot supply an
  intent-backed certificate.

**Risk:** High for authoritative intent-derived use. Common CLI output paths
fail closed on Error-severity findings and share one report, but only the
explicit supported slice receives a checked predecessor. Broader inputs remain
diagnostic, and a library caller can also bypass the gate with a bare
`FabricDef`.

**Priority:** P2 | **Effort:** Large (4-8 weeks)

**Next step:** Extend RT-ARCH-060 coverage without weakening its fail-closed
boundary, complete RT-ARCH-034/058, and require checked inputs at
materialization, artifact, and reconciliation boundaries while preserving
explicit diagnostic contracts for unsupported or provenance-free inputs.

---

## Gap 5: ~~No End-to-End Composition Proof~~ RETIRED

**Retired (2026-11-02):** This gap modeled the removed intent pipeline (resolve, materialize, candidate decode) and its `composition_invariants.rs` proptest over random intents. The Rust witnesses were deleted with that path; retiring the TLA+ model is RT-ARCH-776. The text below is the historical record.

**Status: BOUNDED FORMAL MODEL RECORDED (2026-03-29)**

`PipelineComposition.tla` is an abstract lowering contract, not a proof of the Rust pipeline; tier sizing is checked separately in `IntentExpansion.tla`. It carries endpoint identity and strand multiplicity through resolve, materialize, candidate decode, and validation, with graph crossbars as explicit additions and injected candidate faults (dropped vertex, dropped strand, rewire). Proptest suite `composition_invariants.rs` generates random intents, runs the full pipeline, and asserts the corresponding Rust-side properties.

**What's now covered:**
- Resolved endpoints equal the requested endpoints at every later stage -- `PipelineComposition.tla` StageIdentity
- An accepted graph has exactly the expected vertices and edges, including explicit crossbars -- `PipelineComposition.tla` ExactGraph
- Candidate, accepted, and rejected stages carry exact vertex/edge counts -- `PipelineComposition.tla` ExactCounts
- Only a fault-free candidate is accepted -- `PipelineComposition.tla` DecisionCorrect
- Fault-free input reaches acceptance and corrupted candidates reach rejection -- `PipelineComposition.tla` SuccessfulCompletion and CorruptRejection (liveness)
- Proptest `arb_intent_yaml` generator produces random valid intents for full-pipeline testing

**Original priority:** P1 | **Original effort:** Medium (2-3 weeks)

**Next step:** Extend composition properties as new intent features land.

---

## Gap 6: ~~Native Heuristic Expansion Path Is Unsound~~ RETIRED

**Retired (2026-11-02):** This gap modeled the removed `fabric-expand` tier resolver; native Verilog designs author their counts. The text below is the historical record.

**Status: NATIVE PATH REPLACED BY Z3 RESOLUTION IN THE RECORDED SNAPSHOT (2026-07-09)**

Native intent expansion now invokes the Z3 tier resolver once, inside the shared
resolution pipeline, and uses that result without a heuristic-first wrapper or
post-solver count repair. Fixed values and ranges are solver constraints, so an
infeasible declaration is rejected instead of being silently bumped. The old
arithmetic resolver remains only for the browser Fiddle/Wasm build, where the
native Z3 library cannot be linked.

**What's now covered:**
- Native tier chaining and endpoint capacity are hard Z3 constraints per plane
- Fixed counts and range bounds/steps are preserved or rejected as unsatisfiable
- Native CLI, engine, trust, and verify consumers use the same canonical resolver
- Fiddle/Wasm arithmetic sizing is isolated and labeled as a reduced-capability path

**Original priority:** P0 | **Original effort:** Small (1 week)

**Next step:** Keep Fiddle capability snapshots explicit about intents its
arithmetic-only environment cannot render.

---

## Gap 7: ~~Cable Routing Has No Specification~~ CLOSED FOR RECORDED SCOPE

**Status: BOUNDED FORMAL MODEL RECORDED (2026-03-29)**

`PanelAllocation.tla` specifies cable routing invariants (panel capacity, panel balance, route completeness). Proptest suite `cable_routing_invariants.rs` generates panel layouts and cable routes and asserts these invariants.

**What's now covered:**
- Panel capacity (no panel overloaded) -- `PanelAllocation.tla` PanelCapacity
- Panel balance (R4, panel-balance/v1: every patched termination has an allocated wired partner on the opposite face; route-allocation balance, not declared capacity) -- `PanelBalanceSemantics.tla` R4Holds; allocator form `PanelAllocation.tla` PanelBalance
- Panel port conservation (E4, panel-balance/v1: declared catalog-relative active-pair capacity is equal on both faces) -- `PanelBalanceSemantics.tla` E4Holds
- Route completeness (every through-panel connection has both legs) -- `PanelAllocation.tla` RouteCompleteness
- Cable length positivity and consistency -- proptest `cable_routing_invariants.rs`
- Proptest generators for panel layouts and cable routes

**What remains unspecified:**
- Rack elevation overlap detection (cables don't pass through occupied rack units)
- Cable reach validation (cable length <= max reach for its medium)

**Original priority:** P1 | **Original effort:** Medium (2-3 weeks)

**Next step:** Extend routing properties to rack elevation and cable reach checks.

---

## Priority Matrix

| Rank | Gap | Risk | Effort | Risk/Effort | Rationale |
|------|-----|------|--------|-------------|-----------|
| ~~1~~ | ~~Gap 6: Native heuristic unsoundness~~ | ~~Critical~~ | ~~Small~~ | ~~Highest~~ | **RETIRED** (2026-11-02) — the expansion path was removed |
| ~~2~~ | ~~Gap 1: Expansion pipeline spec~~ | ~~Critical~~ | ~~Large~~ | ~~High~~ | **RETIRED** (2026-11-02) — the expansion path was removed |
| ~~3~~ | ~~Gap 5: Composition proof~~ | ~~High~~ | ~~Medium~~ | ~~High~~ | **RETIRED** (2026-11-02) — the intent pipeline was removed |
| ~~4~~ | ~~Gap 7: Cable routing spec~~ | ~~High~~ | ~~Medium~~ | ~~Medium~~ | **CLOSED FOR RECORDED SCOPE** — PanelAllocation.tla + proptest (2026-03-29) |
| 1 | Gap 3: Complete physical GraphIR refinement | High | Medium | High | Representable physical facts are proved; RT-ARCH-058 parallel same-endpoint identity remains |
| ~~6~~ | ~~Gap 2: Physical fiber spec~~ | ~~Medium~~ | ~~Medium (2-3w)~~ | ~~Low~~ | **CLOSED FOR RECORDED SCOPE** — physical fiber proptest suite (2026-05-21); its witnesses were deleted |
| 2 | Gap 4: Constructive types | Medium | Large (4-8w) | Lowest | Type refactoring after production runtime gating |

## Dependency Graph

```
Gap 6 (native Z3 resolution) ── RETIRED
Gap 1 (expansion spec) ── RETIRED
  ├──→ Gap 5 (composition) ── RETIRED
  └──→ Gap 3 (complete physical GraphIR refinement) ── PARTIAL / RT-ARCH-058
Gap 7 (cable routing) ── CLOSED FOR RECORDED SCOPE

Gap 2 (physical fiber) ── CLOSED FOR RECORDED SCOPE, now unwitnessed

Gap 4 (constructive types) ── depends on all others stabilizing the invariant set
```

## Change Log

### 2026-08-08: Representable GraphIR lower facts proved

The trusted `FabricDef → FabricGraph` validator now compares every physical edge fact that both
models represent: explicit port ownership, strand multiplicity and ordinal, length, logical
cable/failure-domain identity, and complete public segment membership. It streams borrowed packed
edge evidence and materializes diagnostic strings only on mismatches. Mutating any covered fact
prevents the lower receipt from being minted. RT-ARCH-058 remains open only for a distinct GraphIR
identity for parallel source cable rows sharing one endpoint pair.

### 2026-07-09: Canonical intent and physical-lane fixes

- **EXP-3:** Native product surfaces now share one Z3 tier-resolution path;
  only the browser Fiddle/Wasm build retains its isolated arithmetic resolver.
- **EXP-4:** Fixed tier values and range bounds/steps are Z3 constraints and are
  never silently rewritten by a post-resolution repair pass.
- **EXP-5:** Breakout allocation groups logical lane pairs by physical connector
  face, using every derived face position rather than stranding panel capacity.
- Transceiver lane count is derived from canonical connector active-pair profiles, and exact
  per-pair rate is derived as aggregate transceiver capacity divided by that count. Physical
  positions and cable strands are not active-pair oracles.
- Hall-local tier scope is authored explicitly (`cabling.leaf_to_spine.scope:
  hall`); deployment size and spare port capacity no longer infer isolation.

### 2026-07-07: Correctness review fixes

A 19-task correctness review (branch `fix/correctness-review-2026-07-06`) audited the fabric pipeline top to bottom — graph analysis, validation, structural expansion, BOM generation, drift detection, materialize determinism, and cut-sheet parsing — and fixed the following, one line per Review-ID:

- **TEST-1:** Restored the GB200 Aria reference fixture to its correct (non-regressed) state.
- **GRA-1:** The spine articulation-point (SPOF) check now reports only articulation points that separate compute nodes from each other, not every cut vertex in the spine.
- **GRA-2:** `are_connected()`/`shortest_path_length()` now traverse failed edges in a consistent order, removing an ordering-dependent false result.
- **VAL-3:** `assert_full_reachability()` is now implemented; it was previously a stub that always passed.
- **VAL-4:** `racktwin validate --checks <name>` now rejects unknown check names instead of silently matching nothing and reporting a vacuous pass; pass/fail is always computed from the full, unfiltered report before display filtering is applied.
- **VAL-6:** A non-top tier with zero uplinks is now an oversubscription `Error` (infinite oversubscription) instead of passing silently.
- **VAL-2:** `racktwin build`, `design`, and `import` now gate on the same validation check set `racktwin validate` runs and refuse to produce output on any Error-severity finding; `--skip-validation` overrides this but prints a loud warning first. See Gap 4 for the exact check set and for the corrected (previously false) claims about `validate_all()`.
- **EXP-1:** The heuristic (non-Z3) expansion path now enforces endpoint-to-leaf downlink capacity, matching the solver path.
- **EXP-2:** Cross-domain destination-port overlap is now rejected instead of silently overwriting connections.
- **EXP-6:** Plain patterns prune surplus target ports before mate-key evaluation. Reserved sentinel keys are hard errors everywhere; unmatched source demand fails during candidate planning.
- **BOM-1:** Bill-of-materials totals are now computed per currency instead of summing mixed-currency prices as if they were the same unit.
- **BOM-2:** Strand tags are derived from the connector table; unknown strand counts no longer silently fall back to an LC tag.
- **BOM-3:** Compute and rack BOM lines are now grouped by part instead of one row per device.
- **BOM-4:** Transceivers now appear as their own BOM/costed-BOM lines, including form-factor tags.
- **DRF-1:** `capture()` now records real observed state.
- **DRF-2:** Cross-kind delta keys are normalized at diff time, removing phantom drift between differently-shaped observed/desired records of the same entity.
- **REP-1:** `materialize()` output is now deterministic across repeated runs on the same input.
- **PHY-1/PHY-2:** Cut-sheet import now rejects duplicate connector IDs and parses cable lengths strictly instead of tolerating malformed values.

**Known remaining issues (2026-07 review, not yet fixed):**

- **EXP-7:** Incremental re-expansion can leave stale template digests after a topology change. Retired: the expansion path was removed.
- **DRF-4:** Workspace writes are not atomic, and stale plans can be applied. Now RT-ARCH-768.
- **PHY-3:** Connector-type lookup is case-sensitive and can silently split one strand count across two "different" connector types. Not re-checked since 2026-07.
- **PHY-4:** Inferred cable lengths use Euclidean distance with zero slack; polarity is never materialized, and the polarity validator (VAL-5) always derives `TypeA` regardless of actual strand mapping. Zero slack is now RT-ARCH-754; polarity has not been re-checked.
- **SIM-1:** Chaos repair does not preserve node/link identity, and RNG state does not resume correctly across simulation steps. Now RT-ARCH-772.
- **SIM-2:** Simulation stats still use an incast `dst=0` sentinel and report a cumulative (not
  windowed) `avg_queue_depth`; rack aggregation now uses exact typed ownership. Addressed in code
  by RT-ARCH-168, RT-ARCH-170 and RT-ARCH-171; their final gate is pending.

The exact verifier now has a production call site through `run_design_checks`; Gap 4 remains open
because bare library APIs do not universally require the validated wrapper.

### 2026-05-21: Gap 2 closed

`physical_fiber_invariants.rs` now property-tests the physical model directly:
strand endpoint materialization, connector capacity, cable integrity, no orphan
strands, and bidirectional bundle membership/route consistency. A new
`PhysicalFiberModel` generator produces small shrinkable physical hierarchies
with varied capacities and bundle assignments.

At that point the original inventory treated only Gap 4 as open. The 2026-07 formal PRD audit
later separated endpoint multiplicity from complete physical GraphIR refinement and reopened that
portion of Gap 3 as RT-ARCH-058.

### 2026-05-16: Gap 6 and the endpoint portion of Gap 3 closed

**Gap 6 (heuristic unsoundness):** `resolve_intent()` gained a post-resolution
cascade capacity check (`expand_intent.rs:1340-1376`) that bumps upper-tier
`count_per_plane` until each tier pair satisfies `lower.count × lower.uplinks ≤
upper.count × upper.downlinks` per plane, recording a `ResolutionDecision` per
adjustment. This closes the last known unsoundness in the heuristic expansion
path; the corresponding entry was removed from `docs/known-limitations.md`.

**Gap 3 (graph construction):** `graph_construction_invariants.rs` proves the
`FabricDef → FabricGraph` endpoint/strand-multiplicity round-trip via a design-connection ↔
graph-edge bijection (crossbar edges reconciled separately) plus port-path
resolution stability. The later PRD audit showed that this does not prove every represented
physical `EdgeAttrs` field; RT-ARCH-058 owns that residual refinement.

Of the 7 original gaps, 2 remained open after this round (Gaps 2 and 4); Gap 2
was subsequently closed on 2026-05-21 (see above), leaving 1 open in that inventory. The
physical-attribute portion of Gap 3 was later reopened.

### 2026-03-29: Gaps 1, 5, 7 formally specified

Three new TLA+ specifications and corresponding proptest suites close the three highest-priority open gaps:

- **Gap 1 (Expansion Pipeline):** `ExpansionPipeline.tla` specifies 5 connection allocation invariants. Proptest suite `expansion_invariants.rs` exercises them over generated inputs.
- **Gap 5 (Pipeline Composition):** `PipelineComposition.tla` specifies 4 cross-stage invariants. Proptest suite `composition_invariants.rs` generates random `IntentSpec` values and runs the full pipeline.
- **Gap 7 (Cable Routing):** `PanelAllocation.tla` specifies 3 cable routing invariants. Proptest suite `cable_routing_invariants.rs` generates panel layouts and routes.

The Python oracle generators (`gen_expansion_conformance.py`, `gen_conformance_tests.py`) were removed. Conformance testing now uses proptest suites in `fabric-verify` exclusively, eliminating the risk of TLA+/Python/Rust three-way drift.

Of the 7 original gaps, 4 remained open after this round (Gaps 2, 3, 4, 6); later work closed Gap 6,
Gap 2, and Gap 3's endpoint-multiplicity portion. Complete physical GraphIR refinement remains
tracked by RT-ARCH-058.
