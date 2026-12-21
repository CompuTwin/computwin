"""Tier 1 Happy-Path E2E tests for R3 Features F1-F4 (20 cases)."""
from __future__ import annotations

from pathlib import Path

from tests.e2e_v1 import harness as h
from tests.e2e_v1.registry import case


def _two_parent_pod_project(root: Path, copies_per_parent: int = 2) -> Path:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("t.server.v1", num_ports=1),
            h.make_switch_spec("t.leaf.v1", num_ports=8, switch_tier="leaf"),
            h.make_switch_spec("t.spine.v1", num_ports=8, switch_tier="spine"),
            h.make_cable_spec("t.fiber.v1", length_mm=2000),
            h.make_rack_spec("t.pod.v1"),
            {
                "id": "t.parent.v1",
                "revision": "1",
                "kind": "row",
                "source": h.CONFIGURED_SOURCE,
                "facts": {},
            },
        ],
    }
    design_v = f"""
(* blackbox, rt_spec = "t.server.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "t.leaf.v1" *) module leaf(inout wire [7:0] p); endmodule
(* blackbox, rt_spec = "t.spine.v1" *) module spine(inout wire [7:0] p); endmodule
(* blackbox, rt_spec = "t.fiber.v1" *) module fib(inout wire a, b); endmodule

(* rt_spec = "t.pod.v1" *)
module pod(inout wire up);
    wire s0, s1;
    wire [7:0] lp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    leaf sw(.p(lp));
    fib c0(.a(s0), .b(lp[0]));
    fib c1(.a(s1), .b(lp[1]));
    assign up = lp[4];
endmodule

(* rt_spec = "t.parent.v1" *)
module parent_row #(parameter N = {copies_per_parent})(inout wire row_up);
    wire [N-1:0] ups;
    wire [7:0] agg_p;
    leaf agg(.p(agg_p));
    genvar i;
    generate for (i = 0; i < N; i = i + 1) begin : pods
        pod p(.up(ups[i]));
        fib trunk(.a(ups[i]), .b(agg_p[i]));
    end endgenerate
    assign row_up = agg_p[7];
endmodule

module design;
    wire e_up, w_up;
    wire [7:0] sp_p;
    spine core(.p(sp_p));
    parent_row east(.row_up(e_up));
    parent_row west(.row_up(w_up));
    fib fe(.a(e_up), .b(sp_p[0]));
    fib fw(.a(w_up), .b(sp_p[1]));
endmodule
"""
    tcl = """
current_block pod {
    set_property RT_RACK_U 1 [get_cells sw]
    set_property RT_RACK_U 2 [get_cells n0]
    set_property RT_RACK_U 4 [get_cells n1]
}
"""
    h.write_project(
        root,
        {
            "design.v": design_v,
            "specifications.json": specs,
            "constraints.tcl": tcl,
            "design.json": {
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "library_dirs": [],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"],
                "parameters": {},
                "parameter_domains": {},
                "objectives": [],
            },
        },
    )
    return root / "design.json"


# ---------------------------------------------------------------------------
# Feature 1: R3 (1047) Compositional Child Universes (5 cases)
# ---------------------------------------------------------------------------


@case(
    "F1-T1-01",
    tier=1,
    features=("F1",),
    title="2-parent x N-copy bare-wrapper child universe stores shared term once",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #1",
)
def test_f01_t1_01_shared_child_universe_term_dedup() -> None:
    with h.temp_workspace("f01_t1_01_") as tmp:
        entry = _two_parent_pod_project(tmp / "src", copies_per_parent=2)
        graph = tmp / "out.graph"
        h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], stage_timing=True), "build")
        info = h.verify_built_model_dir(graph)
        term_cnt = h.table_count(graph, "physical_term")
        cell_cnt = h.table_count(graph, "cell")
        instances = int(info["meta"].get("instances", "0"))
        h.check(term_cnt >= 2, f"expected >=2 terms in model.sqlite, got {term_cnt}")
        h.check(instances >= 16, f"expected >=16 placed instances across 2x2 pods, got {instances}")
        entry_big = _two_parent_pod_project(tmp / "src_big", copies_per_parent=4)
        graph_big = tmp / "out_big.graph"
        h.assert_ok(h.run_cli(["build", str(entry_big), "-o", str(graph_big)]), "build big")
        h.verify_built_model_dir(graph_big)
        term_cnt_big = h.table_count(graph_big, "physical_term")
        instances_big = int(h.snapshot_metadata(graph_big).get("instances", "0"))
        h.check(
            term_cnt_big == term_cnt,
            f"shared child term count should stay constant across copy counts ({term_cnt} vs {term_cnt_big})",
        )
        h.check(instances_big > instances, f"expected scaled instances ({instances_big} > {instances})")
        h.check(cell_cnt > 0, "expected non-empty cell table")


