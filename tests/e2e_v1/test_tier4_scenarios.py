"""Tier 4 Realistic Multi-Feature Application Scenario E2E tests (15 cases: T4-01..T4-15)."""
from __future__ import annotations

import json
from pathlib import Path
import shutil
import sqlite3
import stat
import sys

from tests.e2e_v1 import harness as h
from tests.e2e_v1.registry import case


def _python3_bin() -> str:
    return shutil.which("python3") or sys.executable


@case("T4-01", tier=4, features=("F1", "F2", "F3", "F5", "F6", "F7"), title="Scenario: AI Clos cluster synthesis with power budget, oversubscription, and source retirement", requirement="ORIGINAL_REQUEST §R2,§R3")
def test_t4_01_ai_clos_cluster_synthesis_and_power() -> None:
    m100 = h.make_mode("eth100", "ethernet", 100_000_000_000, 1)
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("ai.srv.v1", num_ports=1, modes=["eth100"], mode_defs=[m100], power_mw=350_000),
            h.make_switch_spec("ai.leaf_lo.v1", num_ports=4, switch_tier="leaf", modes=["eth100"], mode_defs=[m100], power_mw=150_000),
            h.make_switch_spec("ai.leaf_hi.v1", num_ports=4, switch_tier="leaf", modes=["eth100"], mode_defs=[m100], power_mw=900_000),
            h.make_switch_spec("ai.spine.v1", num_ports=4, switch_tier="spine", modes=["eth100"], mode_defs=[m100], power_mw=200_000),
            h.make_cable_spec("ai.cab.v1", length_mm=1500, modes=["eth100"], mode_defs=[m100]),
            h.make_rack_spec("ai.rack.v1", width_mm=600, height_mm=2000, depth_mm=1000),
        ],
    }
    v = """
(* blackbox, rt_spec = "ai.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "ai.leaf_lo.v1" *) module leaf_sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "ai.spine.v1" *) module spine_sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "ai.cab.v1" *) module cab(inout wire a, b); endmodule
(* rt_spec = "ai.rack.v1" *)
module ai_rack(inout wire [1:0] up);
    wire s0, s1;
    wire [3:0] lp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    leaf_sw lf(.p(lp));
    cab d0(.a(s0), .b(lp[0]));
    cab d1(.a(s1), .b(lp[1]));
    assign up = lp[3:2];
endmodule
module design;
    wire [1:0] u0, u1;
    wire [3:0] sp_p;
    ai_rack rk0(.up(u0));
    ai_rack rk1(.up(u1));
    spine_sw sp(.p(sp_p));
    cab l0(.a(u0[0]), .b(sp_p[0]));
    cab l1(.a(u0[1]), .b(sp_p[1]));
    cab r0(.a(u1[0]), .b(sp_p[2]));
    cab r1(.a(u1[1]), .b(sp_p[3]));
endmodule
"""
    tcl = """
set_property RT_POSITION_MM {0 0 0} [get_cells rk0]
set_property RT_POSITION_MM {1000 0 0} [get_cells rk1]
set_property RT_ALLOWED_DEVICES {ai.leaf_lo.v1 ai.leaf_hi.v1} [get_cells rk0/lf]
set_property RT_PREFERRED_DEVICE {ai.leaf_lo.v1 ai.leaf_hi.v1} [get_cells rk0/lf]
set_property RT_ALLOWED_DEVICES {ai.leaf_lo.v1 ai.leaf_hi.v1} [get_cells rk1/lf]
set_property RT_PREFERRED_DEVICE {ai.leaf_lo.v1 ai.leaf_hi.v1} [get_cells rk1/lf]
set_property RT_POWER_MEMBERS [concat [get_cells rk0/n0] [get_cells rk0/n1] [get_cells rk0/lf]] [get_cells rk0]
set_property RT_MAX_POWER_MILLIWATTS 950000 [get_cells rk0]
set_property RT_POWER_MEMBERS [concat [get_cells rk1/n0] [get_cells rk1/n1] [get_cells rk1/lf]] [get_cells rk1]
set_property RT_MAX_POWER_MILLIWATTS 950000 [get_cells rk1]
"""
    with h.temp_workspace("t4_01_") as tmp:
        src = tmp / "src"
        h.write_project(
            src,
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
                    "objectives": ["RT_PREFERRED_DEVICE"],
                },
            },
        )
        graph = tmp / "ai.graph"
        val_json, insp = h.source_retire_roundtrip(src, "design.json", graph, require_checked=True, run_analyze_reachability=True)
        h.check(val_json["passed"] is True, f"T4-01 failed validate: {val_json}")
        h.check("ai.leaf_lo.v1" in json.dumps(insp), "expected low-power leaf selected under 950W rack cap")


