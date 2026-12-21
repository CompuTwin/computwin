# CompuTwin formal product requirements

## Native successor obligations (2026-10-23)

The V1 authoring path is `design.v` plus `design.json`, specification JSON and
Tcl constraints. The historical Intent/Resolved/StructuralSpec pipeline below
remains a bounded historical specification. Its YAML, Z3, mate-key and portable
preview requirements are not assertions that those retired APIs still ship.
Historical gap statuses and all historical TLC configurations remain intact.

Catalog schema **3** adds a separately checked `native_successors` section;
schema 2 is rejected. Each successor has an input, transition, output and
rejection contract, native model obligations, exact live source witnesses and
Rust commands. `check_traceability.py --run-mapped-tests` runs these commands
as well as implemented historical requirements. Ignored proofs require an exact
target and test name with `--include-ignored`; successful commands must execute
passing tests, and the ignored proof must pass by its exact name. Captured Tcl
replay requires the trusted installation/evaluator pins from the installed
toolchain lane. Successor evidence never
promotes a historical requirement or makes `--require-conformance` pass.

| Historical requirement | Native successor |
| --- | --- |
| ENTRY-001 | Native Verilog project admission; strict typed structural/saved-model JSON boundaries and captured-source authority |
| EXP-001 | Complete finite authored-parameter enumeration and rank-least feasible selection with canonical ties |
| EXP-002 | Explicit native-only capability; no retired portable-preview fallback into checked output |
| EXP-003 | Deterministic structural lowering checked against captured specifications, Tcl and source identity |
| PAIR-001 | Typed Verilog attachment equivalence and globally unique terminal occupancy |
| WEB-001 | Bounded native tool capability and retained shared wire-format regression; portable preview remains retired |

`NativePipeline.tla` is the bounded successor specification: candidate creation
is separate from admission, exact source capture and supported input kind are
required, endpoint pairs and occupancy are exact, and finite selection must be
complete and rank-least. JSON acceptance denotes the checked authority boundary,
not diagnostic decoding of an unanchored saved model. The abstract schema/exact
flags represent decoder and source-binding obligations; TLC does not parse HDL,
JSON or Tcl. The captured fact set abstracts required project input classes,
not a requirement that every JSON document independently contains those files.
Live tests in the catalog supply the implementation evidence. Neither this
model nor any historical model alone proves Rust refinement.

The canonical TLA lane retains the 26 prior model configurations and adds this
native configuration, three reachable native-kind acceptance witnesses and ten
decision-clause mutation controls (kind, schema, exact source, capture, pairs,
occupancy, completion, rank, ties and preview). Dropping any native successor,
its configured obligations, source witness or executable mapping is rejected
by the traceability oracle.

The independent native reconciliation oracle consumes input occurrences by
linear matching, separately from the production hash indexes. Its 12,288
cases cover multiplicities zero through three, unequal per-occurrence lengths,
reversed endpoints, conflict-before-stale precedence, missing observed lengths,
all three lenses, external/all scopes and every partition category. It checks
exact diff endpoint/evidence multisets and summary totals. Existing native
scope/summary tests and the historical reconciliation model remain required.

## Viewer scope after browser retirement (2026-09-27)

The shipped public viewer is the native Godot application. Fiddle and the
embedded HTML viewer are retired. `RT-PRD-WEB-001` retains its stable ID for the
portable Rust/Wasm library: validate source capability and resource limits
before returning a non-authoritative preview. The model calls this stage
`PortablePreview`; it cannot produce a checked resolved-design witness.
`RT-PRD-TEST-001` now requires native unit/runtime/package checks and portable
Wasm builds alongside the core lanes. The canonical gate's missing native
checks remain an open gap, not a retirement exemption.

Status: executable behavioral oracle, revision 1
Scope: historical product oracle plus explicitly separated native V1 successors

## Product outcome

The target CompuTwin product turns supported, versioned design/observation
inputs into a deterministic, auditable physical-fabric model. From that same
checked model it builds GraphIR, answers scoped analysis and failure questions,
reconciles desired with observed state, and emits construction artifacts. No
downstream layer may make a fact more certain than its evidence.

