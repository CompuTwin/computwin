#!/usr/bin/env python3
"""Existential witnesses and validator-clause mutation controls for CompuTwinPRD.

The ordinary CompuTwinPRD.cfg run proves the configured safety invariants over
every reachable bounded state. That alone cannot show that a predicate is
independently falsifiable or that a branch is reachable. This checker adds:

* existential witnesses: an invariant whose counterexample is the evidence
  (for example, a checked hierarchy stored in reversed row order);
* clause mutations: delete exactly one validator clause and require TLC to
  report a counterexample to exactly the named predicate, while unrelated
  predicates (for example the other hierarchy order) still hold over the
  complete mutated state space;
* an action-coverage mutation: make one Next arm unreachable and require the
  canonical coverage guard to fail although TLC still explores states.

Counterexample traces and logs are retained under TLC_META_ROOT.
"""

from __future__ import annotations

import argparse
import importlib.util
import os
import re
import subprocess
import tempfile
from dataclasses import dataclass, field
from pathlib import Path


HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
SPEC = HERE / "CompuTwinPRD.tla"
CFG = HERE / "CompuTwinPRD.cfg"
CONTRACT = ROOT / "formal" / "tla" / "tlc-action-coverage.json"
GUARD = ROOT / "deploy" / "diag" / "check_tlc_output.py"
CONSTANTS = """CONSTANTS
    Entities = {entity_a, entity_b}
    CapacityChoices = {800}
    PairChoices = {0, 4}
"""


@dataclass(frozen=True)
class Witness:
    name: str
    invariant: str
    requirement: str
    # Every listed fragment must appear in the counterexample's final state.
    final_state_contains: tuple[str, ...] = ()


@dataclass(frozen=True)
class Mutation:
    name: str
    requirement: str
    remove: str
    violated: str
    preserved: tuple[str, ...] = ()
    final_state_contains: tuple[str, ...] = field(default=())


ALL_HIERARCHY_NODES = ('node |-> "HRack"', 'node |-> "HZulu"', 'node |-> "HAlpha"')

WITNESSES = (
    Witness("reversed-storage-checked", "NoReversedStorageChecked", "RT-PRD-HIER-001",
            ALL_HIERARCHY_NODES),
    Witness("sibling-only-swap-rejected", "NoSiblingOnlySwapRejected", "RT-PRD-HIER-001",
            ALL_HIERARCHY_NODES),
    Witness("traversal-only-swap-rejected", "NoTraversalOnlySwapRejected", "RT-PRD-HIER-001",
            ALL_HIERARCHY_NODES),
    Witness("omitted-domains-global-graph-checked", "NoCheckedGraphForOmittedDomains",
            "RT-PRD-GRAPH-001", ('/\\ reachabilityScope = "Global"',)),
    Witness("declared-domains-graph-checked", "NoCheckedGraphForDeclaredDomains",
            "RT-PRD-GRAPH-001", ('/\\ reachabilityScope = "ExplicitDomains"',)),
    Witness("observed-component-scope-rejected", "NoObservedComponentScopeRejected",
            "RT-PRD-GRAPH-001", ('/\\ declaredScopeSource = "OmittedDomains"',)),
    Witness("max-hop-discharged", "NoCheckedMaxHopDischarge", "RT-PRD-CONSTR-001",
            ("/\\ boundMaxHop = 1",)),
    Witness("unsupported-constraint-rejected", "NoUnsupportedConstraintRejection",
            "RT-PRD-CONSTR-001", ('/\\ authoredHardConstraint = "UnsupportedField"',)),
)