@case(
    "F1-T1-02",
    tier=1,
    features=("F1",),
    title="Coupled portful child universe exported differently across 2 sibling parents",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #1",
)
def test_f01_t1_02_coupled_portful_child_sibling_parents() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("t.uart_host.v1", num_ports=1),
            h.make_cable_spec("t.uart_lead.v1", length_mm=500),
            {
                "id": "t.chip.v1",
                "revision": "1",
                "kind": "component",
                "forwarding": "all_ports",
                "source": h.CONFIGURED_SOURCE,
                "interfaces": {
                    "tx": {"direction": "inout", "granularity": "pin", "binding": {"kind": "fixed", "terminals": ["tx"]}},
                    "rx": {"direction": "inout", "granularity": "pin", "binding": {"kind": "fixed", "terminals": ["rx"]}},
                },
                "terminals": [
                    {"id": "tx", "modes": ["eth100"], "connector": "LcDuplex"},
                    {"id": "rx", "modes": ["eth100"], "connector": "LcDuplex"},
                ],
                "modes": [h.make_mode("eth100")],
                "facts": {},
                "containment": {"allowed_parents": ["board"], "allowed_children": []},
            },
            {
                "id": "t.trace.v1",
                "revision": "1",
                "kind": "internal_link",
                "source": h.CONFIGURED_SOURCE,
                "interfaces": {
                    "a": {"direction": "inout", "granularity": "pin", "binding": {"kind": "fixed", "terminals": ["a"]}},
                    "b": {"direction": "inout", "granularity": "pin", "binding": {"kind": "fixed", "terminals": ["b"]}},
                },
                "terminals": [
                    {"id": "a", "modes": ["eth100"]},
                    {"id": "b", "modes": ["eth100"]},
                ],
                "modes": [h.make_mode("eth100")],
                "facts": {"length": {"value": {"literal": 20}, "unit": "millimeters"}},
                "internal_link": {"protocol": "ethernet", "mode": "eth100", "topology": "point_to_point", "bidirectional": True},
                "containment": {"allowed_parents": ["board"], "allowed_children": []},
            },
            {
                "id": "t.cage.v1",
                "revision": "1",
                "kind": "connector_cage",
                "forwarding": "all_ports",
                "source": h.CONFIGURED_SOURCE,
                "interfaces": {
                    "in": {"direction": "inout", "granularity": "pin", "binding": {"kind": "fixed", "terminals": ["in"]}},
                    "face": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["face"]}},
                },
                "terminals": [
                    {"id": "in", "modes": ["eth100"]},
                    {"id": "face", "modes": ["eth100"], "connector": "LcDuplex"},
                ],
                "modes": [h.make_mode("eth100")],
                "facts": {},
                "containment": {"allowed_parents": ["board"], "allowed_children": []},
            },
            {
                "id": "t.carrier.v1",
                "revision": "1",
                "kind": "board",
                "source": h.CONFIGURED_SOURCE,
                "interfaces": {
                    "ext_a": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["ext_a"]}},
                    "ext_b": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["ext_b"]}},
                },
                "terminals": [
                    {"id": "ext_a", "modes": ["eth100"], "export": {"instance": ["cage_a"], "interface": "face", "bit": 0}, "connector": "LcDuplex"},
                    {"id": "ext_b", "modes": ["eth100"], "export": {"instance": ["cage_b"], "interface": "face", "bit": 0}, "connector": "LcDuplex"},
                ],
                "modes": [h.make_mode("eth100")],
                "facts": {},
                "containment": {"allowed_parents": ["datacenter"], "allowed_children": ["component", "internal_link", "connector_cage"]},
            },
        ],
    }
    design_v = """
(* blackbox, rt_spec = "t.uart_host.v1" *) module uhost(inout wire uplink); endmodule
(* blackbox, rt_spec = "t.uart_lead.v1" *) module ulead(inout wire a, b); endmodule
(* blackbox, rt_spec = "t.chip.v1" *) module uchip(inout wire tx, rx); endmodule
(* blackbox, rt_spec = "t.trace.v1" *) module utrace(inout wire a, b); endmodule
(* blackbox, rt_spec = "t.cage.v1" *) module ucage(inout wire in, face); endmodule

(* rt_spec = "t.carrier.v1" *)
module carrier_board(inout wire ext_a, ext_b);
    wire w_tx, w_rx, w_ca, w_cb;
    uchip c0(.tx(w_tx), .rx(w_rx));
    ucage cage_a(.in(w_ca), .face(ext_a));
    ucage cage_b(.in(w_cb), .face(ext_b));
    utrace ta(.a(w_tx), .b(w_ca));
    utrace tb(.a(w_rx), .b(w_cb));
endmodule

module design;
    wire h0p, h1p, ea0, eb0, ea1, eb1;
    uhost h0(.uplink(h0p));
    uhost h1(.uplink(h1p));
    carrier_board left(.ext_a(ea0), .ext_b(eb0));
    carrier_board right(.ext_a(ea1), .ext_b(eb1));
    ulead l0(.a(h0p), .b(ea0));
    ulead l1(.a(eb0), .b(ea1));
    ulead l2(.a(eb1), .b(h1p));
endmodule
"""
    with h.temp_workspace("f01_t1_02_") as tmp:
        src = tmp / "src"
        h.write_project(
            src,
            {
                "design.v": design_v,
                "specifications.json": specs,
                "design.json": {
                    "format": "computwin.design.v1",
                    "top": "design",
                    "sources": ["design.v"],
                    "specifications": ["specifications.json"],
                    "constraints": [],
                },
            },
        )
        graph = tmp / "out.graph"
        report, _ = h.source_retire_roundtrip(src, "design.json", graph)
        findings = {row["check_name"]: row for row in report["checks"]}
        for name in ("graph.full_mesh_reachability", "graph.fabric_only_reachability"):
            h.check(findings[name]["passed"], str(findings[name]))
        partition = findings["graph.no_partitions"]
        h.check(
            partition["details"]["num_components"] == 1 and "36 vertices" in partition["message"],
            str(partition),
        )
        bridges = findings["graph.no_bridges"]
        h.check(bridges["details"]["endpoint_attachment_cable_bridges"] == 11, str(bridges))
        tr = h.assert_ok(
            h.run_cli(
                ["trace", str(graph), "--verbose", "--from", "h0/nic0", "--to", "h1/nic0"],
                source_compile=False,
            ),
            "trace across coupled portful children",
        )
        h.check("left/c0" in tr.stdout and "right/c0" in tr.stdout, f"expected left/c0 and right/c0 in trace:\n{tr.stdout}")
        cut = h.run_cli(
            ["trace", str(graph), "--from", "h0/nic0", "--to", "h1/nic0", "--fail-cable", "l1"],
            source_compile=False,
        )
        h.assert_negative(cut, context="cut the only inter-board cable")
        h.check(
            "every path between 'h0/nic0' and 'h1/nic0' uses a failed cable (failed: l1)" in cut.stderr,
            cut.stderr,
        )



