"""Public behavior of source-free snapshots of the original designs."""
import hashlib
import json
import os
import shutil
import sqlite3
import subprocess
import tempfile
import unittest
from pathlib import Path

from corpus import ROOT, verify_physical_invariants
from test_reference import Snapshot

CLI = ROOT / "physical/computwin"
NATIVE = os.environ.get("COMPUTWIN_BIN", "computwin")


class SavedTopology(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.saved = self.root / "candidate.graph/model.sqlite"

    def query(self, command, *args, code=0):
        run = subprocess.run([CLI, command, self.saved, *args], capture_output=True, text=True)
        self.assertEqual(run.returncode, code, run.stdout + run.stderr)
        return run.stdout if code == 0 else run.stdout + run.stderr

    @staticmethod
    def reseal(archive):
        model = archive / "model.sqlite"
        seal = archive / "trust/model.sqlite.json"
        value = json.loads(seal.read_bytes())
        value["sha256"] = hashlib.sha256(model.read_bytes()).hexdigest()
        value["model_id"] = "sha256:" + value["sha256"]
        seal.write_text(json.dumps(value))

    def build(self, project):
        subprocess.run([CLI, "build", project / "design.v", "-o", self.saved.parent], check=True)
        shutil.rmtree(project)
        verify_physical_invariants(self.saved)

    def prepare_project(self, relative="examples/designs/minimal-leaf-spine"):
        project = self.root / relative
        shutil.copytree(ROOT / relative, project)
        for folder in ("libraries", "specifications"):
            (self.root / folder).symlink_to(ROOT / folder)
        return project

    def test_installed_cable_modes_survive_source_removal(self):
        self.compare_cable_classes(preferences=True)

    def test_cable_modes_selected_by_peer_capabilities(self):
        self.compare_cable_classes(preferences=False)

    def compare_cable_classes(self, preferences):
        project = self.prepare_project("tests/fixtures/verilog/direct")
        manifest = project / "design.json"
        settings = json.loads(manifest.read_bytes())
        settings.update(constraints=["constraints.tcl"], objectives=["RT_PREFERRED_MODE"] if preferences else [])
        manifest.write_text(json.dumps(settings))
        specs = project / "devices.json"
        devices = json.loads(specs.read_bytes())
        for component in devices["components"]:
            mode, = component["modes"]
            component["modes"].append(dict(mode, id="eth200", rate_bps={"literal": 200_000_000_000}))
            for pin in component["terminals"]:
                pin["modes"].append("eth200")
        source = project / "design.v"
        unit = source.read_text().replace("module design;", "module pair;")
        if preferences:
            source.write_text(unit + "\nmodule design; pair slow(); pair fast(); endmodule\n")
        else:
            server = devices["components"][0]
            fast = dict(server, id="example.fast.v1", modes=[server["modes"][1]],
                        terminals=[dict(pin, modes=["eth200"]) for pin in server["terminals"]])
            devices["components"].append(fast)
            server["modes"] = server["modes"][:1]
            server["terminals"][0]["modes"] = ["eth100"]
            pair = unit[unit.index("module pair;"):]
            source.write_text(unit + '\n(* blackbox, rt_spec = "example.fast.v1" *)\n'
                              'module fast_server(inout wire uplink); endmodule\n'
                              + pair.replace("module pair;", "module fast_pair;").replace("server ", "fast_server ")
                              + "\nmodule design; pair slow(); fast_pair fast(); endmodule\n")
        specs.write_text(json.dumps(devices))
        clauses = []
        for pair, modes in [("slow", "eth100 eth200"), ("fast", "eth200 eth100")]:
            clauses += [
                f"create_network_domain {pair}",
                f"set_property RT_REACHABILITY_TERMINALS [concat [get_pins {pair}/left/uplink] "
                f"[get_pins {pair}/right/uplink]] [get_domains {pair}]",
            ]
            if preferences:
                clauses.append(f"set_property RT_PREFERRED_MODE {{{modes}}} [get_nets {pair}/left_end]")
        (project / "constraints.tcl").write_text("\n".join(clauses) + "\n")
        self.build(project)
        expected = [{"mode": name, "rate_bps": rate, "length_nm": 1_000_000_000, "count": "1"}
                    for name, rate in [("eth100", 100_000_000_000), ("eth200", 200_000_000_000)]]
        offline = dict(os.environ, COMPUTWIN_YOSYS="/no-source/yosys")
        inspected = json.loads(subprocess.check_output([NATIVE, "inspect", self.saved], env=offline))
        self.assertEqual(inspected["producer_facts"]["link_configurations"], expected)
        with sqlite3.connect(self.saved) as db:
            cable_placements = sum(
                int(placements)
                for (placements,) in db.execute(
                    "select t.placements from physical_term t join definition d "
                    "on t.definition=d.id where d.kind='connection'"
                )
            )
        self.assertEqual(cable_placements, 2)
        with Snapshot(self.saved) as model:
            self.assertEqual(
                [c["connection"] for c in model.connections("design/slow/left:uplink")],
                ["design/slow/cable"],
            )
            self.assertEqual(
                [c["connection"] for c in model.connections("design/fast/left:uplink")],
                ["design/fast/cable"],
            )

    def test_composite_switch(self):
        project = self.root / "composite"
        shutil.copytree(ROOT / "tests/fixtures/verilog/composite-switch", project)
        self.build(project)
        args = ["--from", "a/nic", "--to", "b/nic", "--verbose"]
        native_trace = subprocess.check_output([NATIVE, "trace", self.saved, *args], text=True)
        actual = self.query("trace", *args)
        for fragment in ("Logical hops: 10 (2 cable segments, 8 internal hops)",
                         "a/nic -> t/p0", "t/p0 -> t/h0#net", "t/h0#net -> t/h0/link",
                         "t/h0/link -> t/link/a", "t/link/a -> t/link/b", "conductor=t/link",
                         "t/link/b -> t/h1/link", "t/h1/link -> t/h1#net",
                         "t/h1#net -> t/p1", "t/p1 -> b/nic"):
            self.assertIn(fragment, native_trace)
            self.assertIn(fragment, actual)
        ports = subprocess.check_output([NATIVE, "ports", self.saved, "t"], text=True)
        self.assertIn("t/p0  from port port[0], export h0/port  modes uart", ports)
        self.assertIn("t/p1  from port port[1], export h1/port  modes uart", ports)
        missing = self.query("trace", "--from", "t/missing", "--to", "b/nic", code=1)
        self.assertIn("'t/missing' is not a port of 't'", missing)
        self.assertIn("export h0/port", missing)
        reach = ("reach", "design/a:nic", "design/b:nic")
        reached = json.loads(self.query(*reach))
        native = json.loads(subprocess.check_output([NATIVE, "reach", self.saved, "a/nic", "b/nic"]))
        self.assertEqual(reached["witness"], native["witness"])
        self.assertEqual((native["outcome"], len(native["witness"])), ("satisfied", 10))
        self.assertEqual([step["segments"] for step in native["witness"] if step["kind"] == "cable"],
                         [["lead_a"], ["lead_b"]])
        with Snapshot(self.saved) as model:
            self.assertEqual(model.continuations("design/t", "port[0]"), ["design/t:port[1]"])
        with sqlite3.connect(self.saved) as db:
            changed = db.execute("update physical_fact set value=json_remove(value,'$.topology.links[0]') "
                                 "where collection='internal_topology.instances'").rowcount
            self.assertEqual(changed, 1)
        self.assertIn("integrity mismatch", self.query(*reach, code=1))
        self.reseal(self.saved.parent)
        self.assertEqual(json.loads(self.query(*reach))["outcome"], "unknown")
        with Snapshot(self.saved) as model:
            self.assertEqual(model.continuations("design/t", "port[0]"), [])
        self.assertIn("no path between a/nic and b/nic", self.query("trace", *args, code=1))

    def test_leaf_failure(self):
        self.build(self.prepare_project())
        text = self.query("simulate", "--fail-vertex", "leaf_a")
        self.assertIn("4 device(s) cut off, 0 device(s) lost some redundancy", text)
        for server in range(4):
            self.assertIn(f"hosts[{server}]/server: nic0\n", text)

    def test_local_supply_cannot_power_sibling_boards(self):
        project = self.prepare_project("examples/designs/site-to-die")
        boards = [f"SITE/hall/row/racks[{rack}]/rack/nodes[{node}]/node/board"
                  for rack in range(2) for node in range(2)]
        spare = boards[0] + "/buck/vout"
        script = project / "constraints.tcl"
        rail = "set rail [get_pins SITE/feed/out]"
        script.write_text(script.read_text().replace(rail, rail + f"\nlappend rail {{*}}[get_pins {{{spare}}}]"))
        self.build(project)
        for index, board in enumerate(boards):
            witness = json.loads(subprocess.check_output(
                [NATIVE, "reach", self.saved, spare, board + "/pkg/die/vdd"]))
            self.assertEqual(witness["outcome"], "satisfied" if index == 0 else "unknown")
        result = self.query("simulate", "--fail-vertex", "SITE/feed")
        self.assertIn("3 device(s) cut off, 0 device(s) lost some redundancy", result)
        self.assertNotIn(boards[0] + "/pkg/die: vdd", result)
        for board in boards[1:]:
            self.assertIn(board + "/pkg/die: vdd", result)
        cable = self.query("simulate", "--fail-cable", boards[0] + "/core_supply")
        self.assertIn("1 device(s) cut off", cable)
        self.assertIn("Lost required in-domain pairs (routing: any): 2\n", cable)
        scope = self.query("simulate", "--fail-scope", boards[0] + "/core_supply")
        self.assertIn(boards[0] + "/pkg/die: vdd", scope)
        self.assertIn("Lost required in-domain pairs (routing: any): 2\n", scope)

    def test_dual_homed_network(self):
        project = self.root / "dual-homed"
        shutil.copytree(ROOT / "crates/fabric-cli/tests/fixtures/device_level_failure", project)
        self.build(project)
        text = self.query("simulate", "--fail-vertex", "rack0/tor_a_switch")
        self.assertIn("No device is cut off: 2 device(s) lost redundancy and stay connected", text)
        for server in range(2):
            self.assertIn(f"rack0/servers[{server}]/host: lost nic0; still has nic1", text)

    def test_fixed_port_uses_saved_binding(self):
        def snapshot_tables(path):
            queries = {
                "terms": "select id,definition,base,placements from physical_term order by 1",
                "cells": "select owner,ordinal,physical_name,child from cell order by 1,2",
                "variants": "select base,context,term from variant order by 1,2",
                "context_edges": "select parent,parent_context,child,first,until,context from context_edge order by 1,2,3,4,5,6",
                "overrides": "select term,context,collection,key,pointer,value from fact_override order by 1,2,3,4,5",
                "assessments": "select name,result from assessment order by 1",
                "scoped_assessments": "select term,name,result from definition_assessment order by 1,2",
                "checks": "select position,result from validation order by 1",
                "physical_rows": "select term,collection,key,value from physical_fact order by 1,2,3",
                "root_facts": "select name,value from design_fact order by 1",
                "authored_clauses": "select owner,target,rule,value,sets,location from authored_clause order by rowid",
            }
            with sqlite3.connect(path) as db:
                return {label: db.execute(sql).fetchall() for label, sql in queries.items()}

        self.build(self.prepare_project())
        baseline = snapshot_tables(self.saved)
        self.assertEqual(len(baseline), 11)
        self.assertTrue(
            any(
                row[:4] == ("design", "hosts[0]/server/uplink", "RT_PHYSICAL_PORT", '"nic0"')
                for row in baseline["authored_clauses"]
            )
        )
        report = self.query("report")
        pin = "design/hosts[0].server:uplink"
        self.assertEqual(json.loads(self.query("facts", pin))["physical_port"]["value"], "nic0")
        with sqlite3.connect(self.saved) as db:
            self.assertEqual(db.execute("delete from physical_port where owner='rt_server' "
                                        "and pin='uplink'").rowcount, 1)
        verify_physical_invariants(self.saved, check_seal=False)
        self.assertEqual(snapshot_tables(self.saved), baseline)
        self.assertEqual(self.query("report"), report)
        row, = json.loads(self.query("validate", code=1))
        self.assertEqual((row["source"], row["actual"], row["outcome"]), (pin, None, "violated"))
        with sqlite3.connect(self.saved) as db:
            self.assertGreater(db.execute("delete from authored_clause where rule='RT_PHYSICAL_PORT'").rowcount, 0)
        after = snapshot_tables(self.saved)
        self.assertEqual({k for k in baseline if after[k] != baseline[k]}, {"authored_clauses"})

    def test_saved_isolation_warnings_are_bound_to_the_authored_contract(self):
        project = self.prepare_project("tests/fixtures/verilog/warning-disclosures")
        self.build(project)
        command = [NATIVE, "validate", self.saved, "--format", "json"]
        report = json.loads(subprocess.check_output(command))
        self.assertEqual(report["summary"]["total"], 15)
        self.assertEqual(report["summary"]["failed_warnings"], 10)
        self.assertEqual(len(report["isolation_findings"]), 8)
        self.assertEqual(len(report["power_budgets"]), 1)
        with sqlite3.connect(self.saved) as db:
            changed = db.execute(
                "delete from authored_clause where rule='RT_CONTRACT_SEVERITY'"
            ).rowcount
            self.assertEqual(changed, 1)
        self.reseal(self.saved.parent)
        rejected = subprocess.run(command, capture_output=True, text=True)
        self.assertNotEqual(rejected.returncode, 0)
        self.assertIn("authored clause", rejected.stderr)

    def test_unbacked_authored_proof_fails_validation(self):
        self.build(self.prepare_project())
        with sqlite3.connect(self.saved) as db:
            db.execute("insert into authored_clause values(?,?,?,?,?,?)",
                       ("design", "fabric", "RT_PROVE_CABLE_FAILURES", "1", "[]", "constraints.tcl:1"))
        self.reseal(self.saved.parent)
        rejected = self.query("validate", code=1)
        self.assertIn("authored cable-failure requirements differ", rejected)
        self.assertIn('"outcome": "unknown"', rejected)

    def test_native_validation_replays_resealed_port_binding(self):
        project = self.prepare_project()
        archive = self.root / "network.graph"
        source = json.loads(subprocess.check_output(
            [NATIVE, "validate", project / "design.v", "--format", "json"]))
        subprocess.run([NATIVE, "build", project / "design.v", "-o", archive],
                       check=True, capture_output=True)
        shutil.rmtree(project)
        args = [NATIVE, "validate", archive, "--format", "json"]
        env = dict(os.environ, COMPUTWIN_YOSYS="/no-source/yosys")
        intact = subprocess.run(args, env=env, check=True, capture_output=True, text=True)
        report = json.loads(intact.stdout)
        self.assertEqual(report["format"], "computwin.validate-json/v1")
        self.assertEqual(report["authored_replay"]["verified_port_clauses"], 1)
        self.assertEqual(source["authored_replay"], report["authored_replay"])
        model = archive / "model.sqlite"
        with sqlite3.connect(model) as db:
            self.assertEqual(db.execute("delete from physical_port where owner='rt_server' "
                                        "and pin='uplink'").rowcount, 1)
        self.reseal(archive)
        rejected = subprocess.run(args, env=env, capture_output=True, text=True)
        self.assertNotEqual(rejected.returncode, 0)
        self.assertIn("[RT_PHYSICAL_PORT] design/hosts[0].server:uplink requires nic0, found no binding",
                      rejected.stderr)

    def test_native_validation_identifies_clauses_without_saved_replay(self):
        project = self.prepare_project("tests/fixtures/verilog/switch-tier-instances")
        source = json.loads(subprocess.check_output(
            [NATIVE, "validate", project / "design.v", "--format", "json"]))
        self.build(project)
        output = subprocess.check_output([NATIVE, "validate", self.saved, "--format", "json"])
        replay = json.loads(output)["authored_replay"]
        self.assertEqual(source["authored_replay"], replay)
        self.assertEqual(replay["verified_port_clauses"], 0)
        clauses = replay["unsupported_clauses"]
        self.assertEqual([(c["rule"], c["target"], c["expected"]) for c in clauses],
                         [("RT_SWITCH_TIER", "spine0", "spine"),
                          ("RT_SWITCH_TIER", "spine1", "spine")])
        self.assertTrue(all("constraints.tcl" in c["location"] for c in clauses))

    def test_authored_proof_requires_a_matching_saved_domain(self):
        self.build(self.prepare_project())
        with sqlite3.connect(self.saved) as db:
            db.execute("insert into authored_clause values(?,?,?,?,?,?)",
                       ("design", "missing", "RT_PROVE_CABLE_FAILURES", "1", "[]", "constraints.tcl:7"))
        self.reseal(self.saved.parent)
        for command in ("validate", "inspect"):
            with self.subTest(command=command):
                result = subprocess.run([NATIVE, command, self.saved], text=True, capture_output=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("authored cable-failure requirements differ", result.stderr)

    def test_detached_model_uses_its_seal_for_validation_and_inspection(self):
        self.build(self.prepare_project())
        (self.saved.parent / "trust/authority.json").unlink()
        validate = subprocess.check_output([NATIVE, "validate", self.saved, "--format", "json"])
        self.assertEqual(json.loads(validate)["authority"]["evidence_level"], "diagnostic_only")
        inspect = json.loads(subprocess.check_output([NATIVE, "inspect", self.saved]))
        self.assertEqual(inspect["format"], "computwin.model.v1")
        seal = json.loads((self.saved.parent / "trust/model.sqlite.json").read_bytes())
        self.assertEqual(inspect["model_id"], seal["model_id"])

    def power_project(self):
        project = self.root / "dual"
        subprocess.run([NATIVE, "init", project, "--template", "dual-rack-power"],
                       check=True, stdout=subprocess.PIPE)
        return project

    def test_either_feed_degrades_twelve_devices(self):
        self.build(self.power_project())
        for side, bit in (("a", 0), ("b", 1)):
            with self.subTest(side=side):
                text = self.query("simulate", "--fail-vertex", "feed_" + side)
                self.assertIn("Domain members that lost every member they depended on: 12", text)
                self.assertIn("No device is cut off: 12 device(s) lost redundancy and stay connected", text)
                self.assertEqual(text.count(f": lost ac{bit}; still has ac{1-bit}\n"), 12)
        text = self.query("simulate", "--fail-vertex", "racks[0]/rack/tor_a")
        self.assertIn("No device is cut off: 4 device(s) lost redundancy and stay connected", text)
        self.assertEqual(text.count(": lost nic0; still has nic1\n"), 4)

    def test_composed_feed_domains(self):
        self.build(self.power_project())
        # Express the same domains using the native declaration encoding used by
        # hierarchical designs. Each root claim is one empty placement chain.
        with sqlite3.connect(self.saved) as db:
            for key, encoded in db.execute("select key,value from physical_fact "
                                           "where collection='domain_decls'").fetchall():
                listed = json.loads(encoded)
                name = listed["key"].removeprefix("domain:")
                domain = {"name": name, "scope": None, "claims": [[]],
                          "own": listed["members"], "includes": []}
                db.execute("update physical_fact set key=?,value=? where collection='domain_decls' "
                           "and key=?", (name, json.dumps(domain), key))
        self.reseal(self.saved.parent)
        text = self.query("simulate", "--fail-vertex", "feed_b")
        self.assertIn("No device is cut off: 12 device(s) lost redundancy and stay connected", text)

    def test_last_declared_power_input(self):
        project = self.power_project()
        constraints = project / "constraints.tcl"
        marker = "        foreach tor {a b} {\n"
        source = constraints.read_text()
        self.assertEqual(source.count(marker), 1)
        constraints.write_text(source.replace(marker, marker +
            "            if {$r == 0 && $tor eq {a} && $bit == 1} continue\n"))
        self.build(project)
        text = self.query("simulate", "--fail-vertex", "feed_a")
        self.assertIn("1 device(s) cut off, 11 device(s) lost some redundancy", text)
        self.assertIn("racks[0]/rack/tor_a: ac0\n", text)