The product succeeds when an engineer can review a compact topology source,
reproduce its exact physical expansion within the supported contract, prove
the applicable constraints and trust chain, identify every public
cable/connector/strand failure domain, and trace every operational output back
to checked inputs and exact bytes.

## Normative authority and as-built evidence

This PRD was derived from `AGENTS.md`, `README.md`, `docs/VISION.md`,
`docs/PITCH.md` (since retired), `docs/architecture.md`, `docs/graph-format.md`,
`docs/correctness-gaps.md`, the typed schemas and current implementation under
`crates/`, runnable YAML under `examples/`, existing TLA+ models, and the Rust,
diag, Wasm, and browser tests.

This PRD, `requirements.json`, and the configured TLA+ properties are the
normative target oracle. Current schemas, code, tests, and documents are
as-built evidence used to assign `implemented`, `partial`, or `gap`; they do not
override a normative rejection or exactness clause merely because the current
implementation behaves differently.

Future-looking VISION and PITCH statements are targets unless this oracle gives
them a construction contract and executable acceptance rule. Present
capability or measurement claims require named as-built evidence, an explicit
scope, and the applicable acceptance decision. Open tickets are planned
changes, not conformance evidence. Disagreement is never resolved silently:
`findings.md` and non-implemented catalog entries retain it until code, tests,
documents, and the full gate converge.

## Authoritative pipeline

```text
versioned bytes
  -> checked Intent
  -> Resolved facts (native exact solver; Fiddle is a separate preview)
  -> StructuralSpec with typed hierarchy/order
  -> checked FabricDef
       +-> checked MaterializedView -> construction artifacts
       +-> checked GraphIR -> scoped analysis / failure simulation
                            -> receipt-bound reconciliation plan -> work orders
       +-> local read-only evidence-only viewer
       +-> release evidence (explicit scale thresholds + every shipped test lane)
```

Every arrow has four mandatory clauses in `requirements.json`: input contract,
transition, output contract, and rejection behavior. `CompuTwinPRD.tla` makes
each transform publish an untrusted candidate first, explores faithful and
corrupted finite identity/hierarchy/ownership/cable/domain/evidence relations,
and permits only a
separate validator decision to check or reject that candidate. Checked output
cannot skip a checked source, and rejected candidates cannot publish downstream
analysis, plans, artifacts, or viewer claims.

Receipts are modeled as distinct values, not presence flags: a candidate binds
the digest of its exact predecessor; plans bind distinct desired, observed,
lens, scope, policy, and approval digests; artifacts bind materialized, catalog,
policy, and optional plan digests plus the emitted-byte digest. The bounded
corruption branches include stale plan input, missing physical inventory,
incorrect analysis claims, stale artifact input, and wrong artifact bytes.
When organizational approval is relevant, Core may validate and bind evidence
supplied by an external authority; Core does not mint that approval.

### Layer ownership

- L0 owns typed domain data and versioned structural contracts.
- L1 owns untrusted deterministic transforms: resolve, elaborate, expand,
  materialize, and GraphIR lowering.
- L2 owns validators, receipts, reconciliation, and analysis claims.
- L3 owns strict ingest and byte-producing egress.
- L4 owns orchestration and the local read-only viewer; it owns no physical
  facts and cannot mint trust.

A transform may compute a candidate, but only an applicable independent
validator may make it a checked input to persistence, analysis, artifacts, or
viewing.

## Evidence and exactness rules

### Identity and hierarchy

Semantic identity, node kind, parent, sibling order, traversal order, port
ownership, cable segment membership, and reachability scope are typed facts.
Display paths, labels, filenames, mate-key prefixes, and vector order are not
evidence and cannot reconstruct them.

Current GraphIR writers preserve typed identity and reachability scope supplied
by their input. Structure-only paths whose input lacks scope can still
synthesize `Global`; that is a tracked construction gap, not evidence recovery.
Legacy readers may expose legacy traversal but must return missing-evidence
errors for typed queries.

### Lane rate

The connector catalog must state active transmit/receive pair geometry. For a
transceiver with aggregate capacity `C` and connector faces with active pair
counts `p1..pn`:

```text
total_pairs = p1 + ... + pn
lane_rate   = C / total_pairs
```

