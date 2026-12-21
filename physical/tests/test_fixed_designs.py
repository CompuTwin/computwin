"""Apply the original fixed-project topology expectations to the reopened physical wiring."""
from collections import Counter, defaultdict
from functools import lru_cache
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from corpus import ROOT
from test_reference import Snapshot

sys.path.insert(0, str(ROOT / "tests/fixtures/native_diag"))
import native_gate as gate


def fixed_wiring(model):
    kinds, switches, auxiliary = Counter(), {}, {}
    devices = []
    pending = [model.top]
    while pending:
        path = pending.pop()
        kind = model.locate(path)["kind"]
        kinds[kind] += 1
        # A tray's exported port and the NIC behind it name the same end of a cable.
        # Start at bound physical endpoints so both traversals identify that end alike.
        endpoint, = model.db.execute("select endpoint from definition where id=?",
                                     (model.definition(path),)).fetchone()
        if endpoint and kind not in ("panel", "connection"):
            devices.append(path)
        if kind == "switch":
            switches[path] = model.component(path)["specification"]["switch_tier"]
        for key, value in model.physical(path, "auxiliary_switch_kinds").get("auxiliary_switch_kinds", {}).items():
            auxiliary[key.replace("\x01", path)] = value
        pending.extend(model.children(path))

    # A physical fabric link can consist of several cable segments joined at panels.
    # Walk each device port up to the next device and count a link once from either end.
    links, degrees = set(), Counter()
    component = lru_cache(None)(model.component)
    connections = lru_cache(None)(model.connections)
    for device in devices:
        terminals = {t["id"] for t in component(device)["specification"]["terminals"]
                     if t["logical_index"] is not None}
        for pin, terminal in model.db.execute("select pin,terminal from physical_port where owner=?",
                                              (model.definition(device),)):
            if terminal not in terminals:
                continue
            start = f"{device}:{pin}"
            pending = [start]
            visited = set()
            while pending:
                address = pending.pop()
                if address in visited:
                    continue
                visited.add(address)
                for link in connections(address):
                    peer = link["peer"]
                    if peer is None or not component(link["connection"])["cable"]:
                        continue
                    path, pin = peer.rsplit(":", 1)
                    if model.locate(path)["kind"] == "panel":
                        pending.extend(model.continuations(path, pin))
                    else:
                        ends = tuple(sorted((start, peer)))
                        if ends not in links:
                            links.add(ends)
                            degrees.update(port.rsplit(":", 1)[0] for port in ends)
    return kinds, switches, auxiliary, links, degrees


class FixedFabrics(unittest.TestCase):
    def test_dependency_trace_preserves_the_installation(self):
        source = ROOT / "examples/designs/minimal-leaf-spine/design.json"
        cli = os.environ.get("COMPUTWIN_BIN", "computwin")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for mode in ("normal", "traced"):
                env = os.environ.copy()
                env["COMPUTWIN_FACT_EDGES"] = "1" if mode == "traced" else "0"
                build = subprocess.run([cli, "build", source, "-o", root / mode], env=env,
                                       check=True, capture_output=True, text=True)
                edges = [json.loads(line.removeprefix("FACT_EDGE ")) for line in build.stderr.splitlines()
                         if line.startswith("FACT_EDGE ")]
                if mode == "traced":
                    self.assertTrue(edges)
                    self.assertTrue(all(edge["distinct_key_pairs"] > 0 for edge in edges))
                    pairs = [(edge["caller"], edge["dependency"]) for edge in edges]
                    self.assertEqual(pairs, sorted(set(pairs)))
                else:
                    self.assertEqual(edges, [])
            self.assertEqual((root / "normal/model.sqlite").read_bytes(),
                             (root / "traced/model.sqlite").read_bytes())

    def test_original_fixed_projects(self):
        cli = ROOT / "physical/computwin"
        for spec in json.loads(gate.DIMENSIONS.read_text())["fixed_projects"]:
            with self.subTest(project=spec["id"]), tempfile.TemporaryDirectory() as tmp:
                source = ROOT / spec["project"]
                saved = Path(tmp) / "design.graph"
                checks = subprocess.check_output([cli, "validate", source])
                subprocess.run([cli, "build", source, "-o", saved], check=True)
                self.assertEqual(subprocess.check_output([cli, "validate", saved]), checks)
                if spec["id"] == "nvl72-one-rack":
                    tray = "DC/HALL/ROW_0/RACK_0/nvswitch_tray_s1_0"
                    trace = subprocess.run([cli, "trace", saved, "--verbose",
                                            "--from", tray + "/p0", "--to", tray + "/p2"],
                                           text=True, capture_output=True)
                    self.assertEqual(trace.returncode, 0, trace.stdout + trace.stderr)
                    self.assertIn("Logical hops: 2 (0 cable segments, 2 internal hops)", trace.stdout)
                    self.assertIn("p0 -> asics[0]/chip#crossbar", trace.stdout)
                    self.assertIn("asics[0]/chip#crossbar -> p2", trace.stdout)
                with Snapshot(saved) as model:
                    kinds, switches, auxiliary, links, degrees = fixed_wiring(model)
                    row = model.db.execute("select value from design_fact where name='switch_tiers'").fetchone()
                    self.assertEqual([t["name"] for t in json.loads(row[0])] if row else [],
                                     spec["tier_names"])
                self.assertEqual((kinds["computer"], kinds["panel"], len(links), len(auxiliary)),
                                 (spec["computes"], spec["panels"], spec["cables"], spec["aux"]))
                by_tier = defaultdict(list)
                for device, tier in switches.items():
                    if device in auxiliary:
                        self.assertEqual(auxiliary[device], "nv_switch")
                        self.assertEqual(degrees[device], 0)
                    else:
                        by_tier[tier].append(degrees[device])
                self.assertEqual(set(by_tier), set(spec["tiers"]))
                for tier, want in spec["tiers"].items():
                    values = by_tier[tier]
                    self.assertEqual(len(values), want["count"])
                    if "degrees" in want:
                        self.assertEqual(Counter(values), {int(k): n for k, n in want["degrees"].items()})
                    if "degree_sum" in want:
                        self.assertEqual(sum(values), want["degree_sum"])