@case("T4-02", tier=4, features=("F2", "F3", "F8", "F10"), title="Scenario: dual-rail-clos isolated AI fabric full lifecycle", requirement="ORIGINAL_REQUEST §R1,§R2,§R3")
def test_t4_02_dual_rail_clos_full_lifecycle() -> None:
    with h.temp_workspace("t4_02_") as tmp:
        src = tmp / "src"
        h.stage_example_copy("examples/designs/dual-rail-clos", src, "design.json")
        graph = tmp / "drc.graph"
        val_json, _ = h.source_retire_roundtrip(src, "design.json", graph, require_checked=True, run_analyze_reachability=True)
        h.check(val_json["passed"] is True, f"dual-rail-clos failed: {val_json}")
        vf = h.assert_ok(
            h.run_cli(["analyze", str(graph), "--reachability", "--routing", "valley-free"], source_compile=False, stage_timing=True),
            "valley-free",
            forbid_flat=True,
            forbid_query_fallback=True,
        )
        m = h.analyze_metrics(vf.stdout)
        h.check(m.get("pairs_total", 0) > 0 and m.get("pairs_reachable") == m.get("pairs_total"), f"dual-rail valley-free: {m}")


@case("T4-03", tier=4, features=("F2", "F6", "F7", "F8"), title="Scenario: lane-shuffle-800g multimode optical fabric with polarity and loss budgets", requirement="ORIGINAL_REQUEST §R2,§R3")
def test_t4_03_lane_shuffle_800g_optical_scenario() -> None:
    with h.temp_workspace("t4_03_") as tmp:
        src = tmp / "src"
        h.stage_example_copy("examples/designs/lane-shuffle-800g", src, "design.json")
        graph = tmp / "ls800.graph"
        val_json, insp = h.source_retire_roundtrip(src, "design.json", graph, require_checked=True, run_analyze_reachability=True)
        h.check(val_json["passed"] is True, f"lane-shuffle-800g failed: {val_json}")
        h.check(len(insp.get("optical_budgets", [])) > 0 or "optical" in json.dumps(insp).lower(), "expected optical budget evidence")


@case("T4-04", tier=4, features=("F2", "F3", "F6", "F10", "F16"), title="Scenario: rack-to-chip power, target queries, and valley-free verification", requirement="ORIGINAL_REQUEST §R1,§R2,§R3,§R4")
def test_t4_04_rack_to_chip_full_scenario() -> None:
    with h.temp_workspace("t4_04_") as tmp:
        src = tmp / "src"
        h.stage_example_copy("examples/designs/rack-to-chip", src, "design.json")
        graph = tmp / "r2c.graph"
        val_json, _ = h.source_retire_roundtrip(src, "design.json", graph, require_checked=True, run_analyze_reachability=True)
        chk = {c["check_name"] for c in val_json["checks"]}
        h.check({"graph.full_mesh_reachability", "graph.fabric_only_reachability", "verify.RackPlacementCoverage"}.issubset(chk), f"missing expected checks on rack-to-chip: {chk}")
        vf = h.assert_ok(
            h.run_cli(["analyze", str(graph), "--reachability", "--routing", "valley-free"], source_compile=False, stage_timing=True),
            "r2c valley-free",
            forbid_flat=True,
            forbid_query_fallback=True,
        )
        m = h.analyze_metrics(vf.stdout)
        h.check(m.get("pairs_total", 0) > 0 and m.get("pairs_reachable") == m.get("pairs_total"), f"r2c valley-free: {m}")
        devs = h.target_session_list_all(graph / "model.sqlite", kinds=("device",), page_size=50)
        h.check(len(devs) > 0, "expected target devices")


