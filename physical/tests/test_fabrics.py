"""Verify physical neighbors in the existing mesh, torus, and Clos Verilog."""

import json
import tempfile
import unittest
from pathlib import Path

from test_reference import DESIGNS, ROOT, Snapshot, compile_design


class Fabrics(unittest.TestCase):
    def test_mesh_router_stores_its_consecutive_wires_once(self):
        with tempfile.TemporaryDirectory() as tmp:
            saved = Path(tmp) / "mesh.graph"
            compile_design(DESIGNS / "mesh/design.json", saved)
            with Snapshot(saved) as model:
                router = "design/routers[0].router"
                pins = [model.terminal(f"{router}:p[{i}]")[3] for i in range(16)]
                self.assertEqual(pins, list(range(pins[0], pins[0] + 16)))
                runs = model.db.execute(
                    "select net,width from wire_run where owner=? and cell='' and pin='p'",
                    (model.definition(router),),
                ).fetchall()
                self.assertEqual(runs, [(pins[0], 16)])
                bindings = model.db.execute(
                    "select shape,net from wire_binding where owner=? and pin='p' order by cell",
                    (model.top,),
                ).fetchall()
                self.assertEqual(len(bindings), 6)
                self.assertEqual(len({shape for shape, _ in bindings}), 1)
                self.assertEqual(len({net for _, net in bindings}), 6)

    def test_vector_ranges_preserve_declared_indices(self):
        with tempfile.TemporaryDirectory() as tmp:
            project = Path(tmp)
            (project / "design.v").write_text("""
                (* blackbox, rt_spec="bank" *) module bank(inout [4:6] p); endmodule
                (* blackbox, rt_spec="cable" *) module cable(inout a,b); endmodule
                module design;
                    wire [9:7] x,y;
                    bank left(.p(x)); bank right(.p(y));
                    cable c(.a(x[9]),.b(y[7]));
                endmodule
            """)
            source = ROOT.parent / "tests/fixtures/verilog/direct"
            catalog = json.loads((source / "devices.json").read_text())
            bank, cable = catalog["components"]
            bank["id"], cable["id"] = "bank", "cable"
            # A switch bank may have unused ports. The fixture exercises bit ordering.
            bank["kind"] = "switch"
            bank["switch_tier"] = "leaf"
            interface = bank["interfaces"].pop("uplink")
            interface["required"] = False
            ids = ["p6", "p5", "p4"]
            bank["interfaces"]["p"] = interface
            interface["binding"]["terminals"] = ids
            bank["terminals"] = [
                {**bank["terminals"][0], "id": name, "logical_index": index}
                for index, name in enumerate(ids)
            ]
            (project / "devices.json").write_text(json.dumps(catalog))
            manifest = project / "design.json"
            manifest.write_bytes((source / "design.json").read_bytes())
            saved = project / "design.graph"
            compile_design(manifest, saved)
            with Snapshot(saved) as model:
                self.assertEqual(model.inspect("design/left:p[4]")["peers"], ["design/right:p[6]"])
                self.assertEqual(model.inspect("design/left:p[5]")["peers"], [])

    def test_fabrics(self):
        def router(index, port):
            return f"design/routers[{index}].router:p[{port}]"

        for design, links in (("mesh", 7), ("torus", 12), ("clos", 24)):
            with self.subTest(design=design), tempfile.TemporaryDirectory() as tmp:
                saved = Path(tmp) / "design.graph"
                compile_design(ROOT.parent / "examples/designs" / design / "design.json", saved)
                with Snapshot(saved) as model:
                    pending = [model.top]
                    cables = []
                    while pending:
                        placement = pending.pop()
                        pending.extend(model.children(placement))
                        if model.locate(placement)["kind"] == "connection":
                            cables.append(placement)
                    self.assertEqual(len(cables), links)
                    cable = model.facts(cables[0])
                    self.assertEqual(cable["medium"]["value"], "fiber")
                    lengths = sorted(model.facts(c)["length"]["value"]["value"] for c in cables)
                    expected = [2000] * 12 + [8000] * 12 if design == "clos" else [2000] * links
                    self.assertEqual(lengths, expected)
                    for cable in cables:
                        for pin in model.terminals(cable):
                            self.assertEqual(len(model.inspect(pin)["peers"]), 1)
                    if design == "clos":
                        pin = "design/pods[2].edges[1].edge:p[9]"
                        peers = ["design/pods[2].aggregators[1].aggregation:p[1]"]
                    else:
                        pin = router(2, 0)
                        peers = [router(0, 1)] if design == "torus" else []
                        self.assertEqual(model.inspect(router(0, 0))["peers"], [router(1, 1)])
                    self.assertEqual(model.inspect(pin)["peers"], peers)
                    facts = model.inspect(pin)["facts"]
                    self.assertEqual(facts["connector"]["value"], "LcDuplex")
                    self.assertEqual(facts["supported_bps"]["value"], [100_000_000_000])
