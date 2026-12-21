# CompuTwin formal PRD oracle

This directory is the repository-wide behavioral source oracle.

- `PRD.md` states product outcomes, source precedence, pipeline contracts,
  exact-vs-inference boundaries, and acceptance rules.
- `CompuTwinPRD.tla` is the executable candidate/validator state machine,
  value-bound receipt corruption scenarios, explicit physical-cable/domain
  relations, release-evidence checks, safety invariants, and eventual-decision
  property.
- `CompuTwinPRD.cfg` is the bounded exhaustive model used by TLC.
- `requirements.json` maps every stable requirement ID to construction inputs,
  transitions, outputs, rejection behavior, formal invariants, implementation
  evidence, and tests.
- `generate_requirements.py` renders the PRD inventory and the TLA
  `RequirementIds`/`RequirementInvariantMap`/`RequirementObligation` block from
  `requirements.json`, the only editable owner of the requirement-to-property
  relation. `--check` fails on stale output and never writes.
- `check_traceability.py` fails on orphan requirements, missing construction
  contracts, stale source/test symbols, missing implemented-requirement test
  commands, invariants omitted from TLC, stale generated tables, an executable
  obligation that diverges from the advertised map, two IDs with identical
  property sets, an ID with no requirement-specific predicate, alias-only
  operators, operators with identical normalized definitions, and configured
  invariants that no requirement maps. It can execute the mapped tests.
- `check_prd_witnesses.py` runs the hierarchy, constraint and scope witnesses
  and validator-clause mutations (RT-ARCH-071, follow-ups of RT-ARCH-002 and
  RT-ARCH-039), plus a coverage mutant that makes one `Next` arm unreachable and
  must fail the action-coverage contract.
- `findings.md` records present implementation/doc contradictions. A gap is not
  silently treated as conformance.

Run from the repository root:

```bash
python3 formal/tla/prd/check_traceability.py
python3 formal/tla/prd/check_traceability.py --run-mapped-tests
make test-tla
```

`make test-tla` runs the checker's negative self-tests, validates the catalog,
executes every mapped implemented-requirement test, and then runs TLC. The
explicit `--run-mapped-tests` command is the focused way to rerun the same
implementation-evidence loop without rerunning every TLA model.

To audit implementation conformance rather than oracle integrity:

```bash
python3 formal/tla/prd/check_traceability.py --require-conformance
```

Strict conformance intentionally fails until every `partial` or `gap` entry in
`requirements.json` is implemented and regression-tested.

The bounded model is a composition oracle, not a reimplementation of every
solver or graph algorithm. Its configured two-node/two-parallel-cable instance
makes cable-by-cable N-1 removal non-vacuous and exercises both global and
explicit-domain scope. TLC action coverage must show every candidate
producer, candidate validation, candidate rejection, release assessment, and
checked release; `formal/tla/tlc-action-coverage.json` declares those actions
and the runner fails closed on a missing, zero-count, or undeclared action. The
focused specs and mapped tests remain responsible for algorithm/schema
refinements.

Hierarchy rows carry separate parent, kind, owner, sibling-order and
traversal-order facts and are stored as a sequence. The canonical traversal is
derived as the parent/sibling preorder, never from storage order. The model
explores declaration and reversed storage order (which must be accepted
identically) and sibling-only and traversal-only swaps that keep every
identity, parent, kind and owner row intact (which must each be rejected by a
distinct invariant).

The formal gate also runs `python3 formal/tla/prd/check_success.py`. This
requires TLC to find a concrete path to checked `ReleaseEvidence`, checking
all configured safety invariants along the search. The dedicated success
configuration deliberately asserts `NoSuccessfulReleaseYet`; only a
counterexample to that named predicate counts as a witness. Its nonzero TLC
exit is expected by this runner. Do not run this config as a normal success
expectation in the generic TLC loop.

The runner also forces DecodeCandidate to corrupt every input. The original
safety/decision properties still pass for that mutation, while the success
witness obligation fails after complete nonempty exploration. This guards
against reject-all vacuity. It proves existence of a successful bounded model
execution; it does not prove successful completion for every valid Rust input,
or discharge the partial/gap implementation requirements.