@case("T4-05", tier=4, features=("F2", "F3", "F8", "F9"), title="Scenario: oriented-frames 3D placement & latency spread build lifecycle", requirement="ORIGINAL_REQUEST §R2,§R3")
def test_t4_05_oriented_frames_3d_scenario() -> None:
    with h.temp_workspace("t4_05_") as tmp:
        src = tmp / "src"
        h.stage_example_copy("examples/designs/oriented-frames", src, "design.json")
        graph = tmp / "of.graph"
        val_json, _ = h.source_retire_roundtrip(src, "design.json", graph, require_checked=True)
        h.check(val_json["passed"] is True, f"oriented-frames validate failed: {val_json}")


@case("T4-06", tier=4, features=("F3", "F5", "F6", "F7", "F16"), title="Scenario: ranked-route-stock & ranked-rack-pool candidate synthesis and retirement", requirement="ORIGINAL_REQUEST §R2,§R3,§R4")
def test_t4_06_ranked_route_and_rack_pool_scenario() -> None:
    with h.temp_workspace("t4_06_") as tmp:
        for rel in ("tests/fixtures/verilog/ranked-route-stock", "tests/fixtures/verilog/ranked-rack-pool"):
            name = Path(rel).name
            src = tmp / f"src_{name}"
            entry = h.stage_example_copy(rel, src, "design.json")
            graph = tmp / f"{name}.graph"
            h.assert_ok(h.run_cli(["build", "--require-checked", str(entry), "-o", str(graph)], source_compile=True), f"build {name}")
            h.verify_built_model_dir(graph, require_checked=True)
            shutil.rmtree(src)
            insp = h.parse_json_stdout(h.assert_ok(h.run_cli(["inspect", str(graph)], source_compile=False), f"inspect {name}"), f"inspect {name}")
            h.check(bool(insp.get("producer_facts", {}).get("resolution")), f"missing resolution facts in {name}")


@case("T4-07", tier=4, features=("F1", "F5", "F7"), title="Scenario: 16-pod hierarchical cell-membership bandwidth + synthesis (M2)", requirement="ORIGINAL_REQUEST §R2,§R3")
def test_t4_07_hierarchical_cell_bandwidth_and_synthesis() -> None:
    m100 = h.make_mode("eth100", "ethernet", 100_000_000_000, 1)
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("t47.srv.v1", num_ports=1, modes=["eth100"], mode_defs=[m100]),
            h.make_switch_spec("t47.sw.v1", num_ports=4, switch_tier="leaf", modes=["eth100"], mode_defs=[m100]),
            h.make_switch_spec("t47.sp.v1", num_ports=16, switch_tier="spine", modes=["eth100"], mode_defs=[m100]),
            h.make_cable_spec("t47.cab.v1", length_mm=1500, modes=["eth100"], mode_defs=[m100]),
        ],
    }
    v = """
(* blackbox, rt_spec = "t47.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "t47.sw.v1" *) module sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "t47.sp.v1" *) module sp(inout wire [15:0] p); endmodule
(* blackbox, rt_spec = "t47.cab.v1" *) module cab(inout wire a, b); endmodule
module hp(inout wire [1:0] links);
    wire s0, s1;
    srv a(.uplink(s0));
    srv b(.uplink(s1));
    assign links = {s1, s0};
endmodule
module pod_fabric(inout wire [1:0] up);
    wire [1:0] hl;
    wire [3:0] sp;
    hp h0(.links(hl));
    sw leaf(.p(sp));
    cab f0(.a(hl[0]), .b(sp[0]));
    cab f1(.a(hl[1]), .b(sp[1]));
    assign up = sp[3:2];
endmodule
module boundary(inout wire [1:0] up);
    pod_fabric fabric(.up(up));
endmodule
module hall(inout wire [1:0] out_u);
    boundary b0(.up(out_u));
endmodule
module design;
    wire [15:0] sp_p;
    sp spine(.p(sp_p));
    genvar i;
    generate for (i = 0; i < 8; i = i + 1) begin : halls
        wire [1:0] u;
        hall h(.out_u(u));
        cab c0(.a(u[0]), .b(sp_p[2*i]));
        cab c1(.a(u[1]), .b(sp_p[2*i + 1]));
    end endgenerate
endmodule
"""
    tcl = """
current_block hall {
    set_property RT_BANDWIDTH_DOWNLINK_CELLS [get_cells b0/fabric/h0] [get_cells b0]
    set_property RT_BANDWIDTH_UPLINK_CELLS [get_cells b0/fabric] [get_cells b0]
    set_property RT_MAX_OVERSUBSCRIPTION {1 1} [get_cells b0]
}
"""
    with h.temp_workspace("t4_07_") as tmp:
        src = tmp / "src"
        h.write_project(src, {"design.v": v, "specifications.json": specs, "constraints.tcl": tcl, "design.json": {"format": "computwin.design.v1", "top": "design", "sources": ["design.v"], "specifications": ["specifications.json"], "constraints": ["constraints.tcl"]}})
        graph = tmp / "t47.graph"
        h.source_retire_roundtrip(src, "design.json", graph, run_analyze_reachability=True)