This is an exact rational contract, even when it is not integral in Gbps.
Capacity and connector geometry are authored/catalogued; lane count and lane
rate are not separately authored overrides.

An 800 Gbps optic with two MPO8 faces carrying four active Tx/Rx pairs each has
eight pairs total and therefore exactly 100 Gbps per pair. The unit is Gbps,
not GB/s.

### Physical facts and inference

Exact core facts are authored, catalogued, observed, or absent. A mated cable
endpoint needs matching exact media. An unmated structural connector has no
cable medium. Missing medium never means Fiber; missing position/tier/faceplate
never means generic geometry.

Guided brownfield import is a distinct mode. It may propose a hypothesis only
when it records the field, proposed value, reason, confidence, and provenance.
The hypothesis is not exact evidence until explicitly confirmed.

Fiddle is the only intentionally narrower sizing surface. Its arithmetic sizing
and presentation layout are preview facts, cannot mint a native resolved
witness, and cannot flow into persisted core artifacts. Structure expansion is
shared after sizing.

### Graph and analysis

FabricDef-to-GraphIR lowering is a typed exact refinement: explicit PortDefs,
design connections/strands, hierarchy ownership, scope, and public physical
failure identities are preserved bijectively. Internal switch forwarding is a
separate typed relation, never a physical cable or cut candidate.

Reachability and N-1 obligations are evaluated inside the persisted declared
scope. The bounded composition model has two distinct parallel physical cable
IDs and removes each cable in turn; connectivity must remain inside each
declared domain. Internal forwarding is a different typed relation and is not
eligible for that removal. Exact results cover the whole declared population. Approximate results
state requested, sampled, and total populations and do not scale observed
counts into exact claims.

### Operational output

Artifacts require checked materialized input. Work orders additionally require
a plan receipt bound to desired graph, observed snapshot, lens/scope, evidence
policy, and any approval evidence supplied by an external authority. Core
checks and binds supplied approval evidence; it does not issue organizational
approval. Every emitted file has a digest/manifest binding exact bytes plus all
external catalogs/policies. Pricing matches exact part identity and uses
explicit decimal currency semantics.

Opaque IDs are data, not paths. Artifact filenames use an injective safe
encoding and a manifest; containment is checked before any write.

## Functional surface

The stable requirements in `requirements.json` cover:

- strict authored/reference ingest and native/Fiddle expansion;
- supported topology families, hierarchy, mate keys, panels, and optics;
- GraphIR persistence, validation, analysis, and failure simulation;
- strict/guided observation, scoped reconciliation, workspace history, and
  apply semantics;
- validated schedules, BOMs, labels, face sheets, work orders, and pricing;
- local read-only viewer, Wasm/Fiddle capability, packet/chaos simulation;
- scale acceptance and the canonical cross-surface release gate.

The JSON catalog is normative for detailed construction and rejection clauses;
this document is the readable overview.

### Normative requirement inventory

`requirements.json` is the single editable registry of stable requirement IDs
and their executable formal-property mapping (RT-ARCH-070). The inventory below
and the TLA `RequirementIds`, `RequirementInvariantMap` and
`RequirementObligation` block are generated from it by
`generate_requirements.py`; do not edit them by hand. The formal gate fails on
stale generated output and never rewrites it. Adding or retiring an ID is a
deliberate registry change followed by regeneration.

<!-- REQUIREMENT-INVENTORY:START -->
- `RT-PRD-BOUND-001`
- `RT-PRD-CODEC-001`
- `RT-PRD-ENTRY-001`
- `RT-PRD-REF-001`
- `RT-PRD-EXP-001`
- `RT-PRD-EXP-002`
- `RT-PRD-EXP-003`
- `RT-PRD-HIER-001`
- `RT-PRD-PAIR-001`
- `RT-PRD-OPTIC-001`
- `RT-PRD-PHYS-001`
- `RT-PRD-CONSTR-001`
- `RT-PRD-GRAPH-001`
- `RT-PRD-GRAPH-002`
- `RT-PRD-TRUST-001`
- `RT-PRD-TRUST-002`
- `RT-PRD-ANALYSIS-001`
- `RT-PRD-FAIL-001`
- `RT-PRD-INGEST-001`
- `RT-PRD-OBS-001`
- `RT-PRD-RECON-001`
- `RT-PRD-WS-001`
- `RT-PRD-APPLY-001`
- `RT-PRD-PLAN-001`
- `RT-PRD-ART-001`
- `RT-PRD-ART-002`
- `RT-PRD-PRICE-001`
- `RT-PRD-VIEW-001`
- `RT-PRD-WEB-001`
- `RT-PRD-FORWARD-001`
- `RT-PRD-SCHEDULE-001`
- `RT-PRD-SAFEIO-001`
- `RT-PRD-PORT-001`
- `RT-PRD-SIM-001`
- `RT-PRD-SCALE-001`
- `RT-PRD-TEST-001`
<!-- REQUIREMENT-INVENTORY:END -->