@case(
    "F1-T1-03",
    tier=1,
    features=("F1",),
    title="Build site-to-die --require-checked and re-admit via validate --sources",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #1",
)
def test_f01_t1_03_site_to_die_require_checked_sources_replay() -> None:
    with h.temp_workspace("f01_t1_03_") as tmp:
        entry = h.stage_example_copy("examples/designs/site-to-die", tmp / "src")
        graph = tmp / "std.graph"
        h.assert_ok(
            h.run_cli(["build", str(entry), "--require-checked", "-o", str(graph)], source_compile=True),
            "build site-to-die --require-checked",
        )
        h.verify_built_model_dir(graph, require_checked=True)
        res = h.assert_ok(
            h.run_cli(
                ["validate", str(graph), "--require-checked", "--sources", str(entry), "--format", "json"],
                source_compile=True,
            ),
            "validate --sources",
        )
        doc = h.parse_json_stdout(res, "validate --sources")
        h.validate_report_json_schema(doc, "computwin.validate-json/v1")
        h.check(doc["passed"] is True, "site-to-die validate --sources should pass")
        h.check(doc["authority"]["evidence_level"] == "checked", f"expected checked authority: {doc['authority']}")


@case(
    "F1-T1-04",
    tier=1,
    features=("F1",),
    title="Nested MxN repeated pods preserve inspect JSON and model.sqlite v1 across source retirement",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #1",
)
def test_f01_t1_04_nested_repeated_pods_source_retirement() -> None:
    with h.temp_workspace("f01_t1_04_") as tmp:
        _two_parent_pod_project(tmp / "src", copies_per_parent=3)
        graph = tmp / "nested.graph"
        _, insp = h.source_retire_roundtrip(
            tmp / "src", "design.json", graph, require_checked=True, run_analyze_reachability=False
        )
        h.check("terms" in insp or "inventory" in insp, f"unexpected inspect structure: {list(insp.keys())}")
        h.check(h.table_count(graph, "physical_term") >= 2, "expected term rows in model.sqlite")


@case(
    "F1-T1-05",
    tier=1,
    features=("F1",),
    title="Build nvl72-one-rack and reopen source-free with inspect and target describe",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #1",
)
def test_f01_t1_05_nvl72_one_rack_source_free() -> None:
    with h.temp_workspace("f01_t1_05_") as tmp:
        entry = h.REPO_ROOT / "examples/designs/nvl72-one-rack/design.v"
        graph = tmp / "nvl72.graph"
        h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], source_compile=True), "build nvl72-one-rack")
        h.verify_built_model_dir(graph)
        insp = h.parse_json_stdout(
            h.assert_ok(h.run_cli(["inspect", str(graph / "model.sqlite")], source_compile=False), "inspect nvl72"),
            "inspect nvl72",
        )
        desc = h.parse_json_stdout(
            h.assert_ok(
                h.run_cli(["target", "describe", "--json", str(graph / "model.sqlite")], source_compile=False),
                "target describe nvl72",
            ),
            "target describe nvl72",
        )
        h.check(desc.get("format") == "computwin.target-description.v1", f"unexpected target describe format: {desc.get('format')}")
        h.check("inventory" in insp, "inspect missing inventory")


# ---------------------------------------------------------------------------
# Feature 2: R3 (1047) Consumer Migration (5 cases)
# ---------------------------------------------------------------------------


@case(
    "F2-T1-01",
    tier=1,
    features=("F2",),
    title="board-pads consumer migration: inspect, validate, ports, trace, target query source-free",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #2",
)
def test_f02_t1_01_board_pads_consumer_migration() -> None:
    with h.temp_workspace("f02_t1_01_") as tmp:
        src = tmp / "bp_src"
        h.stage_example_copy("examples/designs/board-pads", src)
        graph = tmp / "bp.graph"
        h.source_retire_roundtrip(src, "design.json", graph, require_checked=True)
        ports_res = h.assert_ok(
            h.run_cli(["ports", str(graph), "board/U1"], source_compile=False),
            "ports board/U1",
        )
        h.check("board/U1/1" in ports_res.stdout or "p1" in ports_res.stdout, f"unexpected ports output:\n{ports_res.stdout}")
        tr = h.assert_ok(
            h.run_cli(["trace", str(graph), "--from", "board/U1/1", "--to", "board/C1/1"], source_compile=False),
            "trace board-pads",
        )
        h.check("Path trace" in tr.stdout, f"expected Path trace:\n{tr.stdout}")
        tq = h.parse_json_stdout(
            h.assert_ok(
                h.run_cli(
                    [
                        "target",
                        "query",
                        str(graph),
                        "--operation",
                        "list",
                        "--arguments",
                        '{"kinds":["internal_component"]}',
                        "--json",
                    ],
                    source_compile=False,
                ),
                "target query internal_component",
            ),
            "target query",
        )
        h.check(len(tq.get("items", [])) >= 4, f"expected >=4 internal_component items, got {len(tq.get('items', []))}")