@case("T4-08", tier=4, features=("F8", "F10"), title="Scenario: multi-pod exterior switch group + outage simulation impact", requirement="ORIGINAL_REQUEST §R1,§R2")
def test_t4_08_exterior_switch_outage_simulation() -> None:
    with h.temp_workspace("t4_08_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/fat-tree-k4", src, "design.json")
        graph = tmp / "ft.graph"
        h.assert_ok(h.run_cli(["build", "--require-checked", str(entry), "-o", str(graph)], source_compile=True), "build fat-tree-k4")
        h.verify_built_model_dir(graph, require_checked=True)
        shutil.rmtree(src)
        devs = h.target_session_list_all(graph / "model.sqlite", kinds=["device"], page_size=200)
        sw = next(((d.get("entity") or {}).get("path") or d.get("path") for d in devs if "leaf" in json.dumps(d) or "edge" in json.dumps(d) or "pod" in json.dumps(d)), None)
        h.check(sw is not None, f"expected switch device in fat-tree-k4: {devs[:3]}")
        sim = h.assert_ok(h.run_cli(["simulate", str(graph), "--fail-vertex", str(sw)], source_compile=False), f"simulate {sw}")
        h.check("Failing vertex" in sim.stdout and "Result:" in sim.stdout, f"unexpected simulate output:\n{sim.stdout}")


@case("T4-09", tier=4, features=("F1", "F2", "F6", "F14", "F15", "F16"), title="Scenario: full site-to-die vertical validation, trace, power budget, DoD 6 cases & PSU failure sim", requirement="ORIGINAL_REQUEST §R2,§R3,§R4")
def test_t4_09_site_to_die_end_to_end_scenario() -> None:
    cases_doc = json.loads((h.REPO_ROOT / "examples/designs/site-to-die/cases.json").read_text())
    pending = [c["id"] for c in cases_doc.get("cases", []) if c.get("status") != "pass"]
    h.check(not pending, f"site-to-die/cases.json has pending entries: {pending}")
    with h.temp_workspace("t4_09_") as tmp:
        src = tmp / "src"
        h.stage_example_copy("examples/designs/site-to-die", src, "design.json")
        graph = tmp / "s2d.graph"
        val_json, _ = h.source_retire_roundtrip(src, "design.json", graph, require_checked=True)
        h.check(val_json["passed"] is True, "site-to-die validate failed")
        tr = h.assert_ok(h.run_cli(["trace", str(graph), "--from", "SITE/hall/row/racks[0]/rack/nodes[0]/node/board/pkg/die/tx", "--to", "SITE/hall/row/racks[1]/rack/nodes[0]/node/board/pkg/die/rx"], source_compile=False), "trace")
        h.check("Path trace" in tr.stdout and "length=25 mm" in tr.stdout, f"unexpected trace:\n{tr.stdout}")
        sim = h.assert_ok(h.run_cli(["simulate", str(graph), "--fail-vertex", "SITE/hall/row/racks[0]/rack/nodes[0]/node/board/buck"], source_compile=False), "sim buck")
        h.check("1 device(s) cut off" in sim.stdout and "die" in sim.stdout, f"unexpected sim output:\n{sim.stdout}")


