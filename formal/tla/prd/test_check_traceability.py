#!/usr/bin/env python3
"""Negative/self-tests for the CompuTwin PRD traceability checker."""

from __future__ import annotations

import copy
import json
import sys
import unittest
import unittest.mock
from pathlib import Path


HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import check_traceability as checker  # noqa: E402
import generate_requirements as generator  # noqa: E402


class ParserTests(unittest.TestCase):
    def test_cfg_property_does_not_bleed_into_invariants(self) -> None:
        sections = checker.parse_cfg_sections(
            """SPECIFICATION Spec
INVARIANTS
    Safe
PROPERTIES
    EventuallyDone
"""
        )
        self.assertEqual(sections["invariants"], {"Safe"})
        self.assertEqual(sections["properties"], {"EventuallyDone"})

    def test_cfg_rejects_an_expression_in_operator_section(self) -> None:
        with self.assertRaisesRegex(ValueError, "one operator name"):
            checker.parse_cfg_sections("INVARIANTS\nSafe /\\ Other\n")

    def test_cargo_command_parser_accepts_exact_target(self) -> None:
        parsed = checker.parse_cargo_test_command(
            "cargo test -p fabric-dsl --test strict_document_codec_tests"
        )
        self.assertEqual(parsed.package, "fabric-dsl")
        self.assertEqual(parsed.target, "strict_document_codec_tests")
        self.assertIsNone(parsed.name_filter)

    def test_cargo_command_parser_rejects_uncontrolled_flags(self) -> None:
        for command in (
            "cargo test --workspace",
            "cargo test -p fabric-dsl -- --ignored",
            "sh -c 'cargo test -p fabric-dsl'",
        ):
            with self.subTest(command=command), self.assertRaises(ValueError):
                checker.parse_cargo_test_command(command)

    def test_include_ignored_requires_exact_target_and_test(self):
        for command in ("cargo test -p fabric-engine -- --include-ignored",
                        "cargo test -p fabric-engine --test verilog_native_refinement -- --include-ignored"):
            with self.assertRaisesRegex(ValueError, "exact test-name filter"):
                checker.parse_cargo_test_command(command)

    def test_successful_cargo_with_zero_tests_is_rejected(self):
        command = "cargo test -p fabric-engine --test capability_surface"
        self.assertTrue(checker.mapped_test_execution_errors(command,
            "test result: ok. 0 passed; 0 failed; 8 ignored; 0 measured; 100 filtered out;\n"))
        self.assertEqual(checker.mapped_test_execution_errors(command,
            "test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;\n"), [])

    def test_ignored_proof_must_pass_by_exact_name(self):
        command = "cargo test -p fabric-engine --test verilog_native_refinement proof -- --include-ignored"
        summary = "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;\n"
        self.assertTrue(checker.mapped_test_execution_errors(command, "test other ... ok\n" + summary))
        self.assertEqual(checker.mapped_test_execution_errors(command, "test proof ... ok\n" + summary), [])

    def test_prebuild_keeps_the_package_and_test_selection_of_each_command(self) -> None:
        builds = checker.prebuild_commands([
            "cargo test -p a --test t one",
            "cargo test -p a --test t two",
            "cargo test -p a --test u",
            "cargo test -p b filter",
            "cargo test -p b --test t x -- --include-ignored",
        ])
        self.assertEqual(builds, [
            "cargo test --no-run -p a --test t",
            "cargo test --no-run -p a --test u",
            "cargo test --no-run -p b",
            "cargo test --no-run -p b --test t",
        ])

    def test_parallel_mapped_run_prints_in_sorted_order_and_stops_at_the_first_failure(self) -> None:
        import contextlib
        import io
        import subprocess
        import time

        def fake(order_log, failing=None):
            def run(argv, **_):
                name = argv[-1] if not argv[-1].startswith("-") else argv[-3]
                time.sleep({"golden": 0.3}.get(name, 0.0))  # a slow command still prints in order
                order_log.append(" ".join(argv))
                code = 1 if failing and failing in argv else 0
                body = (f"test {name} ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; "
                        "0 filtered out;\n")
                return subprocess.CompletedProcess(argv, code, stdout=body)
            return run

        def main_with(parallel, failing=None):
            finished: list[str] = []
            out, err = io.StringIO(), io.StringIO()
            with unittest.mock.patch.object(checker.subprocess, "run", fake(finished, failing)), \
                    unittest.mock.patch.object(sys, "argv", ["x", "--run-mapped-tests",
                                                             "--mapped-parallel", str(parallel)]), \
                    contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                code = checker.main()
            return code, out.getvalue(), err.getvalue()

        code1, out1, _ = main_with(1)
        code4, out4, _ = main_with(4)
        self.assertEqual((code1, code4), (0, 0))
        self.assertEqual(out1, out4)  # stdout is the same whatever the parallelism
        self.assertIn("PASS (17 unique commands)", out4)
        # One tagged measurement line per command (the pool copies it into the lane's output).
        _, _, err4 = main_with(4)
        reports = [line for line in err4.splitlines() if line.startswith("POOL_REPORT mapped command: ")]
        self.assertEqual(len(reports), 17)
        self.assertTrue(all(", parallel 4: cargo test " in line and ", exit 0," in line for line in reports))
        code, out, err = main_with(4, failing="structural_root")
        self.assertEqual(code, 1)
        self.assertIn("mapped validation: FAIL (cargo test -p fabric-design --test structural_root)", err)

    def test_cargo_report_reads_units_locks_and_seconds_from_the_captured_output(self) -> None:
        output = (
            "    Blocking waiting for file lock on build directory\n"
            "   Compiling serde v1.0.1\n   Compiling a v0.1.0 (/src/a)\n   Compiling b v0.1.0 (/src/b)\n"
            "   Compiling c v0.1.0 (/src/c)\n"
            "    Finished `test` profile [unoptimized] target(s) in 1m 05s\n"
            "test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.25s\n"
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 4 filtered out; finished in 1.50s\n")
        self.assertEqual(checker.cargo_report(output),
                         "compiling 4 units (serde, a, b), blocking 1 lines, cargo finished in 65.0 s, "
                         "tests finished in 1.8 s")
        self.assertEqual(checker.cargo_report("nothing\n"),
                         "compiling 0 units (), blocking 0 lines, cargo finished in n/a s, tests finished in n/a s")
        self.assertIn("cargo finished in 3.5 s", checker.cargo_report("    Finished `test` profile in 3.45s\n"))

    def test_mapped_and_prebuild_runs_report_what_cargo_did_without_changing_stdout_or_verdicts(self) -> None:
        import contextlib
        import io
        import subprocess

        class FakeBuild:
            def __init__(self, argv, **_):
                self.stderr = io.StringIO("   Compiling x v1\n   Compiling y v1\n    Finished `test` profile in 2.00s\n")

            def wait(self):
                return 0

        def run(argv, **_):
            name = argv[-1] if not argv[-1].startswith("-") else argv[-3]
            body = ("    Finished `test` profile [unoptimized] target(s) in 0.10s\n"
                    f"test {name} ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; "
                    "0 filtered out; finished in 0.50s\n")
            return subprocess.CompletedProcess(argv, 0, stdout=body)

        def main_with(*flags):
            out, err = io.StringIO(), io.StringIO()
            with unittest.mock.patch.object(checker.subprocess, "run", run), \
                    unittest.mock.patch.object(checker.subprocess, "Popen", FakeBuild), \
                    unittest.mock.patch.object(sys, "argv", ["x", *flags]), \
                    contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                code = checker.main()
            return code, out.getvalue(), err.getvalue()

        code, out, err = main_with("--run-mapped-tests", "--mapped-parallel", "2")
        self.assertEqual(code, 0)
        self.assertIn("PASS (17 unique commands)", out)
        lines = [line for line in err.splitlines() if line.startswith("POOL_REPORT mapped command cargo: ")]
        self.assertEqual(len(lines), 17)
        self.assertTrue(all(line.startswith("POOL_REPORT mapped command cargo: compiling 0 units (), blocking 0 "
                                            "lines, cargo finished in 0.1 s, tests finished in 0.5 s: cargo test ")
                            for line in lines))
        # The per-command line of the first report is still there, unchanged.
        self.assertEqual(len([line for line in err.splitlines()
                              if line.startswith("POOL_REPORT mapped command: ")]), 17)
        # A byte that is not UTF-8 in cargo's stderr never raises in the prebuild: the real Popen, a stand-in build.
        import tempfile
        with tempfile.TemporaryDirectory() as directory:
            fake = Path(directory) / "cargo"
            fake.write_text("#!/bin/sh\nprintf '   Compiling z v1\\n\\377 odd\\n' >&2\nexit 7\n")
            fake.chmod(0o755)
            real_popen = subprocess.Popen
            err_odd = io.StringIO()
            with unittest.mock.patch.object(
                    checker.subprocess, "Popen",
                    lambda argv, **kw: real_popen([str(fake), *argv[1:]], **kw)), \
                    unittest.mock.patch.object(sys, "argv", ["x", "--prebuild-mapped-tests"]), \
                    contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(err_odd):
                code_odd = checker.main()
            self.assertEqual(code_odd, 7)  # the build's own exit code
            self.assertIn("POOL_REPORT mapped prebuild: seconds ", err_odd.getvalue())
            self.assertIn(", compiling 1 units: cargo test --no-run -p ", err_odd.getvalue())
        code, out, err = main_with("--prebuild-mapped-tests")
        self.assertEqual(code, 0)
        reports = [line for line in err.splitlines() if line.startswith("POOL_REPORT mapped prebuild: ")]
        self.assertEqual(len(reports), 13)  # the distinct package and test selections
        self.assertTrue(all(", compiling 2 units: cargo test --no-run -p " in line for line in reports))
        self.assertIn("Compiling x v1", err)  # cargo's own stderr still reaches the log

    def test_requirement_map_rejects_duplicate_arm(self) -> None:
        tla = """RequirementInvariantMap == [id \\in RequirementIds |->
CASE id = \"RT-PRD-X-001\" -> {\"Safe\"}
[] id = \"RT-PRD-X-001\" -> {\"Other\"}]
Next == TRUE
"""
        with self.assertRaisesRegex(ValueError, "duplicate"):
            checker.parse_requirement_invariant_map(tla)


class OracleFixture(unittest.TestCase):
    """Shared committed-oracle inputs; defines no tests itself."""

    @classmethod
    def setUpClass(cls) -> None:
        cls.tla = checker.TLA.read_text(encoding="utf-8")
        cls.cfg = checker.CFG.read_text(encoding="utf-8")
        cls.findings = checker.FINDINGS.read_text(encoding="utf-8")
        cls.prd = checker.PRD_DOC.read_text(encoding="utf-8")
        cls.catalog = json.loads(
            checker.CATALOG.read_text(encoding="utf-8"),
            object_pairs_hook=checker.reject_duplicate_json_keys,
        )

    def validate(
        self,
        *,
        catalog: object | None = None,
        tla: str | None = None,
        cfg: str | None = None,
        findings: str | None = None,
        prd: str | None = None,
    ) -> list[str]:
        errors, _, _ = checker.validate_catalog(
            tla_body=self.tla if tla is None else tla,
            cfg_body=self.cfg if cfg is None else cfg,
            findings_body=self.findings if findings is None else findings,
            prd_body=self.prd if prd is None else prd,
            catalog=self.catalog if catalog is None else catalog,
        )
        return errors

    def regenerated(self, catalog: object) -> tuple[str, str]:
        """Render TLA/PRD tables for a mutated registry, as a maintainer would."""

        return generator.apply_tla(self.tla, catalog), generator.apply_prd(self.prd, catalog)

    def requirement(self, catalog: dict, requirement_id: str) -> dict:
        return next(item for item in catalog["requirements"] if item["id"] == requirement_id)


class NativeSuccessorTests(OracleFixture):
    def test_previous_catalog_version_is_rejected(self):
        catalog = copy.deepcopy(self.catalog)
        catalog["schema_version"] = 2
        self.assertTrue(any(
            "unsupported requirements catalog format: found 2, accepted 1" in e
            for e in self.validate(catalog=catalog)))

    def test_missing_native_successors_are_rejected(self):
        catalog = copy.deepcopy(self.catalog)
        catalog.pop("native_successors", None)
        self.assertTrue(any("native successor coverage" in e for e in self.validate(catalog=catalog)))

    def test_include_ignored_module_filter_cannot_run_a_whole_target(self):
        catalog = copy.deepcopy(self.catalog)
        catalog["native_successors"]["RT-PRD-EXP-003"]["validation_commands"] = [
            "cargo test -p fabric-engine --test verilog_native_refinement verilog_native_refinement -- --include-ignored"]
        self.assertTrue(any("not executed" in e for e in self.validate(catalog=catalog)))

    def test_ignored_native_evidence_requires_explicit_execution(self):
        catalog = copy.deepcopy(self.catalog)
        successor = catalog["native_successors"]["RT-PRD-EXP-003"]
        successor["validation_commands"] = ["cargo test -p fabric-engine --test verilog_native_refinement"]
        self.assertTrue(any("not executed" in e for e in self.validate(catalog=catalog)))

    def test_disabled_automatic_test_target_cannot_claim_module_evidence(self):
        catalog = copy.deepcopy(self.catalog)
        successor = catalog["native_successors"]["RT-PRD-PAIR-001"]
        successor["validation_commands"] = ["cargo test -p fabric-engine --test verilog_connectivity_identities"]
        self.assertTrue(any("not executed" in e for e in self.validate(catalog=catalog)))

    def test_native_mapping_cannot_drop_obligations_or_substitute_historical_proof(self):
        for replacement in ([], ["ResolvedWitnessIsNative"], ["NativeAdmission"]):
            catalog = copy.deepcopy(self.catalog)
            catalog["native_successors"]["RT-PRD-EXP-001"]["formal_invariants"] = replacement
            self.assertTrue(any("native formal obligations" in e for e in self.validate(catalog=catalog)))

    def test_native_missing_source_and_unexecuted_evidence_are_rejected(self):
        catalog = copy.deepcopy(self.catalog)
        successor = catalog["native_successors"]["RT-PRD-PAIR-001"]
        successor["source_evidence"][0]["contains"] = "nonexistent_source_symbol"
        successor["validation_commands"] = ["cargo test -p fabric-engine --test capability_surface"]
        errors = self.validate(catalog=catalog)
        self.assertTrue(any("not found" in e for e in errors), errors)
        self.assertTrue(any("not executed" in e for e in errors), errors)

    def test_native_commands_execute_without_promoting_historical_requirements(self):
        errors, counts, commands = checker.validate_catalog(tla_body=self.tla,
            cfg_body=self.cfg, findings_body=self.findings, prd_body=self.prd, catalog=self.catalog)
        self.assertEqual(errors, [])
        self.assertGreater(counts["gap"], 0)
        self.assertIn("RT-PRD-EXP-001 native successor", commands)
        self.assertNotIn("RT-PRD-EXP-001", commands)


class ClosedLoopNegativeTests(OracleFixture):
    def test_current_oracle_is_structurally_closed(self) -> None:
        self.assertEqual(self.validate(), [])

    def test_unknown_top_level_catalog_field_is_rejected(self) -> None:
        catalog = copy.deepcopy(self.catalog)
        catalog["silently_ignored"] = True
        self.assertTrue(
            any("unknown top-level fields" in error for error in self.validate(catalog=catalog))
        )

    def test_independent_inventory_catches_id_deleted_from_tla_and_catalog(self) -> None:
        catalog = copy.deepcopy(self.catalog)
        catalog["requirements"] = [
            requirement
            for requirement in catalog["requirements"]
            if requirement["id"] != "RT-PRD-TEST-001"
        ]
        # The TLA tables are regenerated from the mutated registry, so only the
        # independently maintained normative inventory can catch the deletion.
        tla = generator.apply_tla(self.tla, catalog)
        self.assertNotIn('"RT-PRD-TEST-001"', tla.partition("BEGIN GENERATED")[2])
        self.assertTrue(
            any(
                "normative PRD inventory/catalog mismatch" in error
                for error in self.validate(catalog=catalog, tla=tla)
            )
        )

    def test_temporal_property_moved_to_invariants_is_rejected(self) -> None:
        cfg = self.cfg.replace("PROPERTIES\n", "INVARIANTS\n")
        errors = self.validate(cfg=cfg)
        self.assertTrue(any("temporal PROPERTY" in error for error in errors))
        self.assertTrue(any("must check CandidateEventuallyDecided as a PROPERTY" in error for error in errors))

    def test_missing_unresolved_finding_is_rejected(self) -> None:
        findings = self.findings.replace("RT-PRD-BOUND-001", "RT-PRD-UNKNOWN-001")
        errors = self.validate(findings=findings)
        self.assertTrue(any("findings/catalog status mismatch" in error for error in errors))
        self.assertTrue(any("references unknown requirements" in error for error in errors))

    def test_generic_only_formal_mapping_is_rejected(self) -> None:
        catalog = copy.deepcopy(self.catalog)
        catalog["requirements"][0]["formal_invariants"] = ["ConstructibleOracle"]
        self.assertTrue(
            any(
                "generic oracle/counting operators are not requirement-specific" in error
                for error in self.validate(catalog=catalog)
            )
        )

    def test_mapped_command_must_execute_declared_evidence(self) -> None:
        catalog = copy.deepcopy(self.catalog)
        requirement = next(
            item for item in catalog["requirements"] if item["id"] == "RT-PRD-CODEC-001"
        )
        requirement["validation_evidence"] = [
            {
                "path": "crates/fabric-engine/tests/cutsheet_panel_routes.rs",
                "contains": "contract_backed_panel_import_traces_exact_patch_trunk_patch_routes",
            }
        ]
        self.assertTrue(
            any(
                "is not executed by its mapped commands" in error
                for error in self.validate(catalog=catalog)
            )
        )


class SingleSourceRegistryTests(OracleFixture):
    """RT-ARCH-070: one registry, derived tables, distinct formal meanings."""

    def test_committed_generated_tables_are_current_and_deterministic(self) -> None:
        self.assertEqual(generator.stale_targets(self.tla, self.prd, self.catalog), [])
        first = generator.render_tla_block(self.catalog)
        self.assertEqual(first, generator.render_tla_block(copy.deepcopy(self.catalog)))
        self.assertEqual(generator.apply_tla(self.tla, self.catalog), self.tla)
        self.assertEqual(generator.apply_prd(self.prd, self.catalog), self.prd)

    def test_divergent_executable_obligation_is_rejected(self) -> None:
        # The JSON and the string-valued TLA map still agree; only the checked
        # conjunction changes.
        arm = '  [] id = "RT-PRD-REF-001" -> CatalogDigestIsBound\n'
        self.assertIn(arm, self.tla)
        tla = self.tla.replace(arm, '  [] id = "RT-PRD-REF-001" -> StrictCodecIsEnforced\n')
        errors = self.validate(tla=tla)
        self.assertTrue(any("RequirementObligation/RequirementInvariantMap divergence" in e for e in errors), errors)
        self.assertTrue(any("stale generated" in e for e in errors), errors)

    def test_non_conjunctive_obligation_arm_is_rejected(self) -> None:
        arm = '  [] id = "RT-PRD-REF-001" -> CatalogDigestIsBound\n'
        tla = self.tla.replace(arm, '  [] id = "RT-PRD-REF-001" -> CatalogDigestIsBound \\/ TRUE\n')
        errors = self.validate(tla=tla)
        self.assertTrue(any("not a conjunction of operator names" in e for e in errors), errors)

    def test_identical_complete_property_sets_are_rejected(self) -> None:
        catalog = copy.deepcopy(self.catalog)
        hierarchy = self.requirement(catalog, "RT-PRD-HIER-001")["formal_invariants"]
        self.requirement(catalog, "RT-PRD-GRAPH-001")["formal_invariants"] = list(hierarchy)
        tla, prd = self.regenerated(catalog)
        errors = self.validate(catalog=catalog, tla=tla, prd=prd)
        self.assertTrue(any("identical complete formal property sets" in e for e in errors), errors)
        self.assertTrue(
            any(e.startswith("RT-PRD-HIER-001: no requirement-specific predicate") for e in errors), errors
        )

    def test_shared_properties_alone_are_not_a_requirement_meaning(self) -> None:
        catalog = copy.deepcopy(self.catalog)
        self.requirement(catalog, "RT-PRD-GRAPH-002")["formal_invariants"] = [
            "GraphIsFaithfulAndScoped",
            "ExplicitPortsAreRequired",
        ]
        tla, prd = self.regenerated(catalog)
        errors = self.validate(catalog=catalog, tla=tla, prd=prd)
        self.assertTrue(
            any(e.startswith("RT-PRD-GRAPH-002: no requirement-specific predicate") for e in errors), errors
        )
        self.assertTrue(any("orphan configured invariant 'GraphCablesBijectWithFabricCables'" in e for e in errors), errors)

    def test_hierarchy_and_graph_persistence_have_distinct_meanings(self) -> None:
        sets = {
            item["id"]: frozenset(item["formal_invariants"]) for item in self.catalog["requirements"]
        }
        self.assertNotEqual(sets["RT-PRD-HIER-001"], sets["RT-PRD-GRAPH-001"])
        self.assertIn("HierarchySiblingOrderIsAuthoritative", sets["RT-PRD-HIER-001"])
        self.assertIn("HierarchyTraversalOrderIsAuthoritative", sets["RT-PRD-HIER-001"])
        self.assertIn("GraphPersistenceIsTypedAndScoped", sets["RT-PRD-GRAPH-001"])

    def test_renamed_operator_is_rejected(self) -> None:
        tla = self.tla.replace("CatalogDigestIsBound ==", "CatalogDigestIsBoundRenamed ==", 1)
        errors = self.validate(tla=tla)
        self.assertTrue(any("'CatalogDigestIsBound' does not exist" in e for e in errors), errors)

    def test_stale_generated_inventory_is_rejected(self) -> None:
        prd = self.prd.replace("- `RT-PRD-SCALE-001`\n", "", 1)
        self.assertNotEqual(prd, self.prd)
        errors = self.validate(prd=prd)
        self.assertTrue(any("stale generated PRD.md requirement inventory" in e for e in errors), errors)

    def test_hand_edited_generated_tla_is_rejected(self) -> None:
        tla = self.tla.replace('    "RT-PRD-SCALE-001",\n', '    "RT-PRD-SCALE-001", "RT-PRD-EXTRA-001",\n', 1)
        self.assertNotEqual(tla, self.tla)
        errors = self.validate(tla=tla)
        self.assertTrue(any("stale generated CompuTwinPRD.tla" in e for e in errors), errors)
        self.assertTrue(any("TLA/catalog requirement mismatch" in e for e in errors), errors)

    def test_orphan_configured_operator_is_rejected(self) -> None:
        tla = self.tla.replace(
            "RejectedStagesDoNotPublish ==",
            'OrphanSafety == "Bytes" \\in checked\n\nRejectedStagesDoNotPublish ==',
            1,
        )
        cfg = self.cfg.replace("    ConstructibleOracle\n", "    OrphanSafety\n    ConstructibleOracle\n", 1)
        errors = self.validate(tla=tla, cfg=cfg)
        self.assertTrue(any("orphan configured invariant 'OrphanSafety'" in e for e in errors), errors)

    def test_duplicate_registry_entry_is_rejected(self) -> None:
        catalog = copy.deepcopy(self.catalog)
        catalog["requirements"].append(copy.deepcopy(catalog["requirements"][0]))
        errors = self.validate(catalog=catalog)
        self.assertTrue(any("duplicate requirement IDs" in e for e in errors), errors)
        self.assertTrue(any("duplicate registry entry" in e for e in errors), errors)
        with self.assertRaises(generator.GenerationError):
            generator.render_tla_block(catalog)

    def test_alias_only_operator_is_rejected(self) -> None:
        bodies = checker.tla_operator_bodies(self.tla)
        original = "CatalogDigestIsBound ==" + bodies["CatalogDigestIsBound"]
        tla = self.tla.replace(original, "CatalogDigestIsBound == StrictCodecIsEnforced\n\n", 1)
        errors = self.validate(tla=tla)
        self.assertTrue(any("'CatalogDigestIsBound' is an alias-only operator" in e for e in errors), errors)

    def test_identical_operator_definitions_are_rejected(self) -> None:
        bodies = checker.tla_operator_bodies(self.tla)
        original = "MatedMediaAgree ==" + bodies["MatedMediaAgree"]
        copied = "MatedMediaAgree ==" + bodies["ConnectorMediumIsEvidenceBound"]
        tla = self.tla.replace(original, copied, 1)
        errors = self.validate(tla=tla)
        self.assertTrue(any("have identical definitions" in e for e in errors), errors)

    def _with_minimality_claim(self, *extra_evidence: dict[str, str]) -> object:
        catalog = copy.deepcopy(self.catalog)
        requirement = next(
            item for item in catalog["requirements"] if item["id"] == "RT-PRD-EXP-001"
        )
        requirement["output_contract"] = (
            "One ResolvedIntent whose tier counts are minimal for the authored constraints."
        )
        requirement["source_evidence"] = list(requirement["source_evidence"]) + [
            {"path": "formal/tla/IntentExpansion.tla", "contains": "UnconstrainedCountMinimal"},
            *extra_evidence,
        ]
        return catalog

    def test_scoped_minimality_cannot_back_a_production_wide_claim(self) -> None:
        errors = self.validate(catalog=self._with_minimality_claim())
        self.assertTrue(
            any("claims production-wide minimality" in error for error in errors), errors
        )

    def test_production_minimality_claim_requires_composition_theorem(self) -> None:
        errors = self.validate(
            catalog=self._with_minimality_claim(
                {
                    "path": "formal/tla/TierSelection.tla",
                    "contains": "SelectedLexicographicallyOptimal",
                }
            )
        )
        self.assertFalse(
            any("claims production-wide minimality" in error for error in errors), errors
        )

    def _with_native_resolution_claim(self, output_contract: str) -> object:
        catalog = copy.deepcopy(self.catalog)
        requirement = next(
            item for item in catalog["requirements"] if item["id"] == "RT-PRD-EXP-001"
        )
        requirement["output_contract"] = output_contract
        requirement["source_evidence"] = list(requirement["source_evidence"]) + [
            {
                "path": "crates/fabric-engine/src/verilog_resolution.rs",
                "contains": "pub fn resolve_with_limits",
            }
        ]
        return catalog

    def test_native_resolution_cannot_back_a_count_minimality_claim(self) -> None:
        errors = self.validate(
            catalog=self._with_native_resolution_claim(
                "One native design whose switch counts are minimal for the authored domain."
            )
        )
        self.assertTrue(
            any("native Verilog resolution makes no count-minimality claim" in e for e in errors),
            errors,
        )

    def test_native_resolution_may_state_rank_least_selection(self) -> None:
        errors = self.validate(
            catalog=self._with_native_resolution_claim(
                "The rank-least feasible member of the complete candidate set, so no "
                "lower-ranked optimum is skipped."
            )
        )
        self.assertFalse(
            any("native Verilog resolution makes no count-minimality claim" in e for e in errors),
            errors,
        )

    def test_retired_unconditional_count_minimal_mapping_is_rejected(self) -> None:
        catalog = copy.deepcopy(self.catalog)
        catalog["requirements"][0]["source_evidence"] = list(
            catalog["requirements"][0]["source_evidence"]
        ) + [{"path": "formal/tla/IntentExpansion.tla", "contains": "CountMinimal"}]
        errors = self.validate(catalog=catalog)
        self.assertTrue(
            any("retired unconditional CountMinimal" in error for error in errors), errors
        )


if __name__ == "__main__":
    unittest.main()
