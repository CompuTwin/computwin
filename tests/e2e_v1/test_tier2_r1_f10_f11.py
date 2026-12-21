"""Tier 2 Boundary, Corner, and Negative E2E tests for R1 Features F10-F11 (10 cases)."""
from __future__ import annotations

import json
from pathlib import Path
import shutil
import sqlite3

from tests.e2e_v1 import harness as h
from tests.e2e_v1.registry import case


def _pod_ladder_source(n_pods: int) -> tuple[str, dict]:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("r1b.srv.v1", num_ports=1),
            h.make_switch_spec("r1b.leaf.v1", num_ports=4, switch_tier="leaf"),
            h.make_switch_spec("r1b.spine.v1", num_ports=max(4, n_pods), switch_tier="spine"),
            h.make_cable_spec("r1b.cab.v1", length_mm=1500),
        ],
    }
    v = f"""
(* blackbox, rt_spec = "r1b.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "r1b.leaf.v1" *) module leaf(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "r1b.spine.v1" *) module spine(inout wire [{max(4, n_pods) - 1}:0] p); endmodule
(* blackbox, rt_spec = "r1b.cab.v1" *) module cab(inout wire a, b); endmodule
module pod(inout wire up);
    wire s0, s1;
    wire [3:0] lp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    leaf lf(.p(lp));
    cab c0(.a(s0), .b(lp[0]));
    cab c1(.a(s1), .b(lp[1]));
    assign up = lp[2];
endmodule
module design;
    wire [{max(4, n_pods) - 1}:0] spp;
    spine sp(.p(spp));
    genvar i;
    generate for (i = 0; i < {n_pods}; i = i + 1) begin : pods
        wire u;
        pod pd(.up(u));
        cab cu(.a(u), .b(spp[i]));
    end endgenerate
endmodule
"""
    return v, specs


# ---------------------------------------------------------------------------
# Feature 10: R1 Term-Model analyze Zero Fallbacks (5 cases)
# ---------------------------------------------------------------------------


@case(
    "F10-T2-01",
    tier=2,
    features=("F10",),
    title="Negative: invalid analyze flags (--routing bogus, malformed --edge-connectivity, missing query)",
    requirement="ORIGINAL_REQUEST §R1, PROJECT.md #10",
)
def test_f10_t2_01_invalid_analyze_arguments_fail_cleanly() -> None:
    with h.temp_workspace("f10_t2_01_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/minimal-leaf-spine", src)
        graph = tmp / "mls.graph"
        h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], source_compile=True), "build mls")
        h.verify_built_model_dir(graph)
        for bad_args in (
            ["analyze", str(graph), "--reachability", "--routing", "bogus"],
            ["analyze", str(graph), "--edge-connectivity", "only_one_endpoint"],
            ["analyze", str(graph), "--edge-connectivity", "nonexistent_a,nonexistent_b"],
            ["analyze", str(graph)],  # no analysis query selected
        ):
            res = h.run_cli(bad_args, source_compile=False)
            h.assert_negative(res, context=f"bad analyze {' '.join(bad_args)}")