@case("T4-10", tier=4, features=("F2", "F4", "F6", "F16"), title="Scenario: site-to-die-fursoy vendor pin table, connector mating, and 31-hop trace", requirement="ORIGINAL_REQUEST §R2,§R3,§R4")
def test_t4_10_site_to_die_fursoy_end_to_end_scenario() -> None:
    with h.temp_workspace("t4_10_") as tmp:
        src = tmp / "src"
        h.stage_example_copy("examples/designs/site-to-die-fursoy", src, "design.json")
        graph = tmp / "fs.graph"
        val_json, _ = h.source_retire_roundtrip(src, "design.json", graph, require_checked=True)
        h.check(val_json["passed"] is True, "fursoy validate failed")
        tr = h.assert_ok(
            h.run_cli(["trace", str(graph), "--verbose", "--from", "SITE/hall/row/racks[0]/rack/nodes[0]/node/board/pkg/die/uart_tx", "--to", "SITE/hall/row/racks[1]/rack/nodes[0]/node/board/pkg/die/ext_irq"], source_compile=False),
            "fursoy trace",
        )
        h.check("Logical hops: 31" in tr.stdout and "length=6 m" in tr.stdout, f"unexpected fursoy trace:\n{tr.stdout}")


@case("T4-11", tier=4, features=("F1", "F9", "F10"), title="Scenario: multi-pod optic latency & shared-interface composition across spanning fabric domain", requirement="ORIGINAL_REQUEST §R1,§R2,§R3")
def test_t4_11_compositional_pods_optic_latency() -> None:
    m_sw = h.make_mode("eth100", "ethernet", 100_000_000_000, 1, forwarding_latency={"value": {"literal": 200_000}, "unit": "picoseconds"})
    m_opt = h.make_mode("eth100", "ethernet", 100_000_000_000, 1, optic_latency={"value": {"literal": 100_000}, "unit": "picoseconds"})
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("t411.srv.v1", num_ports=1, modes=["eth100"], mode_defs=[m_opt]),
            h.make_switch_spec("t411.sw.v1", num_ports=4, modes=["eth100"], mode_defs=[m_sw]),
            h.make_cable_spec("t411.cab.v1", length_mm=1000, modes=["eth100"], mode_defs=[m_opt], extra_cable={"propagation_delay": {"value": {"literal": 5000}, "unit": "picoseconds_per_meter"}}),
        ],
    }
    v = """
(* blackbox, rt_spec = "t411.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "t411.sw.v1" *) module sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "t411.cab.v1" *) module cab(inout wire a, b); endmodule
module pod(inout wire [1:0] ext);
    wire s0, s1;
    wire [3:0] lp;
    srv a(.uplink(s0));
    srv b(.uplink(s1));
    sw leaf(.p(lp));
    cab ca(.a(s0), .b(lp[0]));
    cab cb(.a(s1), .b(lp[1]));
    assign ext = lp[3:2];
endmodule
module design;
    wire [1:0] e0, e1;
    pod p0(.ext(e0));
    pod p1(.ext(e1));
    cab b0(.a(e0[0]), .b(e1[0]));
    cab b1(.a(e0[1]), .b(e1[1]));
endmodule
"""
    tcl = """
create_network_domain fabric_d
set_property RT_REACHABILITY_TERMINALS [concat [get_pins p0/a/uplink] [get_pins p0/b/uplink] [get_pins p1/a/uplink] [get_pins p1/b/uplink]] [get_domains fabric_d]
set_property RT_MAX_LATENCY_PS 800000 [get_domains fabric_d]
"""
    with h.temp_workspace("t4_11_") as tmp:
        src = tmp / "src"
        h.write_project(src, {"design.v": v, "specifications.json": specs, "constraints.tcl": tcl, "design.json": {"format": "computwin.design.v1", "top": "design", "sources": ["design.v"], "specifications": ["specifications.json"], "constraints": ["constraints.tcl"]}})
        graph = tmp / "t411.graph"
        h.source_retire_roundtrip(src, "design.json", graph, run_analyze_reachability=True)