MUTATIONS = (
    Mutation(
        "drop-sibling-order-check", "RT-PRD-HIER-001",
        '    /\\ SiblingOrderFacts(hierarchyRows["StructuralSpec"])\n',
        "HierarchySiblingOrderIsAuthoritative",
        ("HierarchyTraversalOrderIsAuthoritative", "IdentityAndHierarchyPreserved"),
        ALL_HIERARCHY_NODES,
    ),
    Mutation(
        "drop-traversal-order-check", "RT-PRD-HIER-001",
        '    /\\ TraversalOrderFacts(hierarchyRows["StructuralSpec"])\n',
        "HierarchyTraversalOrderIsAuthoritative",
        ("HierarchySiblingOrderIsAuthoritative", "IdentityAndHierarchyPreserved"),
        ALL_HIERARCHY_NODES,
    ),
    Mutation(
        "drop-max-hop-binding-check", "RT-PRD-CONSTR-001",
        "    /\\ boundMaxHop = AuthoredMaxHop(authoredHardConstraint)\n",
        "AuthoredConstraintsAreDischarged",
    ),
    Mutation(
        "drop-unsupported-field-check", "RT-PRD-CONSTR-001",
        "    /\\ authoredHardConstraint \\in SupportedConstraintInputs\n",
        "UnsupportedHardConstraintsAreRejected",
    ),
    Mutation(
        "drop-declared-scope-source-check", "RT-PRD-GRAPH-001",
        "    /\\ reachabilityScope = ScopeForSource(declaredScopeSource)\n",
        "ScopeContractMatchesDeclaredSource",
    ),
    Mutation(
        "drop-persisted-scope-check", "RT-PRD-GRAPH-001",
        "    /\\ graphPersistedScope = reachabilityScope\n",
        "GraphPersistenceIsTypedAndScoped",
    ),
)

COVERAGE_UNIT = "unreachable-next-arm"

# One Next arm made unreachable for the RT-ARCH-069 coverage control.
COVERAGE_MUTATION = (
    '    /\\ \\E entity \\in matedConnectors : connectorMediumSource[entity] = "Hypothesis"\n',
    "    /\\ FALSE\n",
    "ConfirmHypothesis",
)


def load_guard():
    spec = importlib.util.spec_from_file_location("check_tlc_output", GUARD)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def apply_once(source: str, old: str, new: str, name: str) -> str:
    count = source.count(old)
    if count != 1:
        raise SystemExit(f"mutation {name} must apply exactly once (found {count})")
    return source.replace(old, new, 1)


def safety_config(invariants: tuple[str, ...]) -> str:
    lines = ["SPECIFICATION Spec", "", CONSTANTS, "INVARIANTS", "    TypeOK"]
    lines += [f"    {name}" for name in invariants]
    return "\n".join(lines) + "\n"


def invariants_only_config(config: str) -> str:
    """The canonical config without temporal PROPERTIES (coverage is per action)."""

    head, separator, _ = config.partition("\nPROPERTIES")
    if not separator:
        raise SystemExit("CompuTwinPRD.cfg has no PROPERTIES section to strip")
    return head + "\n"


def run_tlc(source: str, config: str, name: str, logs: Path, *, coverage: bool = False) -> tuple[int, str]:
    with tempfile.TemporaryDirectory(prefix="prd-witness-") as tmp:
        directory = Path(tmp)
        (directory / "CompuTwinPRD.tla").write_text(source, encoding="utf-8")
        (directory / "model.cfg").write_text(config, encoding="utf-8")
        command = [
            os.environ.get("TLC", "tlc"), str(directory / "CompuTwinPRD.tla"),
            "-config", str(directory / "model.cfg"),
            "-metadir", str(directory / "states"),
            "-workers", os.environ.get("TLC_WORKERS", "auto"), "-deadlock",
        ]
        if coverage:
            command += ["-coverage", "1"]
        result = subprocess.run(command, cwd=directory, capture_output=True, text=True,
                                timeout=int(os.environ.get("TLC_TIMEOUT", "1800")))
    output = result.stdout + result.stderr
    (logs / f"prd-witness-{name}.log").write_text(output, encoding="utf-8")
    return result.returncode, output


def state_counts(output: str) -> tuple[int, int, int] | None:
    counts = re.findall(
        r"([\d,]+) states? generated, ([\d,]+) distinct states? found, ([\d,]+) states? left on queue",
        output,
    )
    if not counts:
        return None
    return tuple(int(value.replace(",", "")) for value in counts[-1])  # type: ignore[return-value]


def final_state(output: str) -> str:
    """Return the text of the last state printed in a TLC error trace."""

    states = re.split(r"(?m)^State \d+: ", output)
    return states[-1] if len(states) > 1 else ""


def violation_of(code: int, output: str, invariant: str) -> bool:
    errors = re.findall(r"^Error: (.*)$", output, re.M)
    counts = state_counts(output)
    return (
        code != 0
        and errors == [f"Invariant {invariant} is violated.", "The behavior up to this point is:"]
        and "State 1:" in output
        and counts is not None and counts[1] > 0
    )


def complete_without_violation(code: int, output: str) -> bool:
    counts = state_counts(output)
    return (
        code == 0
        and "Model checking completed. No error has been found." in output
        and re.search(r"^Error:", output, re.M) is None
        and counts is not None and counts[1] > 0 and counts[2] == 0
    )