## Closed-loop validation

There are three deliberately distinct questions:

1. **Is the formal transition system safe and live at its trust boundaries?**
   TLC exhaustively explores faithful and corrupt bounded candidates, checks
   every invariant in `CompuTwinPRD.cfg`, and proves every produced candidate is
   eventually independently accepted or rejected. TLC action coverage is
   checked against the declared contract in `formal/tla/tlc-action-coverage.json`
   (RT-ARCH-069): every candidate producer, non-release validation
   (`ValidateOne`), rejection (`RejectOne`), release assessment, and checked
   release (`ValidateReleaseEvidence`) must each be explored with a nonzero
   transition count, undeclared actions fail closed, and exact per-action counts
   are retained beside each TLC log. Reachability coverage is evidence of
   non-vacuity, not a universal liveness claim that every corrupt run can also
   succeed without a new input.
2. **Could the PRD serve as a construction oracle?** The traceability checker
   requires every formal ID to have input/transition/output/rejection clauses,
   at least one configured TLA invariant, live implementation and test evidence,
   and a runnable validation command for every implemented requirement. It also
   rejects orphan TLA or catalog requirements.
3. **Does the current implementation conform?** Strict mode fails while any
   requirement is explicitly `partial` or `gap`.

Commands:

```bash
python3 formal/tla/prd/check_traceability.py
python3 formal/tla/prd/check_traceability.py --run-mapped-tests
java -cp /path/to/tla2tools.jar tlc2.TLC \
  formal/tla/prd/CompuTwinPRD.tla \
  -config formal/tla/prd/CompuTwinPRD.cfg -workers auto -deadlock
python3 formal/tla/prd/check_traceability.py --require-conformance
```

`make test-tla` runs the checker's negative self-tests, structural traceability
validation, every mapped implemented-requirement Rust test, and TLC. Run the
explicit `--run-mapped-tests` command when auditing only the implementation
evidence loop. The strict conformance command is expected to remain red until
the findings are fixed; it must never be made green by deleting or downgrading
a requirement.

## Assumptions and non-goals

- The construction oracle is the combination of this normative PRD,
  `requirements.json`, `CompuTwinPRD.tla`, and the focused TLA+ refinements in
  `formal/tla/`. Repository source/test mappings are conformance evidence, not
  hidden normative input.
- `CompuTwinPRD.tla` proves composition, evidence promotion, rejection, and
  binding properties over finite relations. It does not encode every YAML
  field layout or graph algorithm; the catalog's input/transition/output/
  rejection clauses and focused models supply that construction detail.
- TLC explores finite representative identities, connector pair shapes, and
  capacities. The configured model has two semantic entities, two independent
  physical cable identities, 800 Gbps capacity, and 0/4-pair connector faces.
  It proves composition/state-machine properties for that bounded model; it
  does not prove Rust memory safety, arbitrary-size graph algorithms, every
  topology-family construction, future scale targets, or generalization of a
  frozen-snapshot performance observation.
- Focused specs under `formal/tla/` refine tier arithmetic, allocation,
  reconciliation, panel occupancy, reachability, and physical isolation.
- Hosted authentication, RBAC, multi-user collaboration, private deployment,
  and automated physical actuation are Enterprise concerns unless explicitly
  introduced as versioned public-core adapters.
- VISION's future performance targets and autonomous-design claims remain
  aspirational until they have executable acceptance thresholds and evidence.
  Pinned historical measurements are observations only for their named source,
  input, executable, hardware, and query profile; they are not general release
  contracts.
