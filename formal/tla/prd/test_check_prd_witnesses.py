#!/usr/bin/env python3
"""Fast structural self-tests for check_prd_witnesses.py (no TLC run)."""

from __future__ import annotations

import sys
import unittest
from pathlib import Path


HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import check_prd_witnesses as witnesses  # noqa: E402
import check_traceability as checker  # noqa: E402


SOURCE = witnesses.SPEC.read_text(encoding="utf-8")
CFG = witnesses.CFG.read_text(encoding="utf-8")
OPERATORS = set(checker.tla_operator_bodies(SOURCE))
CONFIGURED = checker.parse_cfg_sections(CFG)["invariants"]


class StructureTests(unittest.TestCase):
    def test_every_mutation_deletes_exactly_one_validator_clause(self) -> None:
        for mutation in witnesses.MUTATIONS:
            with self.subTest(mutation=mutation.name):
                self.assertEqual(SOURCE.count("\n" + mutation.remove), 1)
                self.assertIn(mutation.violated, CONFIGURED)
                for name in mutation.preserved:
                    self.assertIn(name, CONFIGURED)
                self.assertNotIn(mutation.violated, mutation.preserved)
        old, _, action = witnesses.COVERAGE_MUTATION
        self.assertEqual(SOURCE.count("\n" + old), 1)
        self.assertIn(action + " ==", SOURCE)

    def test_witness_predicates_exist_and_are_not_safety_invariants(self) -> None:
        for witness in witnesses.WITNESSES:
            with self.subTest(witness=witness.name):
                self.assertIn(witness.invariant, OPERATORS)
                self.assertNotIn(witness.invariant, CONFIGURED)

    def test_apply_once_rejects_missing_or_ambiguous_anchor(self) -> None:
        with self.assertRaises(SystemExit):
            witnesses.apply_once("a a", "a", "b", "ambiguous")
        with self.assertRaises(SystemExit):
            witnesses.apply_once("a", "z", "b", "missing")

    def test_units_are_every_witness_mutation_and_the_coverage_control_exactly_once(self) -> None:
        # The gate shards this checker into one pool job per unit; the shards together must be
        # the whole checker: no unit dropped, none repeated.
        names = witnesses.unit_names()
        self.assertEqual(len(names), len(set(names)))
        self.assertEqual(sorted(names), sorted(
            [w.name for w in witnesses.WITNESSES] + [m.name for m in witnesses.MUTATIONS]
            + ["unreachable-next-arm"]))
        self.assertEqual(names[-1], witnesses.COVERAGE_UNIT)

    def test_list_prints_the_unit_names_and_runs_nothing(self) -> None:
        import contextlib
        import io
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            self.assertEqual(witnesses.main(["--list"]), 0)
        self.assertEqual(output.getvalue().splitlines(), witnesses.unit_names())

    def test_an_unknown_unit_is_an_error_not_an_empty_run(self) -> None:
        with self.assertRaisesRegex(SystemExit, "unknown unit"):
            witnesses.main(["--only", "no-such-mutation"])

    def test_invariants_only_config_strips_temporal_properties(self) -> None:
        stripped = witnesses.invariants_only_config(CFG)
        self.assertNotIn("PROPERTIES", stripped)
        self.assertNotIn("CandidateEventuallyDecided", stripped)
        self.assertIn("ConstructibleOracle", stripped)


class OutputParsingTests(unittest.TestCase):
    VIOLATION = (
        "Error: Invariant HierarchySiblingOrderIsAuthoritative is violated.\n"
        "Error: The behavior up to this point is:\n"
        "State 1: <Initial predicate>\n/\\ checked = {\"Bytes\"}\n"
        "State 2: <ValidateOne line 1 col 1>\n/\\ hierarchyRows = <<[node |-> \"HRack\"]>>\n"
        "12 states generated, 9 distinct states found, 3 states left on queue.\n"
    )

    def test_violation_requires_exact_invariant(self) -> None:
        self.assertTrue(witnesses.violation_of(12, self.VIOLATION, "HierarchySiblingOrderIsAuthoritative"))
        self.assertFalse(witnesses.violation_of(12, self.VIOLATION, "HierarchyTraversalOrderIsAuthoritative"))
        self.assertFalse(witnesses.violation_of(0, self.VIOLATION, "HierarchySiblingOrderIsAuthoritative"))

    def test_final_state_is_the_last_trace_state(self) -> None:
        self.assertIn('node |-> "HRack"', witnesses.final_state(self.VIOLATION))
        self.assertNotIn("checked", witnesses.final_state(self.VIOLATION))
        with self.assertRaises(SystemExit):
            witnesses.check_trace(self.VIOLATION, ('node |-> "HZulu"',), "missing-row")

    def test_complete_run_requires_empty_queue_and_no_error(self) -> None:
        ok = ("Model checking completed. No error has been found.\n"
              "10 states generated, 8 distinct states found, 0 states left on queue.\n")
        self.assertTrue(witnesses.complete_without_violation(0, ok))
        self.assertFalse(witnesses.complete_without_violation(0, ok.replace("0 states left", "2 states left")))
        self.assertFalse(witnesses.complete_without_violation(1, ok))


if __name__ == "__main__":
    unittest.main()