def check_trace(output: str, fragments: tuple[str, ...], name: str) -> None:
    state = final_state(output)
    missing = [fragment for fragment in fragments if fragment not in state]
    if missing:
        raise SystemExit(f"{name}: counterexample final state lacks {missing}")


def unit_names() -> list[str]:
    """Every independently runnable unit: each witness, each mutation, the coverage mutation.
    The gate runs one pool job per unit (`--only NAME`); together they are the whole checker."""
    return ([witness.name for witness in WITNESSES] + [mutation.name for mutation in MUTATIONS]
            + [COVERAGE_UNIT])


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--only", action="append", default=[],
                        help="run only the named witness/mutation (repeatable)")
    parser.add_argument("--list", action="store_true",
                        help="print every unit name, one per line, and exit")
    args = parser.parse_args(argv)
    if args.list:
        print("\n".join(unit_names()))
        return 0
    unknown = sorted(set(args.only) - set(unit_names()))
    if unknown:
        raise SystemExit("unknown unit(s) for --only: " + ", ".join(unknown))
    logs = Path(os.environ.get("TLC_META_ROOT", ROOT / "target" / "tlc-states"))
    logs.mkdir(parents=True, exist_ok=True)
    source = SPEC.read_text(encoding="utf-8")
    selected = set(args.only)

    def wanted(name: str) -> bool:
        return not selected or name in selected

    for witness in WITNESSES:
        if not wanted(witness.name):
            continue
        code, output = run_tlc(source, safety_config((witness.invariant,)), witness.name, logs)
        if not violation_of(code, output, witness.invariant):
            raise SystemExit(f"FAIL witness {witness.name}: no counterexample to {witness.invariant}")
        check_trace(output, witness.final_state_contains, witness.name)
        print(f"PASS witness {witness.name} ({witness.requirement}): {witness.invariant} has a counterexample",
              flush=True)

    for mutation in MUTATIONS:
        if not wanted(mutation.name):
            continue
        # Anchor at a line start so a deeper-indented invariant line that
        # happens to contain the same text can never be the deleted clause.
        mutant = apply_once(source, "\n" + mutation.remove, "\n", mutation.name)
        code, output = run_tlc(mutant, safety_config((mutation.violated,)), mutation.name, logs)
        if not violation_of(code, output, mutation.violated):
            raise SystemExit(f"FAIL mutation {mutation.name}: {mutation.violated} was not violated")
        check_trace(output, mutation.final_state_contains, mutation.name)
        if mutation.preserved:
            code, output = run_tlc(mutant, safety_config(mutation.preserved),
                                   mutation.name + "-preserved", logs)
            if not complete_without_violation(code, output):
                raise SystemExit(
                    f"FAIL mutation {mutation.name}: preserved predicates {mutation.preserved} "
                    "did not hold over the complete mutated state space"
                )
        preserved = (f"; {', '.join(mutation.preserved)} hold over the complete mutated state space"
                     if mutation.preserved else "")
        print(f"PASS mutation {mutation.name} ({mutation.requirement}): {mutation.violated} "
              f"is falsified{preserved}", flush=True)

    if wanted(COVERAGE_UNIT):
        guard = load_guard()
        old, new, action = COVERAGE_MUTATION
        mutant = apply_once(source, "\n" + old, "\n" + new, "unreachable-next-arm")
        config = invariants_only_config(CFG.read_text(encoding="utf-8"))
        code, output = run_tlc(mutant, config, "unreachable-next-arm", logs, coverage=True)
        counts = state_counts(output)
        if code != 0 or counts is None or counts[1] == 0:
            raise SystemExit("FAIL unreachable-next-arm: mutated model did not explore a nonempty state space")
        entry = guard.load_contract(CONTRACT)["prd/CompuTwinPRD.tla prd/CompuTwinPRD.cfg"]
        try:
            guard.check_action_coverage(output, entry)
        except guard.CoverageError as error:
            if error.reason != "required-action-zero" or action not in str(error):
                raise SystemExit(f"FAIL unreachable-next-arm: unexpected coverage failure {error}")
        else:
            raise SystemExit("FAIL unreachable-next-arm: coverage guard accepted an unexplored action")
        print(f"PASS mutation unreachable-next-arm (RT-ARCH-069): {counts[1]} distinct states explored, "
              f"coverage guard rejects zero-count {action}", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
