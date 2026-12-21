"""Native CPU fill-in: the planner reads a capture this MCP server just resolved."""
from pathlib import Path
import json
import hashlib
import os
import shutil
import subprocess
import sys
import unittest
from tests.acceptance.native_consumers.support import (
    captured_from_seal, evidence_directory, recorded, selected_client_bin, stage_sealed_model,
)

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "python/computwin_topology/src"))

from examples.workloads import plan_stencil  # noqa: E402


CPU_PROJECT = "fill-in-cpu-node"
CPU_OWNER = "Lab/FillIn/machine/host"
UNKNOWN_KEYS = {
    "capacity_bytes",
    "configured_cuda_ordinal",
    "configured_hostname",
    "configured_gpu_count",
    "configured_gpu_memory_bytes",
}


def native_bundle():
    configured = os.environ.get('COMPUTWIN_NATIVE_BUNDLE')
    if not configured:
        raise AssertionError('Set COMPUTWIN_NATIVE_BUNDLE to a compatible native bundle; see docs/install.md')
    bundle = Path(configured).expanduser().resolve()
    for relative in ('bin/computwin',):
        if not (bundle / relative).exists():
            raise AssertionError(f'Native bundle is missing {relative}: {bundle}')
    return bundle


def capture_machine(machine, root, owner, kind="numa", timeout=180, include_components=False, env=None):
    bundle = native_bundle()
    scratch = evidence_directory('racktwin-native-')
    os.chmod(scratch, 0o700)
    private = scratch / "scratch"
    private.mkdir(mode=0o700)
    out = scratch / "capture.json"
    result = recorded(
        [
            "node", str(ROOT / "scripts/capture_machine.mjs"),
            "--bundle", str(bundle),
            "--machine", str(machine),
            "--root", str(root),
            "--owner", owner,
            "--scratch", str(private),
            "--out", str(out),
            "--kind", kind,
            # Exact GPU identities come only from captured internal components.
            *(["--include-components"] if include_components else []),
        ],
        scratch, 'capture', cwd=ROOT, timeout=timeout, env=env,
    )
    return result, out


def capture_cpu_project(name=CPU_PROJECT, *, omit_domain=None):
    # Reuse manifest-copying support; the helper does not add hardware facts.
    from tests.acceptance.native_consumers.native_gpu_support import prepare_native_gpu_project
    directory = evidence_directory('racktwin-native-cpu-')
    source = prepare_native_gpu_project(name, directory)
    if omit_domain is not None:
        manifest = json.loads((source / 'design.json').read_text())
        removed = 0
        for relative in manifest['specifications']:
            path = source / relative
            document = json.loads(path.read_text())
            for component in document['components']:
                if component['id'] == 'configured.fill-in.cpu-node.v1':
                    domains = component['numa']['domains']
                    kept = [domain for domain in domains if domain['id'] != omit_domain]
                    removed += len(domains) - len(kept)
                    component['numa']['domains'] = kept
            path.write_text(json.dumps(document))
        assert removed == 1, 'omit exactly one authored NUMA domain'
    graph = directory / 'native.graph'
    built = recorded([selected_client_bin() / 'computwin', 'build', source / 'design.json',
                      '-o', graph], directory, 'build', cwd=ROOT, timeout=120)
    if built.returncode:
        raise AssertionError(built.stderr)
    model_path, sealed = stage_sealed_model(graph)
    inspection = recorded([selected_client_bin() / 'computwin', 'inspect', model_path],
                          directory, 'inspect', cwd=directory, timeout=120)
    if inspection.returncode:
        raise AssertionError(inspection.stderr)
    model = json.loads(inspection.stdout)
    inputs = {}
    source_rows = model['sources'] if model_path.name == 'model.sqlite' else model['evidence']['inputs']
    for item in source_rows:
        path = (source / item['path']).resolve()
        assert path.is_relative_to(source.resolve()), path
        assert hashlib.sha256(path.read_bytes()).hexdigest() == item['sha256'], path
        inputs[item['path']] = item['sha256']
    assert inputs
    (directory / 'compiled-inputs.json').write_text(json.dumps(inputs, indent=2))
    shutil.rmtree(source)
    assert not source.exists()
    captured, out = capture_machine(model_path, directory,
                                   CPU_OWNER if name == CPU_PROJECT else 'host',
                                   env={**os.environ, 'COMPUTWIN_YOSYS': '/nonexistent/disabled-yosys'})
    if captured.returncode == 0:
        capture = captured_from_seal(model_path, sealed, out)
        for detail in capture['details']:
            origin = detail['producer_origin']
            assert origin['attribution'] == 'producer'
            assert inputs[origin['document']['path']] == origin['document']['sha256']
    return captured, out



