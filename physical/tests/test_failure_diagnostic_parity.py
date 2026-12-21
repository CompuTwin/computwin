"""Verify closed-form reachability, connector, and NIC failure diagnostics and build/validate parity."""
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[2]
FIXTURES = ROOT / "tests/fixtures/verilog"
CANDIDATE = ROOT / "physical/computwin"
sys.path.insert(0, str(ROOT / "physical/tests"))
from corpus import _native_failure_checks, diagnostic_body, rejection_diagnostic_matches


class FailureDiagnosticParity(unittest.TestCase):
    def test_timestamped_frontend_trace_is_ignored_but_diagnostic_is_exact(self):
        prefix = " INFO fabric_verilog::elaborate: elaboration front end: native\n"
        first = "2026-12-06T11:47:53.325433Z " + prefix
        second = "2026-12-06T11:47:53.790397Z " + prefix
        body = (
            "Error: cable nodes[0]/patches[0]/cable has no compatible physical protocol mode\n"
            "detail: authored cable endpoint has no mode"
        )
        self.assertTrue(rejection_diagnostic_matches(first + body, second + body, []))
        other = "2026-12-06T11:47:54Z DEBUG fabric_engine::build: selected root\n"
        self.assertTrue(rejection_diagnostic_matches(first + other + body, second + body, []))
        self.assertFalse(rejection_diagnostic_matches(body, body + "\n" + other.strip(), []))
        self.assertFalse(rejection_diagnostic_matches(first + body, second + body.replace(
            "no mode", "wrong mode"
        ), []))
        self.assertFalse(rejection_diagnostic_matches(first + body, second + body.splitlines()[0], []))
        self.assertFalse(rejection_diagnostic_matches("", "", []))

    def test_native_validation_keys_keep_order_and_reject_extra_lines(self):
        expected = "Error: Verilog system model failed native validation"
        sample_stdout = (
            "  ✗ graph.first   FAIL  (first human-readable failure)\n"
            "  ✗ graph.second  FAIL  (second failure (with detail))\n"
        )
        checks = _native_failure_checks(sample_stdout)
        actual = (
            "Error: [graph.first] first human-readable failure Object {\"a\": Number(1)}\n"
            "[graph.second] second failure (with detail) Object {\"b\": Number(2)}"
        )
        self.assertEqual(checks, [
            ("graph.first", "first human-readable failure"),
            ("graph.second", "second failure (with detail)"),
        ])
        self.assertTrue(rejection_diagnostic_matches(expected, actual, checks))
        nested = actual.replace('Number(1)', 'Object {"nested": Number(1)}')
        self.assertTrue(rejection_diagnostic_matches(expected, nested, checks))
        self.assertFalse(rejection_diagnostic_matches(expected, actual + "\nextra details}", checks))
        self.assertFalse(rejection_diagnostic_matches(
            expected, actual.replace("first human-readable failure", "wrong message"), checks
        ))
        self.assertFalse(rejection_diagnostic_matches(
            expected, "Error: [graph.second] second failure (with detail)", checks
        ))
        self.assertFalse(rejection_diagnostic_matches(
            expected, actual + "\n[graph.extra] unexpected", checks
        ))
        self.assertFalse(rejection_diagnostic_matches(expected, actual, []))

    def diagnostics(self, fixture):
        source = (Path(fixture) if isinstance(fixture, Path) else FIXTURES / fixture) / "design.json"
        native_cli = os.environ.get("COMPUTWIN_BIN", "computwin")
        with tempfile.TemporaryDirectory() as tmp:
            native_out = Path(tmp) / "native.graph"
            saved_out = Path(tmp) / "model.sqlite"
            runs = []
            for args in (
                [native_cli, "build", source, "-o", native_out],
                [native_cli, "validate", source],
                [CANDIDATE, "build", source, "-o", saved_out],
                [CANDIDATE, "validate", source],
            ):
                run = subprocess.run(args, capture_output=True, text=True)
                self.assertNotEqual(run.returncode, 0, args)
                runs.append(run)
            self.assertFalse((native_out / "model.sqlite").exists())
            self.assertFalse(saved_out.exists())

            native_build, native_val, cand_build, cand_val = runs
            native_checks = _native_failure_checks(native_build.stdout)
            self.assertTrue(native_checks)
            self.assertEqual(native_checks, _native_failure_checks(native_val.stdout))
            self.assertEqual(native_checks, _native_failure_checks(cand_build.stdout))
            self.assertEqual(native_checks, _native_failure_checks(cand_val.stdout))
            for check_name, _ in native_checks:
                self.assertIn(f"{check_name} (", diagnostic_body(native_val.stderr))
            self.assertEqual(
                diagnostic_body(cand_build.stderr),
                diagnostic_body(cand_val.stderr),
            )
            return [run.stdout + run.stderr for run in runs]

    def test_reports_every_failed_reachability_check(self):
        expected = ["graph.full_mesh_reachability", "graph.fabric_only_reachability"]
        for fixture in ("panels", "progression/C02", "progression/C03"):
            with self.subTest(fixture=fixture):
                for message in self.diagnostics(fixture):
                    observed = [
                        name
                        for name, _ in _native_failure_checks(message)
                        if name.startswith("graph.")
                    ]
                    self.assertEqual(observed, expected)

    def test_reports_every_native_connector_failure_location(self):
        expected = [
            f"HALL/rows[{row}]/row/leaf_rack/panel/front{port}"
            for row in range(2)
            for port in range(10, 26)
        ] + [
            f"HALL/rows[{trunk // 16}]/row/leaf_rack/panel/back{10 + trunk % 16}"
            for trunk in sorted(range(32), key=lambda t: f"[{t}]")
        ]
        self.assertEqual(len(expected), 64)
        self.assertEqual(len(set(expected)), 64)
        location = r"incompatible or missing connector at ([^:\n]+):"
        for message in self.diagnostics("enterprise-air-source-invalid"):
            actual = re.findall(r"✗\s+MK7:ConnectorMating\s+FAIL\s+\(" + location, message)
            if not actual:
                actual = re.findall(r"\[MK7:ConnectorMating\] " + location, message)
            self.assertEqual(actual, expected)

    def test_reports_the_uncovered_compute_nic_paths(self):
        expected = [
            "DC/HALL/ROW_0/RACK_0/node0/nic16",
            "DC/HALL/ROW_0/RACK_0/node0/nic17",
            "DC/HALL/ROW_0/RACK_0/node1/nic16",
            "DC/HALL/ROW_0/RACK_0/node1/nic17",
            "DC/HALL/ROW_0/RACK_0/node2/nic16",
        ]
        self.assertEqual(len(set(expected)), 5)
        source = ROOT / "examples/designs/opg256-shared-nics"

        def witness(message):
            match = re.search(r"64 compute NICs not in any connection: (\[[^\n]*\])", message)
            self.assertIsNotNone(match, message)
            return json.loads(match[1])

        for message in self.diagnostics(source):
            self.assertEqual(witness(message), expected)
