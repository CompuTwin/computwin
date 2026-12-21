# Adversarial consistency findings

These findings were reviewed on 2026-07-20 against a working tree based on
commit `15bf4c8030163be218b4f54420e21ad1538158d6`. This file does not bind the
uncommitted candidate bytes, so present-tense findings are audit leads rather
than release evidence and must be revalidated against a committed tree.
Line numbers are intentionally omitted from the normative mapping;
`requirements.json` uses symbol/text witnesses so the traceability checker
detects drift. Severity reflects the risk of treating current output as a
construction oracle.

## Critical

1. **Hash-only FabricDef trust roots (`RT-PRD-TRUST-001`).**
   `fabric_trust::validate_fabricdef_root` hashes arbitrary `FabricDef` values
   without semantic obligations, and several production CLI/import/workspace
   paths call it. A digest proves identity, not correctness.

2. **Incomplete materialized refinement (`RT-PRD-TRUST-002`).**
   Materialized trust now proves exact cable, strand, connector, panel,
   endpoint-bank, and source-identity slices and rejects the recorded deletion
   and mutation forgeries. It still does not prove complete rack, remaining
   device metadata, bundle, BOM, facility/route, or provenance bijections, so
   the whole physical refinement requirement remains partial.

3. **Bare operational plans (`RT-PRD-PLAN-001`).**
   Work-order generation accepts a generically persisted `ReconcilePlan` that
   is not bound to desired GraphIR, observed evidence, lens/scope, policy, or
   approval.

4. **Internal forwarding is a cable (`RT-PRD-FORWARD-001`, `RT-PRD-FAIL-001`).**
   Crossbar star edges are built with `EdgeAttrs::new("CROSSBAR:...")`, enter
   cable registries, and can be enumerated as physical cable failures.

5. **Cable schedule is not a reconstruction oracle (`RT-PRD-SCHEDULE-001`).**
   Export omits per-row medium, endpoint roles, polarity, bundle/status, and
   provenance required by exact import. Existing round-trip tests fabricate or
   inject missing facts.

## High

6. **Artifact receipts are incomplete (`RT-PRD-ART-001`,
   `RT-PRD-ART-002`).** The validated materialized BOM sidecar and panel
   manifest now bind exact emitted bytes. Schedules, labels, work orders, and
   costed BOMs still lack complete byte/input-digest receipts, no production
   verifier consumes the BOM receipt, and multi-file BOM emission lacks one
   atomic output-set commit/rollback contract.

7. **The formal hard-constraint oracle models the wrong obligations
   (`RT-PRD-CONSTR-001`).** Production parsing now rejects every unsupported
   hard-looking field and checked validation binds and enforces
   `max_hop_count`, but `AuthoredConstraintsAreDischarged` still hard-codes
   Capacity/Connectivity/Power at FabricDef. TLC therefore cannot detect a
   dropped max-hop obligation or unsupported-field acceptance.

8. **Safe identity-derived paths are not yet repository-wide
   (`RT-PRD-SAFEIO-001`).** Panel face sheets now use fixed versioned digest
   filenames, an exact ID/path/digest manifest, and descriptor-anchored Unix
   publication. The portable non-Unix fallback remains path-based, and the
   encoding/publication contract does not yet cover every future
   identity-derived artifact family.

9. **Graph lowering invents ports (`RT-PRD-PORT-001`, `RT-PRD-GRAPH-002`).** A
   switch with `num_ports` and an empty PortDef vector gets synthesized port
   identities during lowering, after the point where exact evidence is required.

10. **N-1 ignores declared domains (`RT-PRD-ANALYSIS-001`).** Full-mesh checks
    respect persisted reachability domains; N-1 checks the global compute set,
    which can misreport intentionally isolated halls/planes.

11. **Viewer boundary is partially implemented (`RT-PRD-BOUND-001`,
    `RT-PRD-VIEW-001`).** The server binds IPv4 loopback, logs its actual
    address, sends no CORS grants, and rejects non-exact Host/Origin
    authorities (RT-ARCH-042). Logical compact IDs are now versioned and
    collision-witnessed (RT-ARCH-047). Final qualification (`make test-k8s`)
    and the remaining evidence-only rendering obligations stay open.

12. **Money is binary floating point (`RT-PRD-PRICE-001`).** Price and totals use
    `f64` and decimal formatting that cannot represent ISO currencies with
    different exponents or guarantee deterministic rounding.