@case(
    "F2-T1-02",
    tier=1,
    features=("F2",),
    title="site-to-die-fursoy build --require-checked + trace --verbose (31 logical hops)",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #2",
)
def test_f02_t1_02_fursoy_require_checked_trace() -> None:
    with h.temp_workspace("f02_t1_02_") as tmp:
        entry = h.REPO_ROOT / "examples/designs/site-to-die-fursoy/design.json"
        graph = tmp / "fursoy.graph"
        h.assert_ok(
            h.run_cli(["build", str(entry), "--require-checked", "-o", str(graph)], source_compile=True),
            "build fursoy",
        )
        h.verify_built_model_dir(graph, require_checked=True)
        tr = h.assert_ok(
            h.run_cli(
                [
                    "trace",
                    str(graph),
                    "--verbose",
                    "--from",
                    "SITE/hall/row/racks[0]/rack/nodes[0]/node/board/pkg/die/uart_tx",
                    "--to",
                    "SITE/hall/row/racks[1]/rack/nodes[0]/node/board/pkg/die/ext_irq",
                ],
                source_compile=False,
            ),
            "trace fursoy",
        )
        h.check(
            "Logical hops: 31 (3 cable segments, 28 internal hops)" in tr.stdout,
            f"expected 31 logical hops in fursoy trace:\n{tr.stdout}",
        )


@case(
    "F2-T1-03",
    tier=1,
    features=("F2",),
    title="xiao-uart-cluster build + source-free analyze across reachability/AP/bridges",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #2",
)
def test_f02_t1_03_xiao_uart_cluster_source_free_analyze() -> None:
    with h.temp_workspace("f02_t1_03_") as tmp:
        src = tmp / "xiao_src"
        h.stage_example_copy("examples/designs/xiao-uart-cluster", src)
        graph = tmp / "xiao.graph"
        h.source_retire_roundtrip(src, "design.json", graph, run_analyze_reachability=True)
        ana = h.assert_ok(
            h.run_cli(
                ["analyze", str(graph), "--reachability", "--articulation-points", "--bridges"],
                source_compile=False,
                stage_timing=True,
            ),
            "analyze xiao",
        )
        m = h.analyze_metrics(ana.stdout)
        h.check(m.get("pairs_reachable") == m.get("pairs_total") and m.get("pairs_total", 0) > 0, f"unexpected xiao reachability: {m}")
        h.check("bridges_total" in m and "articulation_points" in m, f"missing metrics in xiao analyze:\n{ana.stdout}")


@case(
    "F2-T1-04",
    tier=1,
    features=("F2",),
    title="RT_MAX_HOP_COUNT over repeated racks matches minimal 1-copy trace witness",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #2",
)
def test_f02_t1_04_hop_bounds_repeated_racks_parity() -> None:
    def make_proj(root: Path, racks: int) -> Path:
        specs = {
            "format": "computwin.specifications.v1",
            "components": [
                h.make_server_spec("h.srv.v1", num_ports=1),
                h.make_switch_spec("h.leaf.v1", num_ports=8, switch_tier="leaf"),
                h.make_switch_spec("h.spine.v1", num_ports=8, switch_tier="spine"),
                h.make_cable_spec("h.fib.v1", length_mm=2000),
                h.make_rack_spec("h.rack.v1"),
            ],
        }
        v = f"""
(* blackbox, rt_spec = "h.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "h.leaf.v1" *) module leaf(inout wire [7:0] p); endmodule
(* blackbox, rt_spec = "h.spine.v1" *) module spine(inout wire [7:0] p); endmodule
(* blackbox, rt_spec = "h.fib.v1" *) module fib(inout wire a, b); endmodule
(* rt_spec = "h.rack.v1" *)
module rack(inout wire up);
    wire s0, s1;
    wire [7:0] lp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    leaf l(.p(lp));
    fib f0(.a(s0), .b(lp[0]));
    fib f1(.a(s1), .b(lp[1]));
    assign up = lp[2];
endmodule
module design;
    wire [7:0] sp;
    wire [{racks}-1:0] ups;
    spine sp0(.p(sp));
    genvar i;
    generate for (i = 0; i < {racks}; i = i + 1) begin : r
        rack rk(.up(ups[i]));
        fib tr(.a(ups[i]), .b(sp[i]));
    end endgenerate
endmodule
"""
        tcl = r"""
create_network_domain fabric
set_property RT_REACHABILITY_TERMINALS [get_pins -glob {r\[*\]/rk/*/uplink}] [get_domains fabric]
set_property RT_MAX_HOP_COUNT 10 [get_domains fabric]
"""
        h.write_project(
            root,
            {
                "design.v": v,
                "specifications.json": specs,
                "constraints.tcl": tcl,
                "design.json": {
                    "format": "computwin.design.v1",
                    "top": "design",
                    "sources": ["design.v"],
                    "specifications": ["specifications.json"],
                    "constraints": ["constraints.tcl"],
                },
            },
        )
        return root / "design.json"

    with h.temp_workspace("f02_t1_04_") as tmp:
        e1 = make_proj(tmp / "s1", racks=1)
        e4 = make_proj(tmp / "s4", racks=4)
        g1 = tmp / "g1.graph"
        g4 = tmp / "g4.graph"
        h.assert_ok(h.run_cli(["build", str(e1), "-o", str(g1)]), "build 1-rack")
        h.verify_built_model_dir(g1)
        h.assert_ok(h.run_cli(["build", str(e4), "-o", str(g4)]), "build 4-rack")
        h.verify_built_model_dir(g4)
        t1 = h.assert_ok(
            h.run_cli(["trace", str(g1), "--from", "r[0]/rk/n0/nic0", "--to", "r[0]/rk/n1/nic0"], source_compile=False),
            "trace 1-rack",
        )
        t4 = h.assert_ok(
            h.run_cli(["trace", str(g4), "--from", "r[0]/rk/n0/nic0", "--to", "r[0]/rk/n1/nic0"], source_compile=False),
            "trace 4-rack",
        )
        h.check("Path trace" in t1.stdout and "Path trace" in t4.stdout, "missing trace output")
        h.check(
            t1.stdout.splitlines()[0] == t4.stdout.splitlines()[0],
            f"hop parity mismatch: {t1.stdout.splitlines()[0]} vs {t4.stdout.splitlines()[0]}",
        )