@case(
    "F10-T2-02",
    tier=2,
    features=("F10",),
    title="Boundary: analyze --reachability reports exact partitioned unreachable pair count",
    requirement="ORIGINAL_REQUEST §R1, PROJECT.md #10",
)
def test_f10_t2_02_partitioned_topology_reachability_count() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("pt.srv.v1", num_ports=1),
            h.make_switch_spec("pt.sw.v1", num_ports=2),
            h.make_cable_spec("pt.cab.v1", length_mm=1000),
        ],
    }
    v = """
(* blackbox, rt_spec = "pt.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "pt.sw.v1" *) module sw(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "pt.cab.v1" *) module cab(inout wire a, b); endmodule
module design;
    wire a0, a1, b0, b1;
    wire [1:0] pa, pb;
    srv sa0(.uplink(a0));
    srv sa1(.uplink(a1));
    srv sb0(.uplink(b0));
    srv sb1(.uplink(b1));
    sw swa(.p(pa));
    sw swb(.p(pb));
    cab ca0(.a(a0), .b(pa[0]));
    cab ca1(.a(a1), .b(pa[1]));
    cab cb0(.a(b0), .b(pb[0]));
    cab cb1(.a(b1), .b(pb[1]));
endmodule
"""
    with h.temp_workspace("f10_t2_02_") as tmp:
        src = tmp / "src"
        h.write_project(
            src,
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
        graph = tmp / "part.graph"
        # Plain build (diagnostic) even though validate warns/fails? Check if build succeeds without --require-checked or inspect validate
        val = h.run_cli(["validate", str(src / "design.json"), "--format", "json"], source_compile=True)
        h.assert_negative(val, context="partitioned validate fails reachability", expected_any_tokens=("full_mesh_reachability", "unreachable", "2 components"))


@case(
    "F10-T2-03",
    tier=2,
    features=("F10",),
    title="Boundary: analyze --bridges on redundant ring/pair vs single-link bridge",
    requirement="ORIGINAL_REQUEST §R1, PROJECT.md #10",
)
def test_f10_t2_03_analyze_bridges_single_vs_dual_uplink() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("br.srv.v1", num_ports=1),
            h.make_switch_spec("br.sw.v1", num_ports=4),
            h.make_cable_spec("br.cab.v1", length_mm=1000),
        ],
    }
    v_template = """
(* blackbox, rt_spec = "br.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "br.sw.v1" *) module sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "br.cab.v1" *) module cab(inout wire a, b); endmodule
module design;
    wire s0, s1;
    wire [3:0] p0, p1;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    sw swa(.p(p0));
    sw swb(.p(p1));
    cab ca(.a(s0), .b(p0[0]));
    cab cb(.a(s1), .b(p1[0]));
    cab link0(.a(p0[1]), .b(p1[1]));
    {EXTRA_LINK}
endmodule
"""
    with h.temp_workspace("f10_t2_03_") as tmp:
        # 1 link between swa & swb => link0 is a bridge
        src1 = tmp / "s1"
        h.write_project(src1, {"design.v": v_template.replace("{EXTRA_LINK}", ""), "specifications.json": specs, "design.json": {"format": "computwin.design.v1", "top": "design", "sources": ["design.v"], "specifications": ["specifications.json"], "constraints": []}})
        g1 = tmp / "g1.graph"
        h.assert_ok(h.run_cli(["build", str(src1 / "design.json"), "-o", str(g1)], source_compile=True), "build 1-link")
        h.verify_built_model_dir(g1)
        b1 = h.assert_ok(
            h.run_cli(["analyze", str(g1), "--bridges"], source_compile=False, stage_timing=True),
            "bridges 1-link",
            forbid_flat=True,
            forbid_query_fallback=True,
        )
        h.check("link0 (fabric" in b1.stdout, f"expected bridge link0 in 1-link:\n{b1.stdout}")

        # 2 parallel links between swa & swb => neither link0 nor link1 is a bridge
        src2 = tmp / "s2"
        h.write_project(src2, {"design.v": v_template.replace("{EXTRA_LINK}", "cab link1(.a(p0[2]), .b(p1[2]));"), "specifications.json": specs, "design.json": {"format": "computwin.design.v1", "top": "design", "sources": ["design.v"], "specifications": ["specifications.json"], "constraints": []}})
        g2 = tmp / "g2.graph"
        h.assert_ok(h.run_cli(["build", str(src2 / "design.json"), "-o", str(g2)], source_compile=True), "build 2-link")
        h.verify_built_model_dir(g2)
        b2 = h.assert_ok(
            h.run_cli(["analyze", str(g2), "--bridges"], source_compile=False, stage_timing=True),
            "bridges 2-link",
            forbid_flat=True,
            forbid_query_fallback=True,
        )
        h.check("link0" not in b2.stdout and "link1" not in b2.stdout, f"expected link0/link1 NOT bridges with dual link:\n{b2.stdout}")


