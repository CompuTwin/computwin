"""Programming-visible resources and paths in the public machine examples."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
DESIGNS = ROOT / "examples/designs"
CLI = os.environ.get("COMPUTWIN_BINARY", str(ROOT / "target/debug/computwin"))
HALO = ROOT / "examples/showcase/torus_halo.py"
SDK_ENV = dict(os.environ, PYTHONPATH=str(ROOT / "python/computwin_topology/src"),
               COMPUTWIN_BINARY=CLI)


def run(*args, **kwargs):
    proc = subprocess.run(args, cwd=ROOT, text=True, capture_output=True, timeout=180, **kwargs)
    if proc.returncode:
        raise AssertionError(f"{args}: {proc.stderr[-1200:]}\n{proc.stdout[-600:]}")
    return proc.stdout


class MachineExamples(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.temp = Path(scratch.name).resolve()

    def build(self, name, manifest="design.json", **parameters):
        original = DESIGNS / name
        project = original / manifest
        if parameters:
            # Preserve the project-relative library paths in a temporary manifest.
            data = json.loads(project.read_text())
            data["parameters"].update(parameters)
            for key in ("sources", "library_dirs", "specifications", "constraints"):
                data[key] = [os.path.relpath((original / p).resolve(), self.temp)
                             for p in data.get(key, [])]
            project = self.temp / "design.json"
            project.write_text(json.dumps(data))
        variant = "".join(f"-{key}{value}" for key, value in sorted(parameters.items()))
        graph = self.temp / f"{name}-{Path(manifest).stem}{variant}.graph"
        run(CLI, "build", project, "-o", graph)
        return graph

    def path(self, graph, src, dst, length):
        answer = json.loads(run(CLI, "reach", graph, src, dst))
        self.assertEqual(answer["outcome"], "satisfied")
        self.assertEqual(len(answer["witness"]), length)
        return [e["owner"] for e in answer["witness"]]

    def resources(self, name, *owners):
        graph = self.build(name)
        report = json.loads(run(sys.executable, ROOT / "examples/showcase/node_resources.py",
                                graph, *owners, env=SDK_ENV))
        self.assertEqual(report["runtime"]["state"], "unknown")
        return report["owners"]

    def test_inventory_is_owner_scoped_across_pages(self):
        owners = self.resources("hpc-node-comparison", "frontier", "lumi_g", "el_capitan",
                                "aurora", "alps_gh200")

        def locality(owner):
            return {path: (group["per_component"]["configured_numa_socket_id"].get("value"),
                           group["per_component"]["configured_numa_domain_id"].get("value"))
                    for group in owners[owner]["groups"] for path in group["instances"]}

        for name in ("frontier", "lumi_g"):
            counts = owners[name]["counts_by_kind"]
            self.assertEqual((counts["cpu"], counts["gpu_package"], counts["die"]), (8, 4, 8))
            domains = locality(name)
            for i, domain in enumerate((3, 1, 0, 2)):
                self.assertEqual(domains[f"hardware/modules[{i}]/package_gpu"], ("s0", f"d{domain}"))
                for j in (0, 1):
                    self.assertEqual(domains[f"cpu/l3[{2*domain+j}]/cpus"], ("s0", f"d{domain}"))
        aurora = locality("aurora")
        self.assertEqual(sum("/gpu/tile" in path for path in aurora), 12)
        for i in range(2):
            self.assertEqual(aurora[f"sockets[{i}]/dram"], (f"s{i}", f"d{i}"))
            self.assertEqual(aurora[f"sockets[{i}]/hbm"], (f"s{i}", f"d{i+2}"))
        alps = next(g for g in owners["alps_gh200"]["groups"]
                    if g["specification"] == "hpc.alps.lpddr5x.v1")
        self.assertEqual(alps["count"], 4)
        self.assertEqual(int(alps["per_component"]["capacity_bytes"]["value"]), 128 * 10**9)
        self.assertEqual(owners["el_capitan"]["counts_by_kind"]["die"], 4*(3 + 6 + 4))
        groups = owners["el_capitan"]["groups"]
        for suffix in ("mi300a", "hbm3"):
            domains = [g["per_component"]["configured_numa_domain_id"]["value"] for g in groups
                       if g["specification"] == f"hpc.elcapitan.{suffix}.v1"]
            self.assertCountEqual(domains, ["d0", "d1", "d2", "d3"])

    def test_cloud_uses_provider_units_and_keeps_conflicting_memory_unknown(self):
        owners = self.resources("cloud-accelerator-nodes", "p5", "nd_h100_v5", "p6_b300")

        def gpu_capacity(name):
            return next(g["per_component"]["capacity_bytes"] for g in owners[name]["groups"]
                        if g["per_component"]["component_kind"]["value"] == "gpu_package")

        self.assertEqual(int(gpu_capacity("p5")["value"]), 80 * 2**30)
        self.assertEqual(int(gpu_capacity("nd_h100_v5")["value"]), 80 * 10**9)
        self.assertEqual(gpu_capacity("p6_b300")["state"], "unknown")

    def test_placement_groups_only_compute_nodes_by_captured_chassis(self):
        name = "cray-ex-cabinets"
        for system, per_chassis in enumerate((16, 8, 16, 14)):
            with self.subTest(system=system):
                graph = self.build(name, SYSTEM=system, FULL=0)
                prefix = "site/rows[0]/row" if system == 3 else "site"
                rack = prefix + "/cabinets[0]/rack"
                raw = run(sys.executable, DESIGNS / name / "placement.py", graph, rack, "15",
                          env=SDK_ENV)
                report = json.loads(raw)
                self.assertEqual(report["runtime"]["state"], "unknown")
                self.assertEqual(report["installed_compute_nodes"], 8 * per_chassis)
                sizes = [15] if per_chassis >= 15 else [per_chassis, 15 - per_chassis]
                self.assertEqual(report["minimum_chassis"], len(sizes))
                groups = report["candidate"]
                self.assertEqual([len(g["nodes"]) for g in groups], sizes)
                self.assertEqual(len({node for g in groups for node in g["nodes"]}), 15)
                for group in groups:
                    expected = [group["chassis"] + "/rabbit"] if system == 2 else []
                    self.assertEqual(group["storage"], expected)
                    for node in group["nodes"]:
                        self.assertTrue(node.startswith(group["chassis"] + "/blades["))

    def test_captured_trays_scope_cli_and_paged_session_devices(self):
        from unittest.mock import patch
        with patch.object(sys, "path", [SDK_ENV["PYTHONPATH"], *sys.path]):
            from computwin_topology.target import TargetError, TargetSession

        graph = self.build("cray-ex-cabinets")
        rack = "site/rows[0]/row/cabinets[0]/rack"
        with TargetSession(graph, executable=CLI) as target:
            cabinet = target.query("list", kinds=["device"], hierarchy_scope=rack,
                                   include_properties=True, properties=["hierarchy_ancestry"],
                                   page_size=160)
            self.assertIsNone(cabinet["next_cursor"])
            groups = {}
            for item in cabinet["items"]:
                ancestry = item["properties"]["hierarchy_ancestry"]["value"]
                tray, = (a["path"] for a in ancestry if a["kind"] == "tray")
                groups.setdefault(tray, []).append(item["entity"])
            self.assertEqual(len(groups), 8)
            for index in (0, 5):
                tray = next(t for t in groups if f"/chassis[{index}]/" in t)
                expected = groups[tray]
                self.assertEqual(len(expected), 14)
                args = dict(kinds=["device"], hierarchy_scope=tray)
                with self.subTest(index=index, client="cli"):
                    response = json.loads(run(CLI, "target", "query", graph, "--operation",
                                              "list", "--arguments", json.dumps(args), "--json"))
                    self.assertEqual([d["entity"] for d in response["items"]], expected)
                with self.subTest(index=index, client="session"):
                    actual = []
                    for size in (3, 3, 3, 3, 2):
                        page = target.query("list", **args, page_size=3)
                        self.assertEqual(len(page["items"]), size)
                        actual.extend(d["entity"] for d in page["items"])
                        args["cursor"] = page["next_cursor"]
                    self.assertIsNone(args["cursor"])
                    self.assertEqual(actual, expected)

            device = cabinet["items"][0]["entity"]["path"]
            for scope, kind, code in [(rack + "/missing", "device", "ENTITY_NOT_FOUND"),
                                      (device, "device", "ENTITY_NOT_FOUND"),
                                      (rack, "fabric_port", "INVALID_ARGUMENT")]:
                with self.subTest(scope=scope, kind=kind):
                    with self.assertRaises(TargetError) as raised:
                        target.query("list", hierarchy_scope=scope, kinds=[kind])
                    self.assertEqual(raised.exception.code, code)

    def test_cray1_capacity_excludes_check_bits_and_registers(self):
        for banks in (8, 16):
            with self.subTest(banks=banks):
                graph = self.build("cray-1-vector", BANKS=banks)
                brief = json.loads(run(CLI, "target", "brief", graph, "--json"))
                groups = {g["specification"]["id"]: g for g in brief["hardware_groups"]}
                self.assertEqual(groups["cray1.data_bit.v1"]["count"], banks * 64)
                self.assertEqual(groups["cray1.check_bit.v1"]["count"], banks * 8)
                self.assertEqual(groups["cray1.v.v1"]["count"], 8)
                bank = groups["cray1.bank.v1"]
                self.assertEqual(bank["count"], banks)
                self.assertEqual(bank["facts"]["capacity_bytes"], 65536 * 8)

    def test_lumig_binding_and_switch_neighbors(self):
        scope = "rack/chassis[0]/assembly"
        origin = f"{scope}/blades[0]/positions[0]/node"
        sibling = f"{scope}/blades[0]/positions[1]/node"
        for group, nodes in [(0, 124), (23, 126)]:
            for paired in (0, 1):
                with self.subTest(group=group, paired=paired):
                    graph = self.build("lumi-g-group", GROUP=group, PAIRED=paired)
                    counts = json.loads(run(CLI, "inspect", graph))["inventory"]
                    self.assertEqual((counts["computes"], counts["switches"]), (nodes, 32))
                    self.assertEqual(counts["cables"], 4 * nodes + 32 * 31 // 2)
                    path = self.path(graph, origin + "/nic0", sibling + "/nic0",
                                     7 if paired else 4)
                    self.assertEqual(path[1], f"{scope}/switches[0]/router")
                    if paired:
                        self.assertEqual(path[3], "rack/switches[0]/peers[2]/link")
                    if group == 0 and paired:
                        gpu = dict(kind="internal_component", owner_path=origin,
                                   component_id="hardware/modules[0]/package_gpu")
                        detail = json.loads(run(CLI, "target", "inspect", graph,
                                                "--entity", json.dumps(gpu), "--json"))["detail"]
                        domain = detail["properties"]["configured_numa_domain_id"]
                        self.assertEqual(domain["value"], "d3")
                        nic = dict(gpu, component_id="hardware/modules[0]/adapter")
                        args = json.dumps(dict(entity=nic, direction="both"))
                        binding, = json.loads(run(CLI, "target", "query", graph,
                                                 "--operation", "connections",
                                                 "--arguments", args, "--json"))["items"]
                        self.assertEqual(binding["kind"], "fabric_binding")
                        self.assertEqual(binding["fabric_port"]["path"], origin + "/nic0")

    def test_dragonfly_population_moves_only_the_remainder(self):
        for manifest, sizes in [("design.json", [9, 9, 8]), ("design-population.json", [8, 8, 10])]:
            graph = self.build("showcase-lumi", manifest, COMPUTERS=26, GROUPS=3, SWITCHES=4)
            model = json.loads(run(CLI, "inspect", graph))
            self.assertEqual(model["inventory"]["computes"], 26)
            self.assertEqual(model["inventory"]["cables"], 3*26*4 + 3*6 + 3*4)
            terms = model["terms"]["definitions"]

            def children(cell, module):
                return [c for c in terms[str(cell["term"])]["cells"] if c["module"] == module]

            groups = {c["name"]: c for term in terms.values() for c in term["cells"]
                      if c["module"] == "rt_sdf_group"}
            for i, expected in enumerate(sizes):
                racks = children(groups[f"groups[{i}]/group"], "rt_sdf_compute_rack")
                self.assertEqual(sum(len(children(r, "rt_sdf_computer")) for r in racks), expected)

    def test_classic_diameters_include_injection_and_forwarding(self):
        for name, first, last, steps in [
            ("cm-2-subcube", "chips[0]", "chips[63]", 6),
            ("cray-t3e-torus", "pe[0]", "pe[42]", 6),
            ("blue-gene-l-midplane", "boards[0]/cards[0]/chips[0]", "boards[9]/cards[2]/chips[0]", 12),
            ("fugaku-tofu", "sites[0]", "sites[187]", 7),
        ]:
            with self.subTest(machine=name):
                graph = self.build(name)
                self.path(graph, first + "/node/local", last + "/node/local", 3*steps + 4)
                if name == "cray-t3e-torus":
                    plan = json.loads(run(sys.executable, HALO, graph, env=SDK_ENV))
                    self.assertEqual(plan["messages_by_hops"]["numeric_order"], {"1": 384})
                    self.assertEqual(plan["ranks"][42]["device"], "pe[42]/node")
                    self.assertEqual(plan["ranks"][42]["xyz"], [2, 2, 2])
                if name == "fugaku-tofu":
                    self.path(graph, "sites[0]/node/local", "sites[64]/node/local", 7)
                    brief = json.loads(run(CLI, "target", "brief", graph, "--json"))
                    hbm = next(g for g in brief["hardware_groups"]
                               if g["specification"]["id"] == "fugaku.hbm2.v1")
                    self.assertEqual(hbm["count"], 192 * 4)
                    self.assertEqual(hbm["facts"]["capacity_bytes"], 8 * 2**30)

    def test_ironwood_wrap_disappears_in_a_subcube(self):
        full = self.build("ironwood-tpu7x")
        start = "hosts[0]/chips[0]/node/local"
        # The fourth Y coordinate wraps only in the complete cube.
        path = self.path(full, start, "hosts[2]/chips[2]/node/local", 7)
        self.assertTrue(any("/wrap/" in p for p in path))
        plan = json.loads(run(sys.executable, HALO, full, env=SDK_ENV))
        self.assertEqual(plan["shape_xyz"], [4, 4, 4])
        self.assertEqual(plan["messages_by_hops"], {
            "numeric_order": {"1": 192, "2": 128, "4": 64}, "torus_order": {"1": 384},
        })
        self.assertEqual(len({r["device"] for r in plan["ranks"]}), 64)
        for row in plan["ranks"]:
            x, y, z = row["xyz"]
            self.assertEqual(row["rank"], x + 4*y + 16*z)
            host, chip = x//2 + 2*(y//2) + 4*z, x%2 + 2*(y%2)
            self.assertEqual(row["device"], f"hosts[{host}]/chips[{chip}]/node")
        half = self.build("ironwood-tpu7x", X=2)
        path = self.path(half, start, "hosts[1]/chips[2]/node/local", 13)
        self.assertFalse(any("/wrap/" in p for p in path))
        rejected = subprocess.run([sys.executable, HALO, half], env=SDK_ENV, text=True,
                                  capture_output=True, timeout=60)
        self.assertEqual(rejected.returncode, 2)
        self.assertIn("six signed neighbors", rejected.stderr)

    def test_trainium_peer_and_switch_routes(self):
        for generation, server, chip, hops in [(1, 1, 15, 13), (2, 17, 3, 19)]:
            with self.subTest(generation=generation):
                graph = self.build("trainium3-ultraserver", GEN=generation)
                src = "left/servers[0]/host/chips[0]/node/local"
                peer = self.path(graph, src, src.replace("left", "right"), 7)
                self.assertIn("peers[0]/cross_rack", peer)
                self.path(graph, src, f"right/servers[{server}]/host/chips[{chip}]/node/local", hops)

    def test_backend_spread_changes_direct_neighbors_at_constant_bandwidth(self):
        for spread, edges in [(1, 1), (0, 9)]:
            with self.subTest(spread=spread):
                graph = self.build("meta-prometheus-bag", SPREAD=spread)
                model = json.loads(run(CLI, "inspect", graph))
                self.assertEqual(model["inventory"]["cables"], 216 + 144 + 32 + 16)
                self.assertEqual(model["inventory"]["switches"], 20)
                path = self.path(graph, "study/west/aggregation[0]/sw/remote_side1",
                                 "study/east/aggregation[1]/sw/remote_side0", edges)
                self.assertIn("study/local_bag[0]/paths[1]/regional", path)
                self.path(graph, "study/west/catalina/first/modules[0]/node/p0",
                          "study/east/clemente/single/modules[35]/node/p1", 19)

    def test_nvidia_fabrics(self):
        b200 = self.build("nvidia-dgx-b200-superpod")
        model = json.loads(run(CLI, "inspect", b200))
        self.assertEqual(model["inventory"]["cables"], 248 + 4 + 256)
        self.assertEqual(model["inventory"]["transceivers"], 31*4 + 12*32 + 4)
        src = "unit/racks[0]/rack/hosts[0]/node/nic0"
        dst = "unit/racks[7]/rack/hosts[2]/node/"
        self.path(b200, src, dst + "nic0", 4)
        self.path(b200, src, dst + "nic7", 10)

        rubin = self.build("vera-rubin-nvl72")
        model = json.loads(run(CLI, "inspect", rubin))
        self.assertEqual(model["inventory"]["internal_topology.logical_links"], 3*72*36)
        self.assertEqual(model["inventory"]["transceivers"], 216 + 216 + 432)
        facts = [t["fact"] for t in model["producer_facts"]["hop_constraints"]["terms"]]
        scoped = {c["domain"]: int(c["instances"]) for f in facts for c in f["claims"]
                  if c["kind"] == "scoped"}
        self.assertEqual(scoped, {f"asic{a}": 3 for a in range(36)})
        declarations = {k: v for f in facts for k, v in f["declarations"].items()}
        for a in range(36):
            decl = declarations[f"asic{a}"]
            self.assertEqual(set(decl["own_pins"]),
                             {f"hosts[{h}]/node/nv[{36*g+a}]" for h in range(18) for g in range(4)})
            self.assertEqual([c["value"] for c in decl["clauses"]
                              if c["property"] == "MaxHopCount"], [4])
        planes = {c["domain"]: c for f in facts for c in f["claims"] if c["kind"] == "absolute"}
        self.assertEqual(set(planes), {"plane0", "plane1"})
        for plane in planes.values():
            self.assertEqual(len(plane["pins"]), 216)
            self.assertEqual([c["value"] for c in plane["clauses"]
                              if c["property"] == "MaxHopCount"], [10])
        replay = json.loads(run(CLI, "validate", rubin, "--sources",
                                DESIGNS / "vera-rubin-nvl72" / "design.v", "--format", "json"))
        self.assertTrue(replay["passed"])
        for result in (model, replay):
            checks = {c["check_name"]: c for c in result["checks"]}
            for check in ("graph.full_mesh_reachability", "graph.fabric_only_reachability",
                          "graph.no_partitions", "verify.IsolationIndependence"):
                self.assertTrue(checks[check]["passed"], checks[check])
            self.assertIn("110 connected components align with 110 declared",
                          checks["graph.no_partitions"]["message"])
            bridges = checks["graph.no_bridges"]["details"]
            self.assertEqual(bridges["fabric_cable_bridges"], 0)
            self.assertEqual(bridges["endpoint_attachment_cable_bridges"], 432 + 3*72*36)
        src = "unit/compute[0]/rack/hosts[0]/node/"
        dst = "unit/compute[0]/rack/hosts[17]/node/"
        path = self.path(rubin, src + "nv0", dst + "nv108", 4)
        self.assertIn("unit/compute[0]/rack/switches[0]/tray/asics[0]/chip", path)
        path = self.path(rubin, src.replace("compute[0]", "compute[2]") + "nv35",
                         dst.replace("compute[0]", "compute[2]") + "nv143", 4)
        self.assertIn("unit/compute[2]/rack/switches[8]/tray/asics[3]/chip", path)
        self.path(rubin, src + "nic0", dst.replace("compute[0]", "compute[2]") + "nic6", 10)

    def test_shell_geometry_and_heat_follow_a_reduced_population(self):
        name = "space-datacenter-2gw"
        graph = self.build(name, COLUMNS=2)
        raw = run(CLI, "inspect", graph)
        model = json.loads(raw)
        analysis = [sys.executable, DESIGNS / name / "thermal.py", "-", "--json"]
        data = json.loads(run(*analysis, input=raw))
        self.assertEqual(data["model_id"], model["model_id"])
        self.assertEqual(len(data["vertices"]), 60)
        self.assertEqual(sum(len(f["banks"]) for f in data["faces"]), 336)
        self.assertAlmostEqual(data["used_mw"], 521.6)
        self.assertAlmostEqual(data["shell_m2"], 4908249, delta=10)
        for domain in model["producer_facts"]["latency_bounds"]["domains"]:
            self.assertEqual(domain["worst_ps"], 10_000_000)
            self.assertEqual(domain["path_spread"]["worst_ps"], 0)
        cold = subprocess.run([*analysis, "--kelvin", "200"], input=raw, text=True,
                              capture_output=True, timeout=30)
        self.assertEqual(cold.returncode, 1)
        self.assertEqual(len(json.loads(cold.stdout)["overloaded"]), 32)