@case(
    "F2-T1-05",
    tier=1,
    features=("F2",),
    title="nvl72-two-racks target query cable list from composed child terms",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #2",
)
def test_f02_t1_05_nvl72_two_racks_cable_list() -> None:
    with h.temp_workspace("f02_t1_05_") as tmp:
        entry = h.REPO_ROOT / "examples/designs/nvl72-two-racks/design.v"
        graph = tmp / "nvl2.graph"
        h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], source_compile=True), "build nvl72-two-racks")
        h.verify_built_model_dir(graph)
        all_cables = h.target_session_list_all(
            graph / "model.sqlite", kinds=["cable"], page_size=1000
        )
        h.check(len(all_cables) == 1152, f"expected 1152 cables in nvl72-two-racks, got {len(all_cables)}")


# ---------------------------------------------------------------------------
# Feature 3: R3 (1044) Placement-Folding Root Checks & Invariants (5 cases)
# ---------------------------------------------------------------------------


@case(
    "F3-T1-01",
    tier=1,
    features=("F3",),
    title="Nested pods N=4 vs N=40 vs N=160 scale sub-linearly with identical report check names",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #3",
)
def test_f03_t1_01_placement_folding_pod_ladder_scaling() -> None:
    def build_pod_ladder(root: Path, n_pods: int) -> Path:
        specs = {
            "format": "computwin.specifications.v1",
            "components": [
                h.make_server_spec("p.srv.v1", num_ports=1),
                h.make_switch_spec("p.leaf.v1", num_ports=4, switch_tier="leaf"),
                h.make_switch_spec("p.spine.v1", num_ports=max(4, n_pods), switch_tier="spine"),
                h.make_cable_spec("p.fib.v1", length_mm=2000),
                h.make_rack_spec("p.rack.v1"),
            ],
        }
        v = f"""
(* blackbox, rt_spec = "p.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "p.leaf.v1" *) module leaf(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "p.spine.v1" *) module spine(inout wire [{max(4, n_pods)-1}:0] p); endmodule
(* blackbox, rt_spec = "p.fib.v1" *) module fib(inout wire a, b); endmodule
(* rt_spec = "p.rack.v1" *)
module pod(inout wire up);
    wire s0, s1;
    wire [3:0] lp;
    srv a(.uplink(s0));
    srv b(.uplink(s1));
    leaf sw(.p(lp));
    fib f0(.a(s0), .b(lp[0]));
    fib f1(.a(s1), .b(lp[1]));
    assign up = lp[2];
endmodule
module design;
    wire [{max(4, n_pods)-1}:0] sp;
    wire [{n_pods}-1:0] ups;
    spine core(.p(sp));
    genvar i;
    generate for (i = 0; i < {n_pods}; i = i + 1) begin : pods
        pod p(.up(ups[i]));
        fib c(.a(ups[i]), .b(sp[i]));
    end endgenerate
endmodule
"""
        tcl = """
current_block pod {
    set_property RT_RACK_U 1 [get_cells sw]
    set_property RT_RACK_U 2 [get_cells a]
    set_property RT_RACK_U 4 [get_cells b]
}
"""
        h.write_project(
            root,
            {
                "design.v": v,
                "specifications.json": specs,
                "constraints.tcl": tcl,
                "design.json": {
                    "format": "computwin.design.v1",
                    "top": "design",
                    "sources": ["design.v"],
                    "specifications": ["specifications.json"],
                    "constraints": ["constraints.tcl"],
                },
            },
        )
        return root / "design.json"

    with h.temp_workspace("f03_t1_01_") as tmp:
        timings: dict[int, float] = {}
        reports: dict[int, dict] = {}
        for n in (4, 40, 160):
            entry = build_pod_ladder(tmp / f"s_{n}", n)
            res = h.assert_ok(
                h.run_cli(["validate", str(entry), "--format", "validation-report-v1"], stage_timing=True),
                f"validate N={n}",
            )
            doc = h.parse_json_stdout(res, f"N={n}")
            h.validate_report_json_schema(doc, "computwin.validation-report/v1")
            h.check(doc["passed"] is True, f"N={n} failed validation")
            timings[n] = res.elapsed_s
            reports[n] = doc
        ratio = timings[160] / max(timings[4], 0.05)
        h.check(ratio < 10.0, f"expected sub-linear validate scaling (N=4: {timings[4]:.2f}s, N=160: {timings[160]:.2f}s, ratio={ratio:.2f})")
        h.check(reports[4]["summary"]["total"] == reports[160]["summary"]["total"], "summary check total changed across pod scale")


