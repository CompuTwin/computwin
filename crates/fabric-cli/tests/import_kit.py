"""Black-box regressions for the published provider contract and CLI."""
import json
import os
import platform
import re
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

CLI = Path(sys.argv.pop(1)).resolve()
KIT = Path(__file__).resolve().parents[3] / "examples/import-kit"


class InventoryKit(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.design = self.root / "editable"
        self.hosts = ["--from-inventory", KIT / "hosts.json"]
        self.plugin = ["--plugin", KIT / "computwin-probe-example"]
        self.cabling = ["--from-inventory", KIT / "cabling.json", "--identity-map",
                        KIT / "identity-map.json"]

    def invoke(self, args, failure=None):
        proc = subprocess.run([CLI, "import", *args], capture_output=True, text=True)
        if failure:
            self.assertNotEqual(proc.returncode, 0)
            self.assertIn(failure, proc.stderr)
        else:
            self.assertEqual(proc.returncode, 0, proc.stderr)
        return proc.stdout

    @unittest.skipUnless(sys.platform == "linux" or
                         (sys.platform == "darwin" and platform.machine() == "arm64"), "local host")
    def test_local_without_interpreter(self):
        with patch.dict(os.environ, PATH=str(self.root)):
            proc = subprocess.run([CLI, "import", "local"], cwd=self.root,
                                  capture_output=True, text=True)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            target = self.root / "my-computer"
            self.assertTrue((target / "design/host.json").is_file())
            self.assertIn("bottleneck", proc.stdout)
            self.assertIn("Benchmark before and after", proc.stdout)
            self.assertIn(b"host", subprocess.check_output(
                [CLI, "target", "brief", target / "host.graph"]))

    def test_only_explicit_provider_and_kubectl_need_an_external_program(self):
        kubectl = self.root / "kubectl"
        kubectl.write_text("""#!/bin/sh
case "$*" in
    "config current-context") echo lab ;;
    "--context lab --request-timeout=30s get namespace kube-system -o jsonpath={.metadata.uid}") echo lab-uid ;;
    "--context lab --request-timeout=30s get nodes --selector pool=example -o json")
        echo '{"items":[{"metadata":{"name":"worker","uid":"uid-1"}}]}' ;;
    *) exit 2 ;;
esac
""")
        kubectl.chmod(0o755)
        with patch.dict(os.environ, PATH=str(self.root)):
            cmd = ["kubernetes", "-l", "pool=example", "--design", self.design]
            review = json.loads(self.invoke(cmd))
            self.assertFalse(self.design.exists())
            self.assertEqual(review["new_objects"][0]["object"], "k8s-lab-uid:uid-1")
            self.invoke([*cmd, "--apply", review["preview"], "--select", "all"])
            self.assertFalse(json.loads(self.invoke(cmd))["new_objects"])
            self.assertEqual(self.links("nodes"), 0)
            with sqlite3.connect(self.root / "nodes/model.sqlite") as db:
                self.assertEqual(db.execute("SELECT value FROM observation WHERE name='name'").fetchall(),
                                 [('"worker"',)])
            plugin = self.root / "custom probe"
            plugin.write_text("""#!/bin/sh
test "$1" = '--team' && test "$2" = 'a b' || exit 3
echo '{"format":"computwin.inventory.v1","source":"example","hosts":[],"interfaces":[],"cables":[]}'
""")
            plugin.chmod(0o755)
            self.assertIn("valid computwin.inventory.v1", self.invoke(
                ["--plugin", plugin, "--check", "--", "--team", "a b"]))

    def test_local_does_not_overwrite_files(self):
        self.design.mkdir()
        saved = self.design / "source"
        saved.write_text("keep")
        self.invoke(["local", self.design], "already exists")
        self.assertEqual(self.files(), {"source": b"keep"})

    @unittest.skipUnless(sys.platform == "darwin" and platform.machine() == "arm64", "Apple silicon")
    def test_local_target_reopens_and_matches_cache_line(self):
        out = self.root / "dev box"
        self.invoke(["local", out])
        host = json.loads((out / "design/host.json").read_text())
        line = int(subprocess.check_output(["/usr/sbin/sysctl", "-n", "hw.cachelinesize"]))
        self.assertEqual(host["cachelinesize"], line)
        self.assertIn(b"host", subprocess.check_output([CLI, "target", "brief", out / "host.graph"]))
        for command in ("brief", "guide"):
            text = subprocess.check_output([CLI, "target", command, out / "host.graph"], text=True)
            self.assertIn("L1 data", text)
            self.assertIn(f"{line}-byte lines", text)
            for level in host["perflevels"]:
                if level.get("l1dcachesize"):
                    self.assertIn(f'{level["l1dcachesize"] // 1024} KiB', text)

    def review(self, source):
        return json.loads(self.invoke([*source, "--design", self.design]))

    def apply(self, source, select="all", token=None, failure=None):
        token = token or self.review(source)["preview"]
        return self.invoke([*source, "--design", self.design, "--apply", token, "--select", select],
                           failure)

    def files(self):
        return {p.name: p.read_bytes() for p in self.design.iterdir()}

    def links(self, name):
        graph = self.root / name
        result = subprocess.run([CLI, "build", self.design / "design.v", "-o", graph],
                                capture_output=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        inspection = json.loads(subprocess.check_output([CLI, "inspect", graph]))
        cables = inspection["inventory"]["cables"]
        # The only connection in this fixture is a two-strand patch cable.
        # Closed strands in the graph also verify its endpoints were wired.
        info = subprocess.check_output([CLI, "info", graph], text=True)
        edges = re.search(r"^  Edges: (\d+)$", info, re.MULTILINE)
        self.assertIsNotNone(edges, info)
        self.assertEqual(int(edges.group(1)), 2 * cables)
        return cables

    def test_kubernetes_label_group(self):
        # Match the actual kubectl command lines so dropping the selector fails the test.
        kubectl = self.root / "kubectl"
        kubectl.write_text("""#!/usr/bin/env python3
import json, sys
args = sys.argv[1:]
if args == ["config", "current-context"]:
    print("lab")
elif args[:3] == ["--context", "lab", "--request-timeout=30s"]:
    if args[3:] == ["get", "namespace", "kube-system", "-o", "jsonpath={.metadata.uid}"]:
        print("lab-uid")
    elif args[3:] == ["get", "nodefeatures.nfd.k8s-sigs.io", "--all-namespaces", "-o", "json"]:
        devices = [{"attributes": {"name": name, "speed": speed, "operstate": state}}
                   for name, speed, state in [("p0", "100000", "up"), ("p1", "10000", "up"),
                                              ("p2", "100000", "down")]]
        print(json.dumps({"items": [{"metadata": {"name": "worker", "namespace": "nfd",
              "labels": {"nfd.node.kubernetes.io/node-name": "node-1"}},
              "spec": {"features": {"instances": {"network.device": {"elements": devices}}}}}]}))
    elif args[3:] == ["get", "nodes", "--selector", "pool=example", "-o", "json"]:
        print(json.dumps({"items": [{"metadata": {"name": "node-" + str(i), "uid": "uid-" + str(i)}}
                                   for i in (3, 1, 4, 2)]}))
    else:
        sys.exit(2)
else:
    sys.exit(2)
""")
        kubectl.chmod(0o755)
        provider = KIT / "computwin-probe-kubernetes"
        config = self.root / "node selection.json"
        config.write_text(json.dumps({"selector": "pool=example", "expect_nodes": 4}))
        with patch.dict(os.environ, PATH=str(self.root) + os.pathsep + os.environ["PATH"]):
            source = ["--plugin", provider]
            self.invoke([*source, "--check"], "supply --selector")
            base = [*source, "--design", self.design]
            args = ["--", "--config", config]
            preview = json.loads(self.invoke([*base, *args]))
            by_selector = json.loads(self.invoke([*base, "--", "-l", "pool=example"]))
            self.assertEqual(preview, by_selector)
            builtin = ["kubernetes", "--selector", "pool=example", "--design", self.design]
            self.assertEqual(preview, json.loads(self.invoke(builtin)))
            self.assertFalse(self.design.exists())
            self.assertEqual({c["object"] for c in preview["new_objects"]},
                             {f"k8s-lab-uid:uid-{i}" for i in range(1, 5)})
            self.invoke([*base, "--apply", preview["preview"], "--select", "all", *args])
            self.assertEqual(self.links("k8s"), 0)
            with sqlite3.connect(self.root / "k8s/model.sqlite") as db:
                self.assertEqual(db.execute("SELECT count(*) FROM component_specification").fetchone()[0], 4)
            self.assertFalse(json.loads(self.invoke([*base, *args]))["new_objects"])
            observed = json.loads(subprocess.check_output(
                [provider, "--config", config, "--link-mbps", "100000", "--expect-nodes", "1"]))
            self.assertEqual([h["name"] for h in observed["hosts"]], ["node-1"])
            port, = observed["interfaces"]
            self.assertEqual((port["host"], port["name"], port["negotiated_bps"]),
                             ("uid-1", "p0", 100_000_000_000))
            self.assertNotIn("supported_bps", port)
            self.assertFalse(observed["cables"])
            before = self.files()
            self.invoke([*base, *args, "--expect-nodes", "5"], "matched 4 nodes")
            self.assertEqual(before, self.files())

    def test_worked_example(self):
        self.invoke([*self.plugin, "--check"])
        self.assertEqual(self.review(self.hosts), self.review(self.plugin))
        self.assertFalse(self.design.exists())
        self.apply(self.hosts)
        first = self.files()
        self.assertEqual(self.links("open"), 0)
        with sqlite3.connect(self.root / "open/model.sqlite") as db:
            specs = [json.loads(row[0]) for row in db.execute("SELECT value FROM component_specification")]
        self.assertEqual(len(specs), 2)
        for spec in specs:
            self.assertEqual(spec["kind"], "computer")
            self.assertEqual(spec["modes"][0]["rate_bps"], {"literal": 100000000000})
            self.assertIsNone(spec["terminals"][0]["connector"])
        self.design = self.root / "provider"
        self.apply(self.plugin)
        self.assertEqual(first, self.files())
        for gap in json.loads(first["import-record.json"])["gaps"].values():
            self.assertEqual(set(gap["unknown"]), {"negotiated_bps", "transceiver", "cable",
                                                   "far_end_port"})
        self.apply(self.cabling)
        self.assertEqual(self.links("connected"), 1)
        with sqlite3.connect(self.root / "connected/model.sqlite") as db:
            specs = [json.loads(row[0]) for row in db.execute("SELECT value FROM component_specification")]
        cable, = [part for part in specs if part["kind"] == "cable"]
        self.assertIn("unknown", cable["facts"]["length"]["value"])
        record = json.loads(self.files()["import-record.json"])
        self.assertEqual(record["gaps"]["wiring:patch1"]["unknown"], ["length_mm"])
        self.assertEqual(record["gaps"]["lab:host1-eth0"]["unknown"],
                         ["negotiated_bps", "transceiver"])
        for key in ("new_objects", "resolved_facts", "conflicts", "design_conflicts", "manual_edits"):
            self.assertFalse(self.review(self.cabling)[key])

    def test_selective_apply_staleness_and_manual_edits(self):
        review = self.review(self.hosts)
        host = next(c for c in review["new_objects"] if c["object"] == "lab:host2")
        self.apply(self.hosts, str(host["id"]))
        self.assertEqual(len(self.review(self.hosts)["new_objects"]), 3)
        self.apply(self.hosts, token=review["preview"], failure="stale preview")
        self.apply(self.hosts)
        token = self.review(self.cabling)["preview"]
        constraints = self.design / "constraints.tcl"
        constraints.write_text("# human placement notes\n")
        before = self.files()
        self.apply(self.cabling, token=token, failure="stale preview")
        self.assertEqual(before, self.files())
        self.apply(self.cabling)
        self.assertEqual(constraints.read_text(), "# human placement notes\n")

    def test_manual_overlap(self):
        self.apply(self.hosts)
        path = self.design / "design.v"
        path.write_text(path.read_text().replace("i_lab_3ahost1(", "renamed_host1("))
        self.assertIn("design.v", self.review(self.cabling)["design_conflicts"])
        before = self.files()
        self.apply(self.cabling, failure="manual design conflict")
        self.assertEqual(before, self.files())

    def test_unmapped_and_contradictory_observations(self):
        self.apply(self.hosts)
        ambiguous = self.review(self.cabling[:2])
        port = next(c for c in ambiguous["conflicts"] if c["object"] == "wiring:left")
        self.assertEqual(len(port["possible_matches"]), 2)
        doc = json.loads((KIT / "hosts.json").read_text())
        doc["interfaces"] = doc["interfaces"][:1]
        doc["interfaces"][0].update(supported_bps=[1000], provenance="later sample")
        file = self.root / "update.json"
        file.write_text(json.dumps(doc))
        source = ["--from-inventory", file]
        review = self.review(source)
        conflict, = review["conflicts"]
        self.assertEqual(conflict["accepted"], [100000000000])
        self.assertEqual(conflict["value"], [1000])
        self.assertNotEqual(conflict["evidence"]["provenance"],
                            conflict["accepted_evidence"][0]["provenance"])
        self.apply(source, str(conflict["id"]))
        record = json.loads(self.files()["import-record.json"])
        self.assertIn("lab:host2-eth0", record["objects"])
        self.assertEqual(record["objects"]["lab:host1-eth0"]["fields"]["supported_bps"], [1000])

    def test_partial_cable_and_port_mapping(self):
        self.apply(self.hosts)
        mapping = json.loads((KIT / "identity-map.json").read_text())
        mapping["wiring:left"], mapping["wiring:right"] = mapping["wiring:right"], mapping["wiring:left"]
        invalid = self.root / "wrong-owner.json"
        invalid.write_text(json.dumps(mapping))
        self.invoke([*self.cabling[:2], "--identity-map", invalid, "--design", self.design],
                    "different host")
        doc = json.loads((KIT / "cabling.json").read_text())
        del doc["cables"][0]["positions"]
        partial = self.root / "partial.json"
        partial.write_text(json.dumps(doc))
        self.apply(["--from-inventory", partial, *self.cabling[2:]])
        self.assertEqual(self.links("incomplete"), 0)
        record = json.loads(self.files()["import-record.json"])
        self.assertIn("positions", record["gaps"]["wiring:patch1"]["unknown"])
        self.apply(self.cabling[:2])  # the accepted aliases survive file replay
        self.assertEqual(self.links("enriched"), 1)

    def test_bad_provider_never_writes(self):
        self.apply(self.hosts)
        before = self.files()
        plugin = self.root / "computwin-probe-bad"
        for body, message in [('echo "{} {}"', "Extra data"),
                              ('echo trouble >&2; echo "{}"; exit 7', "trouble"),
                              ('echo \'{"format":1,"format":2}\'', "duplicate JSON key")]:
            plugin.write_text("#!/bin/sh\n" + body + "\n")
            plugin.chmod(0o755)
            self.invoke(["--plugin", plugin, "--design", self.design], message)
            self.assertEqual(before, self.files())


if __name__ == "__main__":
    unittest.main()