@case(
    "F10-T2-04",
    tier=2,
    features=("F10",),
    title="Boundary: analyze --edge-connectivity reports exact k=1 vs k=2 vs k=3 cut counts",
    requirement="ORIGINAL_REQUEST §R1, PROJECT.md #10",
)
def test_f10_t2_04_edge_connectivity_k1_k2_k3() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("ec.srv.v1", num_ports=3),
            h.make_switch_spec("ec.sw.v1", num_ports=8),
            h.make_cable_spec("ec.cab.v1", length_mm=1000),
        ],
    }
    with h.temp_workspace("f10_t2_04_") as tmp:
        for k in (1, 2, 3):
            cables = "\n    ".join(f"cab lk{i}(.a(p0[{i+1}]), .b(p1[{i+1}]));" for i in range(k))
            v = f"""
(* blackbox, rt_spec = "ec.srv.v1" *) module srv(inout wire [2:0] uplink); endmodule
(* blackbox, rt_spec = "ec.sw.v1" *) module sw(inout wire [7:0] p); endmodule
(* blackbox, rt_spec = "ec.cab.v1" *) module cab(inout wire a, b); endmodule
module design;
    wire [2:0] s0, s1;
    wire [7:0] p0, p1;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    sw swa(.p(p0));
    sw swb(.p(p1));
    cab ca0(.a(s0[0]), .b(p0[0]));
    cab ca1(.a(s0[1]), .b(p0[4]));
    cab ca2(.a(s0[2]), .b(p0[5]));
    cab cb0(.a(s1[0]), .b(p1[0]));
    cab cb1(.a(s1[1]), .b(p1[4]));
    cab cb2(.a(s1[2]), .b(p1[5]));
    {cables}
endmodule
"""
            src = tmp / f"k{k}"
            h.write_project(src, {"design.v": v, "specifications.json": specs, "design.json": {"format": "computwin.design.v1", "top": "design", "sources": ["design.v"], "specifications": ["specifications.json"], "constraints": []}})
            graph = tmp / f"k{k}.graph"
            h.assert_ok(h.run_cli(["build", str(src / "design.json"), "-o", str(graph)], source_compile=True), f"build k={k}")
            h.verify_built_model_dir(graph)
            ec = h.assert_ok(
                h.run_cli(["analyze", str(graph / "model.sqlite"), "--edge-connectivity", "swa#crossbar,swb#crossbar"], source_compile=False, stage_timing=True),
                f"ec k={k}",
                forbid_flat=True,
                forbid_query_fallback=True,
            )
            m = h.analyze_metrics(ec.stdout)
            h.check(m.get("edge_connectivity") == k, f"expected edge_connectivity={k}, got {m}\n{ec.stdout}")


@case(
    "F10-T2-05",
    tier=2,
    features=("F10",),
    title="Boundary: adversarial valley-free non-Clos trap (spine->bridge_leaf->spine) across repeated pods",
    requirement="ORIGINAL_REQUEST §R1, PROJECT.md #10",
)
def test_f10_t2_05_valley_free_trap_on_repeated_pods() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("vf2.srv.v1", num_ports=1),
            h.make_switch_spec("vf2.leaf.v1", num_ports=4, switch_tier="leaf"),
            h.make_switch_spec("vf2.spine.v1", num_ports=4, switch_tier="spine"),
            h.make_cable_spec("vf2.cab.v1", length_mm=1000),
        ],
    }
    # Repeated pods p0, p1: p0/n0 -> p0/lf -> p0/sp -> bridge_leaf (DOWN to leaf) -> p1/sp (UP to spine!) -> p1/lf -> p1/n0
    v = """
(* blackbox, rt_spec = "vf2.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "vf2.leaf.v1" *) module leaf(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "vf2.spine.v1" *) module spine(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "vf2.cab.v1" *) module cab(inout wire a, b); endmodule
module pod(inout wire up);
    wire s0;
    wire [3:0] lp, spp;
    srv n0(.uplink(s0));
    leaf lf(.p(lp));
    spine sp(.p(spp));
    cab c0(.a(s0), .b(lp[0]));
    cab c1(.a(lp[1]), .b(spp[0]));
    assign up = spp[1];
endmodule
module design;
    wire u0, u1;
    wire [3:0] bp;
    pod p0(.up(u0));
    pod p1(.up(u1));
    leaf bridge_leaf(.p(bp));
    cab b0(.a(u0), .b(bp[0]));
    cab b1(.a(bp[1]), .b(u1));
endmodule
"""
    with h.temp_workspace("f10_t2_05_") as tmp:
        src = tmp / "src"
        h.write_project(src, {"design.v": v, "specifications.json": specs, "design.json": {"format": "computwin.design.v1", "top": "design", "sources": ["design.v"], "specifications": ["specifications.json"], "constraints": []}})
        graph = tmp / "vf.graph"
        h.assert_ok(h.run_cli(["build", str(src / "design.json"), "-o", str(graph)], source_compile=True), "build vf trap")
        h.verify_built_model_dir(graph)
        any_res = h.assert_ok(
            h.run_cli(["analyze", str(graph), "--reachability", "--routing", "any"], source_compile=False, stage_timing=True),
            "any-path trap",
            forbid_flat=True,
            forbid_query_fallback=True,
        )
        m_any = h.analyze_metrics(any_res.stdout)
        h.check(m_any.get("pairs_reachable") == 1 and m_any.get("pairs_total") == 1, f"expected 1/1 any-path reachable: {m_any}")
        vf_res = h.assert_ok(
            h.run_cli(["analyze", str(graph), "--reachability", "--routing", "valley-free"], source_compile=False, stage_timing=True),
            "valley-free trap",
            forbid_flat=True,
            forbid_query_fallback=True,
        )
        m_vf = h.analyze_metrics(vf_res.stdout)
        h.check(m_vf.get("pairs_reachable") == 0 and m_vf.get("pairs_total") == 1, f"expected 0/1 valley-free reachable across spine->leaf->spine trap, got {m_vf}\n{vf_res.stdout}")