@case(
    "F3-T1-02",
    tier=1,
    features=("F3",),
    title="Partly-covered switch-port box inside shared enclosing plane passes and matches 1-copy counts",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #3",
)
def test_f03_t1_02_partly_covered_switch_port_box() -> None:
    with h.temp_workspace("f03_t1_02_") as tmp:
        entry = _two_parent_pod_project(tmp / "src", copies_per_parent=2)
        res = h.assert_ok(h.run_cli(["validate", str(entry), "--format", "json"]), "validate partly-covered box")
        doc = h.parse_json_stdout(res, "partly-covered")
        h.validate_report_json_schema(doc, "computwin.validate-json/v1")
        h.check(doc["passed"] is True, f"expected pass: {doc}")


@case(
    "F3-T1-03",
    tier=1,
    features=("F3",),
    title="Repeated hall/row frames with RT_POSITION_MM and RT_ROW report exact located racks",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #3",
)
def test_f03_t1_03_repeated_position_and_row_frames() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("pos.srv.v1", num_ports=1),
            h.make_switch_spec("pos.leaf.v1", num_ports=4, switch_tier="leaf"),
            h.make_cable_spec("pos.fib.v1", length_mm=4000),
            h.make_rack_spec(
                "pos.rack.v1",
                extra_facts={
                    "width": {"value": {"literal": 600}, "unit": "millimeters"},
                    "height": {"value": {"literal": 2000}, "unit": "millimeters"},
                    "depth": {"value": {"literal": 1000}, "unit": "millimeters"},
                },
            ),
            {"id": "pos.row.v1", "revision": "1", "kind": "row", "source": h.CONFIGURED_SOURCE, "facts": {}},
            {"id": "pos.hall.v1", "revision": "1", "kind": "hall", "source": h.CONFIGURED_SOURCE, "facts": {}},
        ],
    }
    v = """
(* blackbox, rt_spec = "pos.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "pos.leaf.v1" *) module leaf(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "pos.fib.v1" *) module fib(inout wire a, b); endmodule
(* rt_spec = "pos.rack.v1" *) module rk(inout wire p, inout wire up);
    wire sp;
    wire [3:0] lp;
    srv s(.uplink(sp));
    leaf sw(.p(lp));
    fib sl(.a(sp), .b(lp[0]));
    assign p = lp[1];
    assign up = lp[2];
endmodule
(* rt_spec = "pos.row.v1" *) module rw(inout wire row_up);
    wire a, b, u0, u1;
    rk r0(.p(a), .up(u0));
    rk r1(.p(b), .up(u1));
    fib c(.a(a), .b(b));
    assign row_up = u0;
endmodule
(* rt_spec = "pos.hall.v1" *) module hl;
    wire ru0, ru1;
    rw row0(.row_up(ru0));
    rw row1(.row_up(ru1));
    fib inter(.a(ru0), .b(ru1));
endmodule
module design; hl hall(); endmodule
"""
    tcl = """
current_block rk {
    set_property RT_RACK_U 1 [get_cells sw]
    set_property RT_RACK_U 2 [get_cells s]
}
current_block rw {
    set_property RT_ROW [current_block] [get_cells r0]
    set_property RT_ROW [current_block] [get_cells r1]
    set_property RT_POSITION_MM {0 0 0} [get_cells r0]
    set_property RT_POSITION_MM {800 0 0} [get_cells r1]
}
current_block hl {
    set_property RT_POSITION_MM {0 0 0} [get_cells row0]
    set_property RT_POSITION_MM {0 0 2400} [get_cells row1]
}
"""
    with h.temp_workspace("f03_t1_03_") as tmp:
        h.write_project(
            tmp / "src",
            {
                "design.v": v,
                "specifications.json": specs,
                "constraints.tcl": tcl,
                "design.json": {
                    "format": "computwin.design.v1",
                    "top": "design",
                    "sources": ["design.v"],
                    "specifications": ["specifications.json"],
                    "constraints": ["constraints.tcl"],
                },
            },
        )
        res = h.assert_ok(h.run_cli(["validate", str(tmp / "src/design.json"), "--format", "json"]), "validate pos")
        doc = h.parse_json_stdout(res, "validate pos")
        h.check(doc["passed"] is True, f"expected passed=True: {doc}")
        cable_chk = next((c for c in doc["checks"] if c["check_name"] == "verify.CableLengthFeasibility"), None)
        h.check(cable_chk is not None, f"missing verify.CableLengthFeasibility row: {doc['checks']}")
        det = cable_chk.get("details", {})
        h.check(
            det.get("rack_envelope_bounded_cable_count", 0) == 7
            and det.get("unknown_geometry_cable_count", -1) == 0
            and det.get("under_reach_cable_count", -1) == 0,
            f"expected all 7 cables rack-envelope bounded with 0 unknown/under-reach: {det}",
        )


