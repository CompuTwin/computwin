"""Native C/MPI program: follow a captured stencil mapping and match the baseline."""
import json
import os
import shutil
import subprocess
import sys
import unittest

from tests.acceptance.native_consumers.test_cpu_template import (
    ROOT, capture_cpu_project,
)
from tests.acceptance.native_consumers.support import compile_mapping, recorded

sys.path.insert(0, str(ROOT / "python/computwin_topology/src"))
from examples.workloads import execute_stencil  # noqa: E402


SOURCE = ROOT / "examples/mpi-mapping/main.c"


def _plan_mapping(capture_path, directory):
    mapping = directory / "stencil-mapping.json"
    result = subprocess.run(
        [sys.executable, "-m", "examples.workloads", "plan", str(capture_path),
         "--shape", "64", "8", "8", "--mapping", str(mapping)],
        cwd=ROOT, capture_output=True, text=True,
        env={**os.environ, "PYTHONPATH": str(ROOT / "python/computwin_topology/src")},
    )
    return result, mapping


def _run_program(mapping):
    launcher = shutil.which("mpirun")
    if launcher is None:
        raise AssertionError("mpirun is required to run the mapping program")
    binary = compile_mapping(mapping.parent)
    return recorded(
        [launcher, "--oversubscribe", "--bind-to", "none", "-n", "8", str(binary), str(mapping)],
        mapping.parent, 'mpi-run', timeout=120,
    )


class NativeMpiMapping(unittest.TestCase):
    def test_c_mpi_program_matches_the_fill_in_capture_and_does_not_assign_devices(self):
        self.assertTrue(SOURCE.is_file(), f"missing C/MPI program {SOURCE}")
        captured, out = capture_cpu_project()
        self.assertEqual(captured.returncode, 0, captured.stderr)
        planned, mapping = _plan_mapping(out, out.parent)
        self.assertEqual(planned.returncode, 0, planned.stderr)
        os.environ["PYTHONPATH"] = str(ROOT / "python/computwin_topology/src")
        reference = execute_stencil(json.loads(planned.stdout))
        ran = _run_program(mapping)
        self.assertEqual(ran.returncode, 0, ran.stderr)
        report = json.loads(ran.stdout)
        self.assertEqual(report["status"], "ok")
        self.assertEqual(report["device_assignment"], "not_performed")
        self.assertEqual(report["physical_numa_binding"], "not_performed")
        self.assertEqual(report["target_performance"], "not_measured")
        self.assertEqual(report["numerical_cases"], reference["numerical_cases"])
        self.assertEqual(report["baseline_cross_socket_bytes"], reference["baseline_cross_socket_bytes"])
        self.assertEqual(report["optimized_cross_socket_bytes"], reference["optimized_cross_socket_bytes"])
        self.assertEqual(report["baseline_cross_socket_bytes"], 37440)
        self.assertEqual(report["optimized_cross_socket_bytes"], 5184)
        self.assertNotIn("speedup", ran.stdout)

    def test_interleaved_membership_capture_does_not_reduce_cross_socket_halo(self):
        self.assertTrue(SOURCE.is_file(), f"missing C/MPI program {SOURCE}")
        captured, out = capture_cpu_project("numa-interleaved")
        self.assertEqual(captured.returncode, 0, captured.stderr)
        capture = json.loads(out.read_text())
        self.assertEqual(capture["calls"][-1]["tool"], "computwin_release_machine")
        self.assertTrue(str(capture["source"]["uri"]).endswith("/detached.graph/model.sqlite"))
        planned, mapping = _plan_mapping(out, out.parent)
        self.assertEqual(planned.returncode, 0, planned.stderr)
        os.environ["PYTHONPATH"] = str(ROOT / "python/computwin_topology/src")
        reference = execute_stencil(json.loads(planned.stdout))
        self.assertEqual(reference["baseline_cross_socket_bytes"], reference["optimized_cross_socket_bytes"])
        self.assertEqual(reference["baseline_cross_socket_bytes"], 5184)
        ran = _run_program(mapping)
        self.assertEqual(ran.returncode, 0, ran.stderr)
        report = json.loads(ran.stdout)
        self.assertEqual(report["numerical_cases"], reference["numerical_cases"])
        self.assertEqual(report["baseline_cross_socket_bytes"], 5184)
        self.assertEqual(report["optimized_cross_socket_bytes"], 5184)
        self.assertEqual(report["device_assignment"], "not_performed")
        self.assertEqual(report["target_performance"], "not_measured")


if __name__ == "__main__":
    unittest.main()