@case("T4-12", tier=4, features=("F3", "F10", "F11", "F12", "F13"), title="Scenario: reduced hyperscale-200mw & hyperscale-2gw compositional analyze + zero flat fallback", requirement="ORIGINAL_REQUEST §R1,§R3,§R4")
def test_t4_12_reduced_hyperscale_compositional_scenario() -> None:
    with h.temp_workspace("t4_12_") as tmp:
        # 1. Reduced hyperscale-200mw
        src200 = tmp / "src200"
        e200 = h.stage_example_copy("examples/designs/hyperscale-200mw", src200, "design.json")
        doc200 = json.loads(e200.read_text())
        doc200["parameters"] = {"ROWS": 2, "RACKS": 2, "LEAF_RACKS": 2, "UPLINKS": 2, "SPINES": 4}
        doc200["resource_budgets"] = {"elaboration_seconds": 120, "constraint_seconds": 120, "constraint_commands": 200_000, "resolution_seconds": 120}
        e200.write_text(json.dumps(doc200, indent=2) + "\n")
        g200 = tmp / "200mw.graph"
        h.assert_ok(h.run_cli(["build", str(e200), "-o", str(g200)], source_compile=True, stage_timing=True), "build reduced 200mw")
        h.verify_built_model_dir(g200)
        shutil.rmtree(src200)
        ana200 = h.assert_ok(
            h.run_cli(["analyze", str(g200), "--reachability", "--routing", "any"], source_compile=False, stage_timing=True, measure_rss=True),
            "analyze 200mw",
            forbid_flat=True,
            forbid_query_fallback=True,
        )
        m200 = h.analyze_metrics(ana200.stdout)
        # Two planes, each with 2 rows x 2 racks x 8 computers.
        h.check(
            (m200.get("pairs_reachable"), m200.get("pairs_total"), m200.get("longest_hops")) == (992, 992, 16),
            f"200mw reachability: {m200}",
        )
        h.check(
            "between DC/HALL/rows[0]/row/racks[0]/unit/computers[0]/unit/nic0 and "
            "DC/HALL/rows[1]/row/racks[0]/unit/computers[0]/unit/nic0" in ana200.stdout,
            "200mw first diameter witness changed",
        )

        # 2. Reduced hyperscale-2gw
        src2g = tmp / "src2g"
        h.copy_example("tests/fixtures/verilog/hyperscale-2gw", src2g)
        e2g = src2g / "design.json"
        doc2g = json.loads(e2g.read_text())
        doc2g["parameters"] = {"HALLS": 2, "FLOORS": 2, "SPINE_HALLS": 2, "ROWS_PER_HALL": 2, "RACKS_PER_ROW": 2, "FLOOR_SCOPE": 0, "SPINE_FACES": 128}
        doc2g["resource_budgets"] = {"constraint_seconds": 180, "constraint_commands": 5_000_000, "constraint_memory_bytes": 4 * 1024 * 1024 * 1024}
        e2g.write_text(json.dumps(doc2g, indent=2) + "\n")
        g2g = tmp / "2gw.graph"
        h.assert_ok(h.run_cli(["build", str(e2g), "-o", str(g2g)], source_compile=True, stage_timing=True, timeout=240), "build reduced 2gw")
        h.verify_built_model_dir(g2g)
        shutil.rmtree(src2g)
        ana2g = h.assert_ok(
            h.run_cli(["analyze", str(g2g), "--reachability", "--routing", "any"], source_compile=False, stage_timing=True, measure_rss=True),
            "analyze 2gw",
            forbid_flat=True,
            forbid_query_fallback=True,
        )
        m2g = h.analyze_metrics(ana2g.stdout)
        h.check(m2g.get("pairs_total", 0) > 0 and m2g.get("pairs_reachable") == m2g.get("pairs_total"), f"2gw reachability: {m2g}")


