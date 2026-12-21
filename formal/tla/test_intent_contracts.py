#!/usr/bin/env python3
"""Keep the independent tier witness fixtures complete as the TLA model evolves."""
import re
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import check_intent_contracts as checker


def declared_names(source, keyword, terminator):
    block = source.split(keyword + "\n", 1)[1].split(terminator, 1)[0]
    block = re.sub(r"\\\*[^\n]*", "", block)
    names = [name.strip() for name in block.split(",")]
    if not all(re.fullmatch(r"[A-Za-z][A-Za-z0-9_]*", name) for name in names):
        raise AssertionError(f"unrecognized {keyword} declaration: {block!r}")
    return set(names)


class TierWitnessBindings(unittest.TestCase):
    def setUp(self):
        self.source = (checker.ROOT / "TierSelection.tla").read_text()

    def test_witness_configuration_binds_every_declared_constant_once(self):
        required = declared_names(self.source, "CONSTANTS", "ASSUME")
        config = checker.TIER_SELECTION_BASE.format(
            placement="isolated", k=3, minimum=1, prefer=0, topology="clos",
            invariant="SelectedLexicographicallyOptimal",
        )
        bindings = re.findall(r"(?m)^\s+(\w+)\s+(?:=|<-)", config)
        self.assertEqual(set(bindings), required)
        self.assertEqual(len(bindings), len(required))

    def test_counterexamples_state_every_declared_variable_exactly(self):
        required = declared_names(self.source, "VARIABLES", "vars ==")
        with patch.object(checker, "run") as execute:
            checker.check_tier_selection_witnesses(checker.ROOT)
        counterexamples = [(call.args[3], call.kwargs["initial_variables"])
                           for call in execute.call_args_list
                           if "initial_variables" in call.kwargs]
        witnesses = len(checker.TIER_SELECTION_WITNESSES)
        rejections = len(checker.TIER_SELECTION_REJECTIONS)
        conjuncts = len(checker.SCOPE_CONJUNCT_WITNESSES)
        # Unguarded counterexample and feasible-set mutation per witness, one
        # feasible-set mutation per rejection, the whole-guard mutation and
        # one mutation per applicability conjunct.
        self.assertEqual(len(counterexamples), 2 * witnesses + rejections + 1 + conjuncts)
        topologies = {row[0]: row[-1] for row in checker.TIER_SELECTION_WITNESSES}
        topologies.update({row[0]: row[-1] for row in checker.TIER_SELECTION_REJECTIONS})
        for name, state in counterexamples:
            with self.subTest(name=name):
                self.assertEqual(set(state), required)
                witness = next((w for w in topologies if f"-{w}-" in name), None)
                if witness is not None:
                    self.assertEqual(state["topology"], f'"{topologies[witness]}"')
        self.assertEqual(
            {state["topology"] for _, state in counterexamples},
            {'"clos"', '"exact"', '"dragonfly"'},
            "witnesses must cover every modeled topology family")

    def test_every_applicability_conjunct_has_a_load_bearing_witness(self):
        body = re.search(r"UnconstrainedAutoClos ==\n((?:    /\\ [^\n]+\n)+)", self.source)
        conjuncts = {line.strip()[3:] for line in body[1].splitlines()}
        self.assertEqual(conjuncts, {c for _, c, _ in checker.SCOPE_CONJUNCT_WITNESSES})
        names = {row[0] for row in checker.TIER_SELECTION_WITNESSES}
        for _, _, witness in checker.SCOPE_CONJUNCT_WITNESSES:
            self.assertIn(witness, names)

    def test_the_one_feasible_set_format_is_read_and_another_version_is_rejected(self):
        shipped = checker.FEASIBLE_SETS.read_text()
        self.assertIn(checker.FEASIBLE_SET_FORMAT, shipped)
        current = checker.load_feasible_sets()
        expected = {row[0] for row in checker.TIER_SELECTION_WITNESSES} | {
            row[0] for row in checker.TIER_SELECTION_REJECTIONS}
        self.assertEqual(set(current), expected)
        self.assertEqual(checker.FEASIBLE_SETS.read_text(), shipped)

        found = 'computwin.tier-selection-feasible-sets/v2'
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'tier_selection_feasible_sets.json'
            path.write_text(shipped.replace(checker.FEASIBLE_SET_FORMAT, found, 1))
            before = path.read_bytes()
            with self.assertRaises(SystemExit) as raised:
                checker.load_feasible_sets(path)
            self.assertEqual(
                str(raised.exception),
                f'unsupported tier-selection feasible-set format: found {found}, '
                f'accepted {checker.FEASIBLE_SET_FORMAT}')
            self.assertEqual(path.read_bytes(), before)
        self.assertEqual(checker.FEASIBLE_SETS.read_text(), shipped)


if __name__ == "__main__":
    unittest.main()