13. **Active-pair evidence does not yet survive every validation boundary
    (`RT-PRD-OPTIC-001`).** The DSL catalog now distinguishes physical
    positions, explicit active Tx/Rx pairs, and unused positions, and it derives
    exact rational rates. GraphIR retains connector shell/position capacity but
    does not yet bind a versioned connector-profile/catalog witness. Standalone
    graph validation now refuses to infer lane pairs from physical strand totals
    and reports that authoritative lane evidence is unavailable. Simplex is a
    valid zero-active-pair physical shell and is not evidence for an optical
    pair; SN is a two-position, one-pair duplex profile.

## Medium and documentation contradictions

14. Workspace non-timeline documents use generic unversioned serde decoding
    (`RT-PRD-WS-001`).
15. `cmd_apply` generates artifacts and a local event rather than applying
    physical state (`RT-PRD-APPLY-001`).
16. Viewer logical aggregation uses compact unwitnessed hashes as keys; exact
    tuple identity/collision witnesses are required (`RT-PRD-VIEW-001`).
17. Cable kind and display IDs still depend on mate-key spelling/sorted ordinals
    in places, making unrelated insertion capable of identity churn
    (`RT-PRD-HIER-001`).
18. Structure-only graph paths default reachability scope to global, so a
    structure document cannot express all intent-backed isolation obligations
    (`RT-PRD-GRAPH-001`).
19. An earlier audit statement about a bare `validate_all` production caller is
    obsolete. The current CLI composition root is
    `run_design_checks_with_graph`: it calls
    `validate_all_compact_prepared` for a `CheckedResolvedDesign`,
    `diagnose_materialized_compact_prepared` for intent-backed diagnostics, and
    the structure-only invariant path otherwise. This distinction must remain
    explicit in correctness documentation and mapped evidence.
20. Public commands now use YAML topology entry points and strict cut-sheet
    examples author medium, but the canonical gate has no executable docs-policy
    check preventing those contracts from drifting (`RT-PRD-ENTRY-001`).
21. The canonical k8s gate omits native Godot runtime and desktop package lanes
    (`RT-PRD-TEST-001`).
22. Existing focused formal specs are mostly bounded algorithm snapshots and do
    not by themselves specify codecs, trust, persistence, artifacts, pricing,
    viewer/Wasm, or workspace lifecycle. `CompuTwinPRD.tla` supplies the missing
    composition-level state machine.
23. VISION now classifies billion-edge operation and high
    evaluation-throughput as future targets, but no versioned executable
    release profile can promote either target into a product contract
    (`RT-PRD-SCALE-001`).
24. Packet and chaos execution have seeded tests, but no complete formal
    transition/refinement model for timing, aggregation windows, and typed event
    identity (`RT-PRD-SIM-001`).

## Native retirement traceability (2026-10-20)

The historical bounded models remain executable specifications, not claims that
retired authoring APIs still ship. RT-PRD-EXP-001, RT-PRD-EXP-002,
RT-PRD-EXP-003, RT-PRD-PAIR-001 and RT-PRD-WEB-001 are explicit gaps after
retirement of the intent solver, mate-key expansion and portable Wasm preview.
Their native successor contracts now live separately in catalog schema 3 and
NativePipeline.tla under RT-ARCH-393; they do not satisfy retired API claims. The shared
packed cable-format golden remains a live native regression in the TLA gate.

RT-PRD-RECON-001 is partial pending exact-candidate release qualification. The
independent native multiset oracle now covers every partition, duplicate
multiplicity, scope and lens, with six killed production mutants. Existing
scope/summary checks are retained. RT-ARCH-393 records the focused evidence;
no historical implementation is reported as implemented.

## Resolved during this audit

- `RT-PRD-PHYS-001` now represents `MvConnector.medium` as optional, preserves
  absence for unmated structural connectors, and rejects missing or
  contradictory exact medium only when endpoints form a cable. The regression
  is `materialization_preserves_unmated_connector_medium_absence`.
- `RT-ARCH-055` makes `PhysicalIsolation.tla` declare and select a concrete
  behavior, so both feasible and infeasible configs evaluate their invariants
  over a reachable state. The canonical TLC runner now rejects a missing state
  summary or zero distinct states instead of trusting a successful exit code.

## Resolution rule

Fixes should start from a red conformance/regression test, preserve the exact
vs guided/Fiddle boundary, update the mapped evidence, then change the catalog
status only after focused tests and the canonical full gate pass. Findings must
not be removed merely to make strict conformance green.