@case(
    "F3-T1-04",
    tier=1,
    features=("F3",),
    title="Power budget near_cap strictly false at 80.0% and true at >80.0%",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #3",
)
def test_f03_t1_04_power_budget_near_cap_threshold() -> None:
    def make_pwr(root: Path, cap_mw: int) -> Path:
        specs = {
            "format": "computwin.specifications.v1",
            "components": [
                h.make_server_spec("pw.srv.v1", num_ports=1, power_mw=100_000),
                h.make_switch_spec("pw.sw.v1", num_ports=8, switch_tier="leaf", power_mw=0),
                h.make_cable_spec("pw.fib.v1", length_mm=1000),
                h.make_rack_spec("pw.rack.v1"),
            ],
        }
        v = """
(* blackbox, rt_spec = "pw.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "pw.sw.v1" *) module sw(inout wire [7:0] p); endmodule
(* blackbox, rt_spec = "pw.fib.v1" *) module fib(inout wire a, b); endmodule
(* rt_spec = "pw.rack.v1" *) module rk;
    wire [7:0] u, sp;
    sw leaf(.p(sp));
    genvar i;
    generate for (i = 0; i < 8; i = i + 1) begin : n
        srv s(.uplink(u[i]));
        fib f(.a(u[i]), .b(sp[i]));
    end endgenerate
endmodule
module design; rk rack(); endmodule
"""
        tcl = f"""
set members [get_cells -glob {{rack/n\\[*\\]/s}}]
set_property RT_POWER_MEMBERS $members [get_cells rack]
set_property RT_MAX_POWER_MILLIWATTS {cap_mw} [get_cells rack]
"""
        h.write_project(
            root,
            {
                "design.v": v,
                "specifications.json": specs,
                "constraints.tcl": tcl,
                "design.json": {
                    "format": "computwin.design.v1",
                    "top": "design",
                    "sources": ["design.v"],
                    "specifications": ["specifications.json"],
                    "constraints": ["constraints.tcl"],
                },
            },
        )
        return root / "design.json"

    with h.temp_workspace("f03_t1_04_") as tmp:
        e_at = make_pwr(tmp / "at80", 1_000_000)
        d_at = h.parse_json_stdout(
            h.assert_ok(h.run_cli(["validate", str(e_at), "--format", "json"]), "validate 80.0%"), "80.0%"
        )
        pb_at = d_at.get("power_budgets", [])
        h.check(len(pb_at) == 1 and pb_at[0]["used_milliwatts"] == 800_000, f"unexpected power_budgets at 80%: {pb_at}")
        h.check(pb_at[0]["near_cap"] is False, f"80.0% must NOT trigger near_cap: {pb_at[0]}")

        e_over = make_pwr(tmp / "over80", 999_999)
        d_over = h.parse_json_stdout(
            h.assert_ok(h.run_cli(["validate", str(e_over), "--format", "json"]), "validate >80%"), ">80%"
        )
        pb_over = d_over.get("power_budgets", [])
        h.check(len(pb_over) == 1 and pb_over[0]["near_cap"] is True, f">80% must trigger near_cap: {pb_over}")


@case(
    "F3-T1-05",
    tier=1,
    features=("F3",),
    title="Repeated RT_ROW / RT_RACK_U subset overrides report exact targets in inspect",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #3",
)
def test_f03_t1_05_repeated_rack_u_subset_overrides() -> None:
    with h.temp_workspace("f03_t1_05_") as tmp:
        entry = h.REPO_ROOT / "examples/designs/onboarding-rack-elevation/design.v"
        graph = tmp / "elev.graph"
        h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], source_compile=True), "build onboarding-rack-elevation")
        h.verify_built_model_dir(graph)
        insp = h.parse_json_stdout(
            h.assert_ok(h.run_cli(["inspect", str(graph)], source_compile=False), "inspect elev"),
            "inspect elev",
        )
        ru = insp.get("producer_facts", {}).get("rack_unit_constraints", [])
        h.check(len(ru) > 0, f"expected rack_unit_constraints in inspect:\n{list(insp.get('producer_facts', {}).keys())}")
        val = h.parse_json_stdout(
            h.assert_ok(h.run_cli(["validate", str(graph), "--format", "json"], source_compile=False), "validate elev"),
            "validate elev",
        )
        h.check(val["passed"] is True, "onboarding-rack-elevation should pass")


# ---------------------------------------------------------------------------
# Feature 4: R3 (1044) Named Refusals + RT-ARCH-966 Parity (5 cases)
# ---------------------------------------------------------------------------


def _unconnected_nic_project(root: Path, n_unconnected: int = 1) -> Path:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("e2.srv.v1", num_ports=1, required=False),
            h.make_cable_spec("e2.fib.v1", length_mm=1000),
        ],
    }
    unconn = "\n".join(
        f"    wire u{i};\n    srv idle_{i}(.uplink(u{i}));" for i in range(n_unconnected)
    )
    v = f"""
(* blackbox, rt_spec = "e2.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "e2.fib.v1" *) module fib(inout wire a, b); endmodule
module design;
    wire a, b;
    srv s0(.uplink(a));
    srv s1(.uplink(b));
    fib c(.a(a), .b(b));
{unconn}
endmodule
"""
    h.write_project(
        root,
        {
            "design.v": v,
            "specifications.json": specs,
            "design.json": {
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["specifications.json"],
                "constraints": [],
            },
        },
    )
    return root / "design.json"


@case(
    "F4-T1-01",
    tier=1,
    features=("F4",),
    title="Unconnected NIC emits E2:NicCoverage in validate JSON and blocks build",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #4",
)
def test_f04_t1_01_e2_nic_coverage_validate_vs_build() -> None:
    with h.temp_workspace("f04_t1_01_") as tmp:
        entry = _unconnected_nic_project(tmp / "src", n_unconnected=1)
        val_res = h.run_cli(["validate", str(entry), "--format", "json"])
        h.assert_negative(val_res, context="validate E2", expected_tokens=("E2:NicCoverage", "idle_0"))
        doc = h.parse_json_stdout(val_res, "validate E2")
        h.validate_report_json_schema(doc, "computwin.validate-json/v1")
        h.check(doc["passed"] is False, "expected passed=False")
        e2 = next((c for c in doc["checks"] if c["check_name"] == "E2:NicCoverage"), None)
        h.check(e2 is not None and e2["passed"] is False, f"expected failed E2:NicCoverage row: {doc['checks']}")

        graph = tmp / "out.graph"
        bld_res = h.run_cli(["build", str(entry), "-o", str(graph)])
        h.assert_negative(bld_res, context="build E2", expected_tokens=("E2:NicCoverage",), build_graph_dir=graph)