@case("T4-13", tier=4, features=("F2", "F6", "F16", "F17"), title="Scenario: Specctra PCB DSN -> job -> lint -> external mock router run -> report SHA verification", requirement="ORIGINAL_REQUEST §R4")
def test_t4_13_pcb_routing_harness_end_to_end() -> None:
    dsn_txt = (h.REPO_ROOT / "tests/fixtures/route/small.dsn").read_text().replace(
        "(via \"Via[0-2]_600:300_um\")",
        "(via \"Via[0-2]_600:300_um\")\n    (rule (width 200) (clearance 150))",
    )
    ses_body = """(session test.ses
  (base_design test.dsn)
  (routes
    (resolution um 1)
    (network_out
      (net SIG (wire (path F.Cu 200  1500 -1000  5000 -1000  5000 -1500)(type protect)))
      (net GND (wire (path F.Cu 200  500 -1000  500 -8000  8000 -8000)(type protect)))
    )
  )
)
"""
    mock_java = f"""#!/usr/bin/env python3
import sys
from pathlib import Path
args = sys.argv[1:]
if "-version" in args or "--version" in args:
    print('openjdk version "21.0.1"', file=sys.stderr)
    sys.exit(0)
out_ses = Path(args[args.index("-do") + 1])
print("Freerouting version 2.0.0-mock")
out_ses.write_text({ses_body!r})
sys.exit(0)
"""
    with h.temp_workspace("t4_13_") as tmp:
        dsn = tmp / "small.dsn"
        dsn.write_text(dsn_txt)
        jar = tmp / "freerouting-mock.jar"
        jar.write_bytes(b"PK\x05\x06" + b"\x00" * 18)
        java_bin = tmp / "mock_java"
        java_bin.write_text(mock_java)
        java_bin.chmod(java_bin.stat().st_mode | stat.S_IXUSR)

        job_p = tmp / "job.json"
        lint_p = tmp / "lint.json"
        out_dir = tmp / "route_out"
        h.assert_ok(h.run_cli(["route", "job", str(dsn), "--budget", "SIG=10mm", "--budget", "GND=20mm", "-o", str(job_p)], source_compile=False), "route job")
        h.assert_ok(h.run_cli(["route", "lint", str(dsn), "-o", str(lint_p)], source_compile=False), "route lint")
        h.assert_ok(h.run_cli(["route", "run", str(job_p), str(dsn), "--freerouting-jar", str(jar), "--java", str(java_bin), "-o", str(out_dir)], source_compile=False), "route run")
        rep = json.loads((out_dir / "report.json").read_text())
        h.check((rep.get("outcome") or {}).get("outcome") == "passed", f"expected passed route harness: {rep}")
        h.check(bool(rep["attempts"][0]["provenance"]["input"]["sha256"]), "missing input sha256 provenance")