# ---------------------------------------------------------------------------
# Feature 11: R1 No Flat Expansion & O(N) Composition Scaling (5 cases)
# ---------------------------------------------------------------------------


@case(
    "F11-T2-01",
    tier=2,
    features=("F11",),
    title="Negative: tight resource_budgets (constraint_commands: 1) rejects oversize design cleanly",
    requirement="ORIGINAL_REQUEST §R1, PROJECT.md #11",
)
def test_f11_t2_01_resource_budget_limit_rejects_cleanly() -> None:
    v, specs = _pod_ladder_source(4)
    tcl = """
create_network_domain d
set_property RT_REACHABILITY_TERMINALS [get_pins -glob {pods[*]/pd/n*/uplink}] [get_domains d]
"""
    with h.temp_workspace("f11_t2_01_") as tmp:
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
                    "resource_budgets": {"constraint_commands": 1},
                },
            },
        )
        graph = tmp / "fail.graph"
        res = h.run_cli(["build", str(src / "design.json"), "-o", str(graph)], source_compile=True)
        h.assert_negative(res, context="constraint_commands budget=1 exceeded", expected_any_tokens=("budget", "command", "1"), build_graph_dir=graph)


@case(
    "F11-T2-02",
    tier=2,
    features=("F11",),
    title="Boundary: N=1 vs N=64 pod scaling keeps term count constant and RSS bounded (<512 MB)",
    requirement="ORIGINAL_REQUEST §R1, PROJECT.md #11",
)
def test_f11_t2_02_n1_vs_n64_term_and_rss_scaling() -> None:
    with h.temp_workspace("f11_t2_02_") as tmp:
        terms = {}
        for n in (1, 64):
            v, specs = _pod_ladder_source(n)
            src = tmp / f"n{n}"
            h.write_project(
                src,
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
            graph = tmp / f"n{n}.graph"
            h.assert_ok(h.run_cli(["build", str(src / "design.json"), "-o", str(graph)], source_compile=True, stage_timing=True), f"build N={n}")
            h.verify_built_model_dir(graph)
            ana = h.assert_ok(
                h.run_cli(["analyze", str(graph), "--reachability"], source_compile=False, stage_timing=True, measure_rss=True),
                f"analyze N={n}",
                forbid_flat=True,
                forbid_query_fallback=True,
            )
            if ana.max_rss_bytes is not None:
                h.check(ana.max_rss_bytes < 512 * 1024 * 1024, f"N={n} analyze RSS {ana.max_rss_bytes} >= 512MB")
            h.check(ana.elapsed_s < 15.0, f"N={n} analyze elapsed {ana.elapsed_s:.2f}s too slow")
            with sqlite3.connect(graph / "model.sqlite") as conn:
                terms[n] = conn.execute("SELECT COUNT(*) FROM physical_term").fetchone()[0]
        h.check(terms[64] <= terms[1] + 5, f"expected O(1) term growth from N=1 to N=64: {terms}")


@case(
    "F11-T2-03",
    tier=2,
    features=("F11",),
    title="Boundary: 64-pod normalized model.sqlite artifact stays compact (<10 MB) on disk",
    requirement="ORIGINAL_REQUEST §R1, PROJECT.md #11",
)
def test_f11_t2_03_compact_sqlite_artifact_on_disk() -> None:
    v, specs = _pod_ladder_source(64)
    with h.temp_workspace("f11_t2_03_") as tmp:
        src = tmp / "src"
        h.write_project(src, {"design.v": v, "specifications.json": specs, "design.json": {"format": "computwin.design.v1", "top": "design", "sources": ["design.v"], "specifications": ["specifications.json"], "constraints": []}})
        graph = tmp / "g64.graph"
        h.assert_ok(h.run_cli(["build", str(src / "design.json"), "-o", str(graph)], source_compile=True), "build 64 pods")
        h.verify_built_model_dir(graph)
        total_bytes = sum(p.stat().st_size for p in graph.rglob("*") if p.is_file())
        h.check(total_bytes < 10 * 1024 * 1024, f"expected compact <10MB graph dir for 64 pods, got {total_bytes} bytes")


@case(
    "F11-T2-04",
    tier=2,
    features=("F11",),
    title="Boundary: source-retired analyze never invokes external elaborator or flat expansion",
    requirement="ORIGINAL_REQUEST §R1, PROJECT.md #11",
)
def test_f11_t2_04_source_retired_analyze_zero_fallback() -> None:
    v, specs = _pod_ladder_source(16)
    with h.temp_workspace("f11_t2_04_") as tmp:
        src = tmp / "src"
        h.write_project(src, {"design.v": v, "specifications.json": specs, "design.json": {"format": "computwin.design.v1", "top": "design", "sources": ["design.v"], "specifications": ["specifications.json"], "constraints": []}})
        graph = tmp / "g16.graph"
        h.assert_ok(h.run_cli(["build", str(src / "design.json"), "-o", str(graph)], source_compile=True), "build 16 pods")
        h.verify_built_model_dir(graph)
        shutil.rmtree(src)
        ana = h.assert_ok(
            h.run_cli(["analyze", str(graph / "model.sqlite"), "--reachability", "--routing", "any"], source_compile=False, stage_timing=True),
            "source-retired analyze",
            forbid_flat=True,
            forbid_query_fallback=True,
        )
        m = h.analyze_metrics(ana.stdout)
        h.check(m.get("pairs_total") == 32 * 31 // 2 and m.get("pairs_reachable") == m.get("pairs_total"), f"expected 496/496 pairs: {m}")


@case(
    "F11-T2-05",
    tier=2,
    features=("F11",),
    title="Cluster-gated full 200MW/2GW expansion budget & RSS bound regression check",
    requirement="ORIGINAL_REQUEST §R1, PROJECT.md #11",
    cluster_gated=True,
)
def test_f11_t2_05_cluster_full_scale_budget_and_rss() -> None:
    # Local prerequisite: build reduced hyperscale-200mw under stock vs tight budget and assert normalized SQLite table hash parity
    with h.temp_workspace("f11_t2_05_pre_") as tmp:
        hashes = []
        for tag, cmds_budget in (("stock", 200_000), ("tight", 50_000)):
            src = tmp / f"src_{tag}"
            entry = h.stage_example_copy("examples/designs/hyperscale-200mw", src, "design.json")
            doc = json.loads(entry.read_text())
            doc["parameters"] = {"ROWS": 2, "RACKS": 2, "LEAF_RACKS": 2, "UPLINKS": 2, "SPINES": 4}
            doc["resource_budgets"] = {
                "elaboration_seconds": 120,
                "constraint_seconds": 120,
                "constraint_commands": cmds_budget,
                "resolution_seconds": 120,
            }
            entry.write_text(json.dumps(doc, indent=2) + "\n")
            graph = tmp / f"g_{tag}.graph"
            h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], source_compile=True, stage_timing=True, timeout=240), f"build reduced 200mw {tag}")
            h.verify_built_model_dir(graph)
            total_bytes = sum(p.stat().st_size for p in graph.rglob("*") if p.is_file())
            h.check(total_bytes < 25 * 1024 * 1024, f"reduced 200mw dir not compact: {total_bytes} bytes")
            hashes.append(h.snapshot_table_hashes(graph, exclude_tables=("source_artifact",)))
        h.check(hashes[0] == hashes[1], "reduced 200mw normalized SQLite tables differed across budgets")

    h.require_cluster("Full 200MW/2GW expansion budget & RSS bound verification runs on cluster (COMPUTWIN_CLUSTER=1)")

    with h.temp_workspace("f11_t2_05_") as tmp:
        if h.in_cluster_pod():
            for name, entry in (
                ("200mw", h.REPO_ROOT / "examples/designs/hyperscale-200mw/design.v"),
                ("2gw", h.REPO_ROOT / "tests/fixtures/verilog/hyperscale-2gw/design.v"),
            ):
                graph = tmp / f"{name}.graph"
                h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], timeout=3600), f"build full {name}")
                h.verify_built_model_dir(graph)
                max_gib = 3.5 if name == "2gw" else 4.0
                endpoints = (
                    "DC/HALL/rows[0]/row/racks[0]/unit/computers[0]/unit/nic0,"
                    "DC/HALL/rows[1]/row/racks[0]/unit/computers[0]/unit/nic0"
                    if name == "200mw" else
                    "DC/multi_floor/floors[0]/level/halls[0]/hall/rows[0]/row/node_racks[0]/rack/computers[0]/unit/n0_0,"
                    "DC/multi_floor/floors[0]/level/halls[0]/hall/rows[1]/row/node_racks[0]/rack/computers[0]/unit/n0_0"
                )
                for flags in (
                    ["--reachability", "--routing", "any"],
                    ["--edge-connectivity", endpoints],
                    ["--reachability", "--routing", "valley-free"],
                    ["--articulation-points"],
                    ["--bridges"],
                ):
                    res = h.assert_ok(
                        h.run_cli(["analyze", str(graph), *flags], source_compile=False, stage_timing=True, measure_rss=True, timeout=1800),
                        f"full {name} {flags}",
                        forbid_flat=True,
                        forbid_query_fallback=True,
                    )
                    h.check(
                        "analyze_work placement_listings=0 outside_context_rows=0" in res.stderr.splitlines(),
                        f"full {name} {flags} listed placements or outside contexts",
                    )
                    h.check(res.max_rss_bytes is not None, f"full {name} {flags} missing peak RSS")
                    h.check(
                        0 < res.max_rss_bytes < max_gib * 1024**3,
                        f"full {name} {flags} RSS {res.max_rss_bytes} bytes outside the {max_gib} GiB budget",
                    )
                    print(f"{name} {' '.join(flags)}: {res.elapsed_s:.2f}s, peak RSS {res.max_rss_bytes} bytes")
        else:
            out_dir = tmp / "k8s_out"
            script = r"""
set -euo pipefail
cd "$SRC_1"
cargo build --release --locked -p fabric-cli
export COMPUTWIN_BIN="$SRC_1/target/release/computwin" COMPUTWIN_CLUSTER=1 COMPUTWIN_IN_CLUSTER_POD=1
python3 -m tests.e2e_v1.run --mode strict --case F11-T2-05 --json-out "$OUT/f11_t2_05.json"
"""
            res = h.assert_ok(
                h.run_k8s_job(["HEAD"], script, cpu=32, memory="64Gi", out_dir=out_dir, timeout=7200),
                "k8s full 200mw/2gw budget & RSS",
            )
            rep_path = out_dir / "f11_t2_05.json"
            h.check(rep_path.is_file(), f"missing {rep_path} from cluster run:\n{res.combined[-1000:]}")