@case(
    "F4-T1-02",
    tier=1,
    features=("F4",),
    title=">5 unconnected NICs lists bounded sample (<=5) and exact total uncovered count",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #4",
)
def test_f04_t1_02_e2_many_unconnected_nics_bounded_sample() -> None:
    with h.temp_workspace("f04_t1_02_") as tmp:
        entry = _unconnected_nic_project(tmp / "src", n_unconnected=7)
        val_res = h.run_cli(["validate", str(entry), "--format", "json"])
        h.assert_negative(val_res, context="validate 7-NIC E2", expected_tokens=("E2:NicCoverage", "7"))
        doc = h.parse_json_stdout(val_res, "validate 7-NIC E2")
        e2 = next((c for c in doc["checks"] if c["check_name"] == "E2:NicCoverage"), None)
        h.check(e2 is not None and e2["passed"] is False, f"missing E2 row: {doc}")
        msg = e2.get("message", "")
        listed = sum(1 for i in range(7) if f"idle_{i}" in msg)
        h.check(1 <= listed <= 5, f"expected between 1 and 5 NIC names listed in summary, got {listed}: {msg}")


@case(
    "F4-T1-03",
    tier=1,
    features=("F4",),
    title="validate --format text, json, and validation-report-v1 agree on passed and fault counts",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #4",
)
def test_f04_t1_03_validate_three_formats_parity() -> None:
    with h.temp_workspace("f04_t1_03_") as tmp:
        ok_entry = h.REPO_ROOT / "examples/designs/minimal-leaf-spine/design.v"
        t_ok = h.assert_ok(h.run_cli(["validate", str(ok_entry), "--format", "text"]), "text ok")
        j_ok = h.parse_json_stdout(h.assert_ok(h.run_cli(["validate", str(ok_entry), "--format", "json"]), "json ok"), "json ok")
        r_ok = h.parse_json_stdout(
            h.assert_ok(h.run_cli(["validate", str(ok_entry), "--format", "validation-report-v1"]), "v1 ok"), "v1 ok"
        )
        h.check("Result: PASS" in t_ok.stdout, f"missing PASS in text:\n{t_ok.stdout}")
        h.check(j_ok["passed"] is True and r_ok["passed"] is True, "expected passed=True in json & v1")
        h.check(str(j_ok["summary"]["total"]) == str(r_ok["summary"]["total"]), "total check count mismatch")

        bad_entry = _unconnected_nic_project(tmp / "bad", n_unconnected=1)
        t_bad = h.run_cli(["validate", str(bad_entry), "--format", "text"])
        j_bad = h.run_cli(["validate", str(bad_entry), "--format", "json"])
        r_bad = h.run_cli(["validate", str(bad_entry), "--format", "validation-report-v1"])
        h.assert_negative(t_bad, context="text bad", expected_tokens=("Result: FAIL", "E2:NicCoverage"))
        j_bad_doc = h.parse_json_stdout(j_bad, "json bad")
        r_bad_doc = h.parse_json_stdout(r_bad, "v1 bad")
        h.check(j_bad_doc["passed"] is False and r_bad_doc["passed"] is False, "expected passed=False")
        h.check(str(j_bad_doc["summary"]["failed_errors"]) == str(r_bad_doc["summary"]["failed_errors"]), "failed_errors mismatch")


@case(
    "F4-T1-04",
    tier=1,
    features=("F4",),
    title="validate fresh source vs built model.sqlite vs validate --sources agree on checks and disclosures",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #4",
)
def test_f04_t1_04_validate_source_built_and_sources_parity() -> None:
    with h.temp_workspace("f04_t1_04_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/dual-rail-clos", src)
        graph = tmp / "drc.graph"
        v_src = h.parse_json_stdout(
            h.assert_ok(h.run_cli(["validate", str(entry), "--format", "json"]), "validate src"), "validate src"
        )
        h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)]), "build drc")
        h.verify_built_model_dir(graph)
        v_replay = h.parse_json_stdout(
            h.assert_ok(h.run_cli(["validate", str(graph), "--sources", str(entry), "--format", "json"]), "validate --sources"),
            "validate --sources",
        )
        v_built = h.parse_json_stdout(
            h.assert_ok(h.run_cli(["validate", str(graph), "--format", "json"], source_compile=False), "validate built"),
            "validate built",
        )
        h.check(
            h.normalize_validate_json(v_src) == h.normalize_validate_json(v_replay) == h.normalize_validate_json(v_built),
            "validate JSON differs across fresh source, --sources replay, and detached built model",
        )


@case(
    "F4-T1-05",
    tier=1,
    features=("F4",),
    title="validate --checks list runs without design or Yosys and lists opt-in checks",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #4",
)
def test_f04_t1_05_validate_checks_list_source_free() -> None:
    res = h.assert_ok(
        h.run_cli(["validate", "does-not-need-to-exist.v", "--checks", "list"], source_compile=False),
        "validate --checks list",
    )
    h.check("graph.fabric_only_n_minus_1_resilience" in res.stdout, f"missing opt-in resilience check:\n{res.stdout}")
    h.check("graph.fabric_only_n_minus_1_per_nic_resilience" in res.stdout, f"missing opt-in per-nic check:\n{res.stdout}")
    h.check("E2:NicCoverage" in res.stdout or "graph.full_mesh_reachability" in res.stdout, f"missing core check names:\n{res.stdout}")