@case("T4-14", tier=4, features=("F2", "F3", "F14", "F15", "F16", "F17"), title="Scenario: live multi-client target session, riscv-hall guide, Node bindings, and workload scheduler", requirement="ORIGINAL_REQUEST §R3,§R4,§Acceptance")
def test_t4_14_multiclient_ecosystem_scenario() -> None:
    py_src = str(h.REPO_ROOT / "python/computwin_topology/src")
    py = _python3_bin()
    for cmd, ctx in (
        (["npm", "run", "test:contracts"], "npm contracts"),
        ([py, str(h.REPO_ROOT / "deploy/diag/test_budget_scheduler.py")], "budget scheduler"),
        (["node", str(h.REPO_ROOT / "tests/workloads/riscv_life/test_viewer.mjs")], "riscv_life viewer"),
    ):
        r = h.run_subprocess(cmd, extra_env={"COMPUTWIN_BIN": str(h.resolve_computwin_bin())})
        h.check(r.returncode == 0, f"{ctx} failed ({r.returncode}):\n{r.combined}")

    with h.temp_workspace("t4_14_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/rack-to-chip", src, "design.json")
        graph = tmp / "r2c.graph"
        h.assert_ok(h.run_cli(["build", "--require-checked", str(entry), "-o", str(graph)], source_compile=True), "build r2c")
        h.verify_built_model_dir(graph, require_checked=True)
        shutil.rmtree(src)
        code = "import json,sys\nfrom computwin_topology.target import TargetSession\nwith TargetSession(sys.argv[1], executable=sys.argv[2]) as s:\n  print(len(s.query('list', kinds=['device'], page_size=200)['items']))"
        rp = h.run_subprocess([py, "-c", code, str(graph / "model.sqlite"), str(h.resolve_computwin_bin())], extra_env={"PYTHONPATH": py_src, "COMPUTWIN_YOSYS": "/e2e-native-only/yosys"})
        h.check(rp.returncode == 0 and int(rp.stdout.strip()) > 0, f"Python TargetSession failed: {rp.combined}")

        # riscv-hall target brief + target guide --runtime-contract riscv-hall-life-v1
        src_rh = tmp / "src_rh"
        e_rh = h.stage_example_copy("examples/designs/riscv-hall", src_rh, "design.json")
        g_rh = tmp / "rh.graph"
        h.assert_ok(h.run_cli(["build", "--require-checked", str(e_rh), "-o", str(g_rh)], source_compile=True), "build riscv-hall")
        h.verify_built_model_dir(g_rh, require_checked=True)
        shutil.rmtree(src_rh)
        brief = h.parse_json_stdout(
            h.assert_ok(h.run_cli(["target", "brief", str(g_rh / "model.sqlite"), "--json"], source_compile=False), "riscv-hall target brief"),
            "riscv-hall brief",
        )
        h.check(brief.get("format") == "computwin.target-programming-brief.v1", f"bad riscv-hall brief format: {brief.get('format')}")
        guide = h.parse_json_stdout(
            h.assert_ok(
                h.run_cli(["target", "guide", str(g_rh / "model.sqlite"), "--runtime-contract", "riscv-hall-life-v1", "--json"], source_compile=False),
                "riscv-hall target guide",
            ),
            "riscv-hall guide",
        )
        h.check(
            (guide.get("runtime") or {}).get("contract") == "riscv-hall-life-v1"
            and (guide.get("runtime") or {}).get("state") == "model_validated",
            f"unexpected riscv-hall guide runtime: {guide.get('runtime')}",
        )


@case("T4-15", tier=4, features=("F2", "F10", "F12", "F13", "F14", "F15", "F17"), title="Scenario: mid-shard (meta-f16, showcase-summit), brownfield (xiao, nanodc) & manifest/README acceptance", requirement="ORIGINAL_REQUEST §R1,§R4,§Acceptance")
def test_t4_15_mid_shard_brownfield_and_manifest_acceptance() -> None:
    for d in ("site-to-die", "xiao-uart-cluster", "nanodc-mixed-media"):
        rd = (h.REPO_ROOT / "examples/designs" / d / "README.md").read_text(errors="replace").lower()
        h.check("computwin" in rd, f"{d}/README.md missing computwin reference")

    with h.temp_workspace("t4_15_") as tmp:
        for rel in (
            "examples/designs/meta-f16-inspired",
            "examples/designs/showcase-summit",
            "examples/designs/xiao-uart-cluster",
            "examples/designs/nanodc-mixed-media",
        ):
            name = Path(rel).name
            src = tmp / f"src_{name}"
            entry = h.stage_example_copy(rel, src, "design.json")
            graph = tmp / f"{name}.graph"
            h.assert_ok(h.run_cli(["build", "--require-checked", str(entry), "-o", str(graph)], source_compile=True), f"build {name}")
            h.verify_built_model_dir(graph, require_checked=True)
            shutil.rmtree(src)
            ana = h.assert_ok(
                h.run_cli(["analyze", str(graph), "--reachability", "--routing", "any"], source_compile=False, stage_timing=True),
                f"analyze {name}",
                forbid_flat=True,
                forbid_query_fallback=True,
            )
            m = h.analyze_metrics(ana.stdout)
            h.check(m.get("pairs_total", 0) > 0 and m.get("pairs_reachable") == m.get("pairs_total"), f"{name} reachability mismatch: {m}")