class NativeCpuFillIn(unittest.TestCase):
    def test_cpu_fill_in_capture_plans_from_known_membership_and_leaves_capacity_unknown(self):
        result, out = capture_cpu_project()
        self.assertEqual(result.returncode, 0, result.stderr)
        capture = json.loads(out.read_text())
        self.assertEqual(capture["strategy"], "numa")
        self.assertEqual(capture["scope"]["owner"], CPU_OWNER)
        self.assertTrue(str(capture["source"]["uri"]).endswith("/detached.graph/model.sqlite"))
        self.assertEqual(capture["coverage"]["runtime"], "not_observed")
        tools = [call["tool"] for call in capture["calls"]]
        self.assertIn("computwin_resolve_machine", tools)
        self.assertIn("computwin_list_components", tools)
        self.assertIn("computwin_inspect_component", tools)
        self.assertEqual(tools[-1], "computwin_release_machine")

        domains = {}
        for detail in capture["details"]:
            props = detail["properties"]
            for key, prop in props.items():
                if not isinstance(prop, dict):
                    continue
                if "distance" in key or key in UNKNOWN_KEYS:
                    self.assertNotEqual(prop.get("state"), "known", key)
                    self.assertNotIn("value", prop)
            kind = props.get("component_kind", {})
            if kind.get("state") != "known" or kind.get("value") not in ("cpu", "memory"):
                continue
            domain = props["configured_numa_domain_id"]
            socket = props["configured_numa_socket_id"]
            self.assertEqual(domain["state"], "known", detail["entity"])
            self.assertEqual(socket["state"], "known", detail["entity"])
            entry = domains.setdefault(domain["value"], {"socket": socket["value"], "cpu": 0, "memory": 0})
            self.assertEqual(entry["socket"], socket["value"])
            entry[kind["value"]] += 1
        self.assertEqual(len(domains), 8)
        self.assertEqual(sorted({entry["socket"] for entry in domains.values()}), ["socket_a", "socket_b"])
        self.assertTrue(all(entry["cpu"] >= 1 and entry["memory"] >= 1 for entry in domains.values()))
        for socket in ("socket_a", "socket_b"):
            self.assertEqual(sum(entry["socket"] == socket for entry in domains.values()), 4)

        plan = plan_stencil(capture, [64, 8, 8])
        self.assertEqual(plan["status"], "planned")
        self.assertEqual(plan["source"], capture["source"])
        self.assertEqual(plan["baseline"]["cross_socket_bytes"], 37440)
        self.assertEqual(plan["optimized"]["cross_socket_bytes"], 5184)

    def test_native_numa_project_keeps_the_same_explicit_mapping_oracle(self):
        captured, out = capture_cpu_project('numa')
        self.assertEqual(captured.returncode, 0, captured.stderr)
        capture = json.loads(out.read_text())
        self.assertEqual(capture['scope']['owner'], 'host')
        self.assertEqual({detail['entity']['component_id'] for detail in capture['details']},
                         {f'hardware/{kind}_{suffix}' for kind in ('cpu', 'memory')
                          for suffix in 'abcdefgh'} | {'hardware/nic'})
        plan = plan_stencil(capture, [64, 8, 8])
        self.assertEqual(plan['status'], 'planned')
        self.assertEqual(plan['baseline']['cross_socket_bytes'], 37440)
        self.assertEqual(plan['optimized']['cross_socket_bytes'], 5184)

    def test_plan_writes_rank_domain_halo_partners_and_socket_peers(self):
        captured, out = capture_cpu_project()
        self.assertEqual(captured.returncode, 0, captured.stderr)
        mapping_path = out.parent / "stencil-mapping.json"
        planned = subprocess.run(
            [sys.executable, "-m", "examples.workloads", "plan", str(out),
             "--shape", "64", "8", "8", "--mapping", str(mapping_path)],
            cwd=ROOT, capture_output=True, text=True,
            env={**os.environ, "PYTHONPATH": str(ROOT / "python/computwin_topology/src")},
        )
        self.assertEqual(planned.returncode, 0, planned.stderr)
        self.assertTrue(mapping_path.is_file(), "plan did not write the stencil mapping")
        mapping = json.loads(mapping_path.read_text())
        plan = json.loads(planned.stdout)
        self.assertEqual(mapping["format"], "computwin-stencil-mapping-v1")
        self.assertEqual(mapping["source"], plan["source"])
        self.assertEqual(mapping["local_shape"], [64, 8, 8])
        self.assertEqual(mapping["process_grid"], plan["process_grid"])
        self.assertEqual(mapping["baseline"]["cross_socket_bytes"], 37440)
        self.assertEqual(mapping["optimized"]["cross_socket_bytes"], 5184)
        self.assertEqual(mapping["baseline"]["socket_assignment"], plan["baseline"]["socket_assignment"])
        self.assertEqual(mapping["optimized"]["socket_assignment"], plan["optimized"]["socket_assignment"])
        partners = {rank: set() for rank in range(8)}
        for edge in plan["halo_edges"]:
            partners[edge["sender"]].add(edge["receiver"])
            partners[edge["receiver"]].add(edge["sender"])
        by_rank = {place["partition"]: place for place in plan["optimized"]["placement"]}
        self.assertEqual([row["rank"] for row in mapping["ranks"]], list(range(8)))
        for row in mapping["ranks"]:
            place = by_rank[row["rank"]]
            self.assertEqual(row["configured_domain"], place["configured_domain"])
            self.assertEqual(row["configured_socket"], place["configured_socket"])
            self.assertEqual(row["halo_partners"], sorted(partners[row["rank"]]))
            peers = sorted(other["partition"] for other in plan["optimized"]["placement"]
                           if other["configured_socket"] == place["configured_socket"] and other["partition"] != row["rank"])
            self.assertEqual(row["shares_socket_with"], peers)
            self.assertGreater(len(row["halo_partners"]), 0)
            self.assertGreater(len(row["shares_socket_with"]), 0)


if __name__ == "__main__":
    unittest.main()
