"""A capture that omits a required fact stays unsupported."""
import json
import os
import subprocess
import sys
import unittest

from tests.acceptance.native_consumers.test_cpu_template import ROOT, capture_cpu_project



class NativeOmittedFacts(unittest.TestCase):
    def test_native_rack_capture_without_connections_is_unsupported_for_inference(self):
        from tests.acceptance.native_consumers.native_gpu_support import (
            KNOWN_GPU_PROJECT, build_native_gpu_project, capture_native_gpu_project,
            infer_native_gpu_capture)
        from tests.acceptance.native_consumers.support import evidence_directory
        import shutil
        directory = evidence_directory('racktwin-native-omitted-connections-')
        built, graph, source = build_native_gpu_project(KNOWN_GPU_PROJECT, directory)
        self.assertEqual(built.returncode, 0, built.stderr)
        shutil.rmtree(source)
        captured, out = capture_native_gpu_project(graph, kind='rack')
        self.assertEqual(captured.returncode, 0, captured.stderr)
        capture = json.loads(out.read_text())
        self.assertEqual(capture['calls'][-1]['tool'], 'computwin_release_machine')
        self.assertNotIn('connections', capture)
        self.assertNotIn('computwin_query_connections', [c['tool'] for c in capture['calls']])
        mapping = out.parent / 'launch-mapping.json'
        inferred = infer_native_gpu_capture(out, mapping)
        self.assertEqual(inferred.returncode, 2, inferred.stderr)
        self.assertEqual(inferred.stderr, '')
        payload = json.loads(inferred.stdout)
        self.assertEqual(payload['status'], 'unsupported')
        self.assertIn('connections', payload['reason'])
        self.assertFalse(mapping.exists())

    def test_unknown_numa_membership_capture_is_unsupported(self):
        captured, out = capture_cpu_project(omit_domain="domain_h")
        directory = out.parent
        self.assertEqual(captured.returncode, 0, captured.stderr)
        capture = json.loads(out.read_text())
        self.assertEqual(capture["calls"][-1]["tool"], "computwin_release_machine")
        unknown = [detail for detail in capture["details"]
                   if detail["entity"].get("component_id") in ("cpu_h", "memory_h")]
        self.assertEqual(sorted(detail["entity"]["component_id"] for detail in unknown), ["cpu_h", "memory_h"])
        for detail in unknown:
            for key in ("configured_numa_domain_id", "configured_numa_socket_id"):
                prop = detail["properties"][key]
                self.assertEqual(prop["state"], "unknown", detail["entity"])
                self.assertNotIn("value", prop)
        mapping = directory / "stencil-mapping.json"
        planned = subprocess.run(
            [sys.executable, "-m", "examples.workloads", "plan", str(out),
             "--shape", "4", "4", "4", "--mapping", str(mapping)],
            cwd=ROOT, capture_output=True, text=True,
            env={**os.environ, "PYTHONPATH": str(ROOT / "python/computwin_topology/src")},
        )
        self.assertEqual(planned.returncode, 2, planned.stderr)
        self.assertEqual(planned.stderr, "")
        payload = json.loads(planned.stdout)
        self.assertEqual(payload["status"], "unsupported")
        self.assertIn("unknown", payload["reason"].lower())
        self.assertFalse(mapping.exists())


if __name__ == "__main__":
    unittest.main()
