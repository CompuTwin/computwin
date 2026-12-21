"""Tier 1 Happy-Path E2E tests for R1 Features F10-F11 (10 cases)."""
from __future__ import annotations

import json
from pathlib import Path
import re
import shutil

from tests.e2e_v1 import harness as h
from tests.e2e_v1.registry import case


def _assert_bounded_first10(stdout: str, context: str) -> None:
    lines = stdout.splitlines()
    first10_re = re.compile(r"^\s*First 10(?:\s*\([^)]*\))?:")
    idx = next((i for i, ln in enumerate(lines) if first10_re.search(ln)), None)
    h.check(idx is not None, f"{context}: missing 'First 10:' section:\n{stdout}")
    assert idx is not None
    entries: list[str] = []
    for ln in lines[idx + 1 :]:
        s = ln.strip()
        if not s or s.startswith("Time:"):
            break
        if ln.startswith("    "):
            entries.append(s)
            h.check(not re.search(r"\(\d+\)$", s), f"{context}: entry must not contain CSR (id): {s}")
    h.check(1 <= len(entries) <= 10, f"{context}: expected 1..10 entries under First 10:, got {len(entries)}: {entries}")


def _stage_reduced_2gw(dest: Path) -> Path:
    src = h.REPO_ROOT / "tests/fixtures/verilog/hyperscale-2gw"
    h.copy_example("tests/fixtures/verilog/hyperscale-2gw", dest)
    manifest_path = dest / "design.json"
    doc = json.loads(manifest_path.read_text())
    doc["parameters"] = {
        "HALLS": 2,
        "FLOORS": 2,
        "SPINE_HALLS": 2,
        "ROWS_PER_HALL": 2,
        "RACKS_PER_ROW": 2,
        "FLOOR_SCOPE": 0,
        "SPINE_FACES": 128,
    }
    doc["resource_budgets"] = {
        "constraint_seconds": 180,
        "constraint_commands": 5_000_000,
        "constraint_memory_bytes": 4 * 1024 * 1024 * 1024,
    }
    manifest_path.write_text(json.dumps(doc, indent=2) + "\n")
    return manifest_path


def _stage_reduced_200mw(dest: Path) -> Path:
    manifest_path = h.stage_example_copy("examples/designs/hyperscale-200mw", dest)
    doc = json.loads(manifest_path.read_text())
    doc["parameters"] = {
        "ROWS": 2,
        "RACKS": 2,
        "LEAF_RACKS": 2,
        "UPLINKS": 2,
        "SPINES": 4,
    }
    doc["resource_budgets"] = {
        "elaboration_seconds": 120,
        "constraint_seconds": 120,
        "constraint_commands": 200_000,
        "resolution_seconds": 120,
    }
    manifest_path.write_text(json.dumps(doc, indent=2) + "\n")
    return manifest_path


# ---------------------------------------------------------------------------
# Feature 10: R1 (1023) Term-Model analyze Zero Fallbacks (5 cases)
# ---------------------------------------------------------------------------


@case(
    "F10-T1-01",
    tier=1,
    features=("F10",),
    title="analyze --reachability --routing any across 7 curated examples (dir + model.sqlite, source-free)",
    requirement="ORIGINAL_REQUEST §R1, PROJECT.md #10",
)
def test_f10_t1_01_analyze_reachability_any_corpus() -> None:
    designs = (
        ("examples/designs/minimal-leaf-spine", "design.json", 28),
        ("examples/designs/rack-to-chip", "design.json", 120),
        ("examples/designs/site-to-die", "design.json", None),
        ("examples/designs/xiao-uart-cluster", "design.json", None),
        ("examples/designs/nanodc-mixed-media", "design.json", None),
        ("examples/designs/dual-row-leaf", "design.json", None),
        ("examples/designs/fat-tree-k4", "design.json", None),
    )
    with h.temp_workspace("f10_t1_01_") as tmp:
        for rel, entry_rel, expected_pairs in designs:
            name = Path(rel).name
            src = tmp / f"src_{name}"
            entry = h.stage_example_copy(rel, src, entry_rel)
            graph = tmp / f"{name}.graph"
            h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], source_compile=True), f"build {name}")
            h.verify_built_model_dir(graph)
            # Delete sources completely to ensure source-free term-model execution
            shutil.rmtree(src)
            r_dir = h.assert_ok(
                h.run_cli(["analyze", str(graph), "--reachability", "--routing", "any"], source_compile=False, stage_timing=True),
                f"analyze dir {name}",
                forbid_flat=True,
                forbid_query_fallback=True,
            )
            r_db = h.assert_ok(
                h.run_cli(["analyze", str(graph / "model.sqlite"), "--reachability", "--routing", "any"], source_compile=False, stage_timing=True),
                f"analyze sqlite {name}",
                forbid_flat=True,
                forbid_query_fallback=True,
            )
            h.check(
                h.strip_analyze_times(r_dir.stdout) == h.strip_analyze_times(r_db.stdout),
                f"dir vs model.sqlite analyze mismatch on {name}",
            )
            m = h.analyze_metrics(r_dir.stdout)
            h.check(
                m.get("pairs_total", 0) > 0 and m.get("pairs_reachable") == m.get("pairs_total"),
                f"{name} expected 100% reachability, got {m}\n{r_dir.stdout}",
            )
            if expected_pairs is not None:
                h.check(m["pairs_total"] == expected_pairs, f"{name} expected {expected_pairs} pairs, got {m['pairs_total']}")


@case(
    "F10-T1-02",
    tier=1,
    features=("F10",),
    title="analyze --reachability --routing valley-free on valid fabrics + broken valley-free detection",
    requirement="ORIGINAL_REQUEST §R1, PROJECT.md #10",
)
def test_f10_t1_02_analyze_reachability_valley_free() -> None:
    with h.temp_workspace("f10_t1_02_") as tmp:
        for rel in (
            "examples/designs/minimal-leaf-spine",
            "examples/designs/rack-to-chip",
            "examples/designs/fat-tree-k4",
            "examples/designs/nvl72-two-racks",
        ):
            name = Path(rel).name
            entry = h.REPO_ROOT / rel / "design.v"
            graph = tmp / f"{name}.graph"
            h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], source_compile=True), f"build {name}")
            h.verify_built_model_dir(graph)
            res = h.assert_ok(
                h.run_cli(["analyze", str(graph), "--reachability", "--routing", "valley-free"], source_compile=False, stage_timing=True),
                f"valley-free {name}",
                forbid_flat=True,
                forbid_query_fallback=True,
            )
            m = h.analyze_metrics(res.stdout)
            h.check(
                m.get("pairs_total", 0) > 0 and m.get("pairs_reachable") == m.get("pairs_total"),
                f"{name} expected 100% valley-free reachability, got {m}",
            )

        # Broken valley-free topology: leaf_a -> spine -> leaf_b -> leaf_c (down-then-up or lateral leaf-leaf)
        specs = {
            "format": "computwin.specifications.v1",
            "components": [
                h.make_server_spec("vf.srv.v1", num_ports=1),
                h.make_switch_spec("vf.leaf.v1", num_ports=4, switch_tier="leaf"),
                h.make_switch_spec("vf.spine.v1", num_ports=4, switch_tier="spine"),
                h.make_cable_spec("vf.fib.v1", length_mm=1500),
            ],
        }
        v = """
(* blackbox, rt_spec = "vf.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "vf.leaf.v1" *) module leaf(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "vf.spine.v1" *) module spine(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "vf.fib.v1" *) module fib(inout wire a, b); endmodule
module design;
    wire s0, s1;
    wire [3:0] l0p, sp0p, l1p, sp1p;
    srv h0(.uplink(s0));
    srv h1(.uplink(s1));
    leaf l0(.p(l0p));
    spine sp0(.p(sp0p));
    leaf l1(.p(l1p));
    spine sp1(.p(sp1p));
    // h0 -> l0 -> sp0 -> l1 -> sp1 -> h1 (violates single up/down valley-free!)
    fib f0(.a(s0), .b(l0p[0]));
    fib f1(.a(l0p[1]), .b(sp0p[0]));
    fib f2(.a(sp0p[1]), .b(l1p[0]));
    fib f3(.a(l1p[1]), .b(sp1p[0]));
    fib f4(.a(sp1p[1]), .b(s1));
endmodule
"""
        src_vf = tmp / "broken_vf"
        h.write_project(
            src_vf,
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
        g_vf = tmp / "broken_vf.graph"
        h.assert_ok(h.run_cli(["build", str(src_vf / "design.json"), "-o", str(g_vf)]), "build broken_vf")
        h.verify_built_model_dir(g_vf)
        any_res = h.assert_ok(
            h.run_cli(["analyze", str(g_vf), "--reachability", "--routing", "any"], source_compile=False, stage_timing=True),
            "any broken_vf",
            forbid_flat=True,
            forbid_query_fallback=True,
        )
        vf_res = h.assert_ok(
            h.run_cli(["analyze", str(g_vf), "--reachability", "--routing", "valley-free"], source_compile=False, stage_timing=True),
            "vf broken_vf",
            forbid_flat=True,
            forbid_query_fallback=True,
        )
        h.check(h.analyze_metrics(any_res.stdout).get("pairs_reachable") == 1, f"expected 1/1 any-path pair: {any_res.stdout}")
        h.check(h.analyze_metrics(vf_res.stdout).get("pairs_reachable") == 0, f"expected 0/1 valley-free pair: {vf_res.stdout}")


@case(
    "F10-T1-03",
    tier=1,
    features=("F10",),
    title="analyze --articulation-points on minimal-leaf-spine (11, no (id)) and striped-row-800g",
    requirement="ORIGINAL_REQUEST §R1, PROJECT.md #10",
)
def test_f10_t1_03_analyze_articulation_points() -> None:
    with h.temp_workspace("f10_t1_03_") as tmp:
        g_mls = tmp / "mls.graph"
        h.assert_ok(h.run_cli(["build", str(h.REPO_ROOT / "examples/designs/minimal-leaf-spine/design.v"), "-o", str(g_mls)]), "build mls")
        h.verify_built_model_dir(g_mls)
        ap_mls = h.assert_ok(
            h.run_cli(["analyze", str(g_mls), "--articulation-points"], source_compile=False, stage_timing=True),
            "ap mls",
            forbid_flat=True,
            forbid_query_fallback=True,
        )
        m_mls = h.analyze_metrics(ap_mls.stdout)
        h.check(m_mls.get("articulation_points") == 11, f"expected 11 APs on minimal-leaf-spine, got {m_mls}\n{ap_mls.stdout}")
        _assert_bounded_first10(ap_mls.stdout, "F10-T1-03 ap mls")

        g_sr = tmp / "sr.graph"
        h.assert_ok(h.run_cli(["build", str(h.REPO_ROOT / "examples/designs/striped-row-800g/design.v"), "-o", str(g_sr)]), "build striped-row-800g")
        h.verify_built_model_dir(g_sr)
        ap_sr = h.assert_ok(
            h.run_cli(["analyze", str(g_sr), "--articulation-points"], source_compile=False, stage_timing=True),
            "ap striped-row-800g",
            forbid_flat=True,
            forbid_query_fallback=True,
        )
        m_sr = h.analyze_metrics(ap_sr.stdout)
        h.check(m_sr.get("articulation_points", 0) > 100, f"expected >100 APs on striped-row-800g: {m_sr}")
        _assert_bounded_first10(ap_sr.stdout, "F10-T1-03 ap striped-row-800g")


@case(
    "F10-T1-04",
    tier=1,
    features=("F10",),
    title="analyze --bridges on minimal-leaf-spine, lane-shuffle-800g, designer-shuffle, cutsheet-sample-infer",
    requirement="ORIGINAL_REQUEST §R1, PROJECT.md #10",
)
def test_f10_t1_04_analyze_bridges_corpus() -> None:
    with h.temp_workspace("f10_t1_04_") as tmp:
        cases = (
            ("examples/designs/minimal-leaf-spine/design.v", 8, 0, None),
            ("examples/designs/lane-shuffle-800g/design.v", 16, 0, 48),
            ("examples/designs/designer-shuffle/design.v", None, None, None),
            ("examples/designs/cutsheet-sample-infer/design.v", None, None, None),
        )
        for rel, exp_att, exp_fab, exp_shared in cases:
            name = Path(rel).parent.name
            graph = tmp / f"{name}.graph"
            h.assert_ok(h.run_cli(["build", str(h.REPO_ROOT / rel), "-o", str(graph)]), f"build {name}")
            h.verify_built_model_dir(graph)
            br = h.assert_ok(
                h.run_cli(["analyze", str(graph), "--bridges"], source_compile=False, stage_timing=True),
                f"bridges {name}",
                forbid_flat=True,
                forbid_query_fallback=True,
            )
            m = h.analyze_metrics(br.stdout)
            h.check("bridges_total" in m, f"missing bridges_total on {name}:\n{br.stdout}")
            if exp_att is not None:
                h.check(m.get("bridges_attachment") == exp_att, f"{name} expected {exp_att} attachment bridges, got {m}")
            if exp_fab is not None:
                h.check(m.get("bridges_fabric") == exp_fab, f"{name} expected {exp_fab} fabric bridges, got {m}")
            if exp_shared is not None:
                h.check(m.get("shared_segments") == exp_shared, f"{name} expected {exp_shared} shared segments, got {m}")


@case(
    "F10-T1-05",
    tier=1,
    features=("F10",),
    title="analyze --edge-connectivity A,B on minimal-leaf-spine, lane-shuffle-800g, and repeated two-hall",
    requirement="ORIGINAL_REQUEST §R1, PROJECT.md #10",
)
def test_f10_t1_05_analyze_edge_connectivity() -> None:
    with h.temp_workspace("f10_t1_05_") as tmp:
        g_mls = tmp / "mls.graph"
        h.assert_ok(h.run_cli(["build", str(h.REPO_ROOT / "examples/designs/minimal-leaf-spine/design.v"), "-o", str(g_mls)]), "build mls")
        h.verify_built_model_dir(g_mls)
        ec_mls = h.assert_ok(
            h.run_cli(["analyze", str(g_mls), "--edge-connectivity", "hosts[0]/server/nic0,hosts[7]/server/nic0"], source_compile=False, stage_timing=True),
            "ec mls",
            forbid_flat=True,
            forbid_query_fallback=True,
        )
        m_mls = h.analyze_metrics(ec_mls.stdout)
        h.check(m_mls.get("edge_connectivity") == 1, f"expected 1-cut between single-homed servers: {m_mls}\n{ec_mls.stdout}")
        # Switch-to-switch edge connectivity in minimal-leaf-spine = 4 parallel uplinks
        ec_sw = h.assert_ok(
            h.run_cli(["analyze", str(g_mls), "--edge-connectivity", "leaf_a#crossbar,leaf_b#crossbar"], source_compile=False, stage_timing=True),
            "ec mls switches",
            forbid_flat=True,
            forbid_query_fallback=True,
        )
        h.check(h.analyze_metrics(ec_sw.stdout).get("edge_connectivity") == 4, f"expected 4-cut leaf_a<->leaf_b: {ec_sw.stdout}")

        g_ls8 = tmp / "ls8.graph"
        h.assert_ok(h.run_cli(["build", str(h.REPO_ROOT / "examples/designs/lane-shuffle-800g/design.v"), "-o", str(g_ls8)]), "build ls8")
        h.verify_built_model_dir(g_ls8)
        ec_ls8 = h.assert_ok(
            h.run_cli(
                ["analyze", str(g_ls8), "--edge-connectivity", "plane/leaves[0]/leaf#crossbar,plane/leaves[1]/leaf#crossbar"],
                source_compile=False,
                stage_timing=True,
            ),
            "ec ls8 leaves",
            forbid_flat=True,
            forbid_query_fallback=True,
        )
        h.check(h.analyze_metrics(ec_ls8.stdout).get("edge_connectivity") == 16, f"expected 16-route cut on ls8: {ec_ls8.stdout}")

        # Repeated two-hall topology joined by 2 parallel inter-hall trunks
        specs_2h = {
            "format": "computwin.specifications.v1",
            "components": [
                h.make_server_spec("h2.srv.v1", num_ports=1),
                h.make_switch_spec("h2.leaf.v1", num_ports=4, switch_tier="leaf"),
                h.make_cable_spec("h2.fib.v1", length_mm=2000),
            ],
        }
        v_2h = """
(* blackbox, rt_spec = "h2.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "h2.leaf.v1" *) module leaf(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "h2.fib.v1" *) module fib(inout wire a, b); endmodule
module hall(inout wire [1:0] trunk);
    wire s0, s1;
    wire [3:0] lp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    leaf sw(.p(lp));
    fib f0(.a(s0), .b(lp[0]));
    fib f1(.a(s1), .b(lp[1]));
    assign trunk = lp[3:2];
endmodule
module design;
    wire [1:0] t0, t1;
    hall h0(.trunk(t0));
    hall h1(.trunk(t1));
    fib x0(.a(t0[0]), .b(t1[0]));
    fib x1(.a(t0[1]), .b(t1[1]));
endmodule
"""
        src_2h = tmp / "src_2h"
        h.write_project(src_2h, {"design.v": v_2h, "specifications.json": specs_2h, "design.json": {"format": "computwin.design.v1", "top": "design", "sources": ["design.v"], "specifications": ["specifications.json"], "constraints": []}})
        g_2h = tmp / "two_hall.graph"
        h.assert_ok(h.run_cli(["build", str(src_2h / "design.json"), "-o", str(g_2h)]), "build two_hall")
        h.verify_built_model_dir(g_2h)
        ec_2h = h.assert_ok(
            h.run_cli(["analyze", str(g_2h), "--edge-connectivity", "h0/sw#crossbar,h1/sw#crossbar"], source_compile=False, stage_timing=True),
            "ec two_hall",
            forbid_flat=True,
            forbid_query_fallback=True,
        )
        h.check(h.analyze_metrics(ec_2h.stdout).get("edge_connectivity") == 2, f"expected 2-cut between repeated halls: {ec_2h.stdout}")


# ---------------------------------------------------------------------------
# Feature 11: R1 (1023) Zero Per-Placement Listings on 200MW & 2GW (5 cases)
# ---------------------------------------------------------------------------


@case(
    "F11-T1-01",
    tier=1,
    features=("F11",),
    title="Pod-ladder scaling (N=8 vs N=64 vs N=256 pods) keeps analyze time & RSS bounded",
    requirement="ORIGINAL_REQUEST §R1, PROJECT.md #11",
)
def test_f11_t1_01_pod_ladder_analyze_time_and_rss_scaling() -> None:
    def make_pod_fabric(root: Path, n_pods: int) -> Path:
        specs = {
            "format": "computwin.specifications.v1",
            "components": [
                h.make_server_spec("l11.srv.v1", num_ports=1),
                h.make_switch_spec("l11.leaf.v1", num_ports=4, switch_tier="leaf"),
                h.make_switch_spec("l11.spine.v1", num_ports=max(4, n_pods), switch_tier="spine"),
                h.make_cable_spec("l11.fib.v1", length_mm=2000),
                h.make_rack_spec("l11.rack.v1"),
            ],
        }
        v = f"""
(* blackbox, rt_spec = "l11.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "l11.leaf.v1" *) module leaf(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "l11.spine.v1" *) module spine(inout wire [{max(4, n_pods)-1}:0] p); endmodule
(* blackbox, rt_spec = "l11.fib.v1" *) module fib(inout wire a, b); endmodule
(* rt_spec = "l11.rack.v1" *)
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

    is_debug_bin = h.resolve_computwin_bin().parent.name == "debug"
    max_analyze_s = 30.0 if is_debug_bin else 10.0

    with h.temp_workspace("f11_t1_01_") as tmp:
        for n in (8, 64, 256):
            entry = make_pod_fabric(tmp / f"s_{n}", n)
            graph = tmp / f"g_{n}.graph"
            h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)]), f"build N={n}")
            h.verify_built_model_dir(graph)
            ana = h.assert_ok(
                h.run_cli(
                    ["analyze", str(graph), "--reachability", "--articulation-points", "--bridges"],
                    source_compile=False,
                    stage_timing=True,
                    measure_rss=True,
                ),
                f"analyze N={n}",
                forbid_flat=True,
                forbid_query_fallback=True,
            )
            h.check(
                ana.elapsed_s < max_analyze_s,
                f"N={n} analyze took {ana.elapsed_s:.2f}s (>={max_analyze_s:.1f}s)",
            )
            if ana.max_rss_bytes is not None:
                h.check(
                    ana.max_rss_bytes < 512 * 1024 * 1024,
                    f"N={n} analyze RSS too high: {ana.max_rss_bytes / (1024*1024):.1f} MiB",
                )
            m = h.analyze_metrics(ana.stdout)
            exp_nics = 2 * n
            exp_pairs = exp_nics * (exp_nics - 1) // 2
            h.check(m.get("pairs_reachable") == exp_pairs, f"N={n} expected {exp_pairs} pairs, got {m}")


@case(
    "F11-T1-02",
    tier=1,
    features=("F11",),
    title="Reduced hyperscale-2gw source-free analyze across reachability/valley-free/AP/bridges/EC",
    requirement="ORIGINAL_REQUEST §R1, PROJECT.md #11",
)
def test_f11_t1_02_reduced_hyperscale_2gw_analyze() -> None:
    ec_pair = (
        "DC/multi_floor/floors[0]/level/halls[0]/hall/rows[0]/row/leaf_racks[0]/rack/groups[0]/group/leaves[0]/leaf#crossbar,"
        "DC/multi_floor/floors[0]/level/halls[0]/hall/rows[1]/row/leaf_racks[0]/rack/groups[0]/group/leaves[0]/leaf#crossbar"
    )
    with h.temp_workspace("f11_t1_02_") as tmp:
        entry = _stage_reduced_2gw(tmp / "src")
        graph = tmp / "2gw.graph"
        h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], timeout=240), "build reduced 2gw")
        h.verify_built_model_dir(graph)
        for flags in (
            ["--reachability", "--routing", "any"],
            ["--reachability", "--routing", "valley-free"],
            ["--articulation-points"],
            ["--bridges"],
            ["--edge-connectivity", ec_pair],
        ):
            res = h.assert_ok(
                h.run_cli(["analyze", str(graph), *flags], source_compile=False, stage_timing=True, timeout=180),
                f"2gw analyze {flags}",
                forbid_flat=True,
                forbid_query_fallback=True,
            )
            h.check(res.elapsed_s < 30.0, f"reduced 2gw analyze {flags} took {res.elapsed_s:.2f}s")
            m = h.analyze_metrics(res.stdout)
            if "--reachability" in flags:
                h.check(m.get("pairs_total", 0) > 0 and m.get("pairs_reachable") == m.get("pairs_total"), f"2gw reachability: {m}")
            elif "--articulation-points" in flags:
                h.check(m.get("articulation_points", 0) > 0, f"2gw articulation_points: {m}")
                _assert_bounded_first10(res.stdout, "F11-T1-02 AP")
            elif "--bridges" in flags:
                h.check(m.get("bridges_total", 0) > 0, f"2gw bridges: {m}")
                _assert_bounded_first10(res.stdout, "F11-T1-02 bridges")
            elif "--edge-connectivity" in flags:
                h.check(m.get("edge_connectivity") == 18 and m.get("shared_segments") == 5760, f"2gw EC mismatch: {m}")
                h.check("edge_connectivity_source_cut" in res.stderr,
                        "missing the proof of the complete source cut through addressed relays")
                h.check("edge_connectivity_restore_routes" not in res.stderr,
                        "crossbar cut reconstructed route identities outside the addressed switches")


@case(
    "F11-T1-03",
    tier=1,
    features=("F11",),
    title="Reduced hyperscale-200mw source-free analyze all 5 operations without query fallback",
    requirement="ORIGINAL_REQUEST §R1, PROJECT.md #11",
)
def test_f11_t1_03_reduced_hyperscale_200mw_analyze() -> None:
    ec_pair = (
        "DC/HALL/rows[0]/row/leaf_planes[0]/plane/leaf_racks[0]/unit/leaf#crossbar,"
        "DC/HALL/rows[0]/row/leaf_planes[0]/plane/leaf_racks[1]/unit/leaf#crossbar"
    )
    with h.temp_workspace("f11_t1_03_") as tmp:
        entry = _stage_reduced_200mw(tmp / "src")
        graph = tmp / "200mw.graph"
        h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], timeout=240), "build reduced 200mw")
        h.verify_built_model_dir(graph)
        shutil.rmtree(entry.parent)
        for flags in (
            ["--reachability", "--routing", "any"],
            ["--reachability", "--routing", "valley-free"],
            ["--articulation-points"],
            ["--bridges"],
            ["--edge-connectivity", ec_pair],
        ):
            res = h.assert_ok(
                h.run_cli(["analyze", str(graph), *flags], source_compile=False, stage_timing=True, timeout=180),
                f"200mw analyze {flags}",
                forbid_flat=True,
                forbid_query_fallback=True,
            )
            h.check(
                "analyze_work placement_listings=0 outside_context_rows=0" in res.stderr.splitlines(),
                f"200mw {flags} listed placements or outside contexts",
            )
            h.check(res.elapsed_s < 30.0, f"reduced 200mw analyze {flags} took {res.elapsed_s:.2f}s")
            m = h.analyze_metrics(res.stdout)
            if "--reachability" in flags:
                # In each plane, each leaf reaches three of four eight-NIC
                # groups by a ranked path. Reaching the fourth requires a
                # second ascent. Unrestricted paths reach all four groups.
                valley = "valley-free" in flags
                required = 2 * (32 * 31 // 2)
                reachable = 2 * (32 * 23 // 2) if valley else required
                h.check(
                    (m.get("pairs_reachable"), m.get("pairs_total")) == (reachable, required),
                    f"200mw {flags} reachability: {m}",
                )
                h.check(m.get("fully_reachable") == (0 if valley else 64), f"200mw {flags} population: {m}")
                if valley:
                    h.check(
                        "DC/HALL/rows[0]/row/racks[0]/unit/computers[0]/unit/nic0 cannot reach "
                        "DC/HALL/rows[1]/row/racks[0]/unit/computers[0]/unit/nic0" in res.stdout,
                        "200mw first unreachable valley-free pair changed",
                    )
            elif "--articulation-points" in flags:
                h.check(m.get("articulation_points", 0) > 0, f"200mw articulation_points: {m}")
                _assert_bounded_first10(res.stdout, "F11-T1-03 AP")
            elif "--bridges" in flags:
                h.check(m.get("bridges_total", 0) > 0, f"200mw bridges: {m}")
                _assert_bounded_first10(res.stdout, "F11-T1-03 bridges")
            elif "--edge-connectivity" in flags:
                h.check(m.get("edge_connectivity") == 2, f"200mw EC mismatch: {m}")


@case(
    "F11-T1-04",
    tier=1,
    features=("F11",),
    title="COMPUTWIN_STAGE_TIMING=1 on reduced 2GW emits analyze_load_seal and creates no query-index",
    requirement="ORIGINAL_REQUEST §R1, PROJECT.md #11",
)
def test_f11_t1_04_stage_timing_and_no_disk_expansion_on_reduced_2gw() -> None:
    with h.temp_workspace("f11_t1_04_") as tmp:
        entry = _stage_reduced_2gw(tmp / "src")
        graph = tmp / "2gw.graph"
        h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], timeout=240), "build reduced 2gw")
        h.verify_built_model_dir(graph)
        before_entries = sorted(p.name for p in graph.rglob("*"))
        res = h.assert_ok(
            h.run_cli(["analyze", str(graph), "--reachability"], source_compile=False, stage_timing=True, timeout=180),
            "analyze stage_timing",
            forbid_flat=True,
            forbid_query_fallback=True,
        )
        after_entries = sorted(p.name for p in graph.rglob("*"))
        h.check(before_entries == after_entries, f"analyze created unexpected files on disk: {set(after_entries) - set(before_entries)}")
        h.check("analyze_load_seal" in res.stderr, f"missing analyze_load_seal stage mark in stderr:\n{res.stderr[:800]}")
        h.check("analyze_loaded_model" in res.stderr, f"missing analyze_loaded_model stage mark in stderr:\n{res.stderr[:800]}")


@case(
    "F11-T1-05",
    tier=1,
    features=("F11",),
    title="Cluster-gated full hyperscale-200mw & hyperscale-2gw analyze RSS and SHA-256 invariance",
    requirement="ORIGINAL_REQUEST §R1, PROJECT.md #11",
    cluster_gated=True,
)
def test_f11_t1_05_cluster_full_200mw_and_2gw_analyze() -> None:
    # Local prerequisites before require_cluster
    for rel in (
        "examples/designs/hyperscale-200mw/design.json",
        "tests/fixtures/verilog/hyperscale-2gw/design.json",
    ):
        p = h.REPO_ROOT / rel
        h.check(p.is_file(), f"missing manifest {rel}")
        doc = json.loads(p.read_text())
        h.check(doc.get("format") == "computwin.design.v1", f"{rel}: bad format {doc.get('format')}")
    k8s_script = h.REPO_ROOT / "deploy/diag/run-k8s-job.sh"
    h.check(k8s_script.is_file(), f"missing {k8s_script}")
    h.assert_ok(h.run_subprocess(["bash", "-n", str(k8s_script)], with_hdl_bin=False), "bash -n run-k8s-job.sh")

    with h.temp_workspace("f11_t1_05_pre_") as tmp:
        entry_200 = _stage_reduced_200mw(tmp / "src200")
        g200 = tmp / "200mw_red.graph"
        h.assert_ok(h.run_cli(["build", str(entry_200), "-o", str(g200)], timeout=240), "build reduced 200mw")
        h.verify_built_model_dir(g200)
        for flags in (["--reachability"], ["--bridges"], ["--articulation-points"]):
            r = h.assert_ok(
                h.run_cli(["analyze", str(g200), *flags], source_compile=False, stage_timing=True, timeout=180),
                f"reduced 200mw {flags}",
                forbid_flat=True,
                forbid_query_fallback=False,
            )
            h.check("analyze_load_seal" in r.stderr and "analyze_loaded_model" in r.stderr, f"missing stage_timing marks on {flags}:\n{r.stderr}")

    h.require_cluster("Full hyperscale-200mw and hyperscale-2gw builds require cluster runner (COMPUTWIN_CLUSTER=1)")

    with h.temp_workspace("f11_t1_05_") as tmp:
        if h.in_cluster_pod():
            targets = (
                (
                    "200mw",
                    h.REPO_ROOT / "examples/designs/hyperscale-200mw/design.v",
                    "DC/HALL/rows[0]/row/leaf_planes[0]/plane/leaf_racks[0]/unit/leaf#crossbar,DC/HALL/rows[0]/row/leaf_planes[0]/plane/leaf_racks[1]/unit/leaf#crossbar",
                ),
                (
                    "2gw",
                    h.REPO_ROOT / "tests/fixtures/verilog/hyperscale-2gw/design.v",
                    "DC/multi_floor/floors[0]/level/halls[0]/hall/rows[0]/row/leaf_racks[0]/rack/groups[0]/group/leaves[0]/leaf#crossbar,DC/multi_floor/floors[0]/level/halls[0]/hall/rows[1]/row/leaf_racks[0]/rack/groups[0]/group/leaves[0]/leaf#crossbar",
                ),
            )
            for name, entry, ec_pair in targets:
                graph = tmp / f"{name}.graph"
                h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], timeout=3600), f"build full {name}")
                h.verify_built_model_dir(graph)
                db_sha = h.sha256_file(graph / "model.sqlite")
                seal_sha = h.sha256_file(graph / "trust/model.sqlite.json")
                for flags, rss_gib in (
                    (["--reachability"], 4.0),
                    (["--articulation-points"], 4.0),
                    (["--bridges"], 7.0),
                    (["--edge-connectivity", ec_pair], 7.0),
                ):
                    res = h.assert_ok(
                        h.run_cli(["analyze", str(graph), *flags], source_compile=False, stage_timing=True, measure_rss=True, timeout=1800),
                        f"full {name} {flags}",
                        forbid_flat=True,
                        forbid_query_fallback=True,
                    )
                    if res.max_rss_bytes is not None:
                        h.check(
                            res.max_rss_bytes < rss_gib * 1024**3,
                            f"full {name} {flags} RSS exceeded {rss_gib} GiB: {res.max_rss_bytes / 1024**3:.2f} GiB",
                        )
                h.check(h.sha256_file(graph / "model.sqlite") == db_sha, f"{name} model.sqlite mutated")
                h.check(h.sha256_file(graph / "trust/model.sqlite.json") == seal_sha, f"{name} seal mutated")
        else:
            out_dir = tmp / "k8s_out"
            script = r"""
set -euo pipefail
cd "$SRC_1"
cargo build --release -p fabric-cli
BIN="$SRC_1/target/release/computwin"
export COMPUTWIN_STAGE_TIMING=1
python3 - <<'PY' "$BIN" "$OUT"
import hashlib, json, os, subprocess, sys
bin_p, out_dir = sys.argv[1], sys.argv[2]
def sha(p):
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for ch in iter(lambda: f.read(65536), b""):
            h.update(ch)
    return h.hexdigest()
results = {}
for name, entry, ec in (
    ("200mw", "examples/designs/hyperscale-200mw/design.v", "DC/HALL/rows[0]/row/leaf_planes[0]/plane/leaf_racks[0]/unit/leaf#crossbar,DC/HALL/rows[0]/row/leaf_planes[0]/plane/leaf_racks[1]/unit/leaf#crossbar"),
    ("2gw", "tests/fixtures/verilog/hyperscale-2gw/design.v", "DC/multi_floor/floors[0]/level/halls[0]/hall/rows[0]/row/leaf_racks[0]/rack/groups[0]/group/leaves[0]/leaf#crossbar,DC/multi_floor/floors[0]/level/halls[0]/hall/rows[1]/row/leaf_racks[0]/rack/groups[0]/group/leaves[0]/leaf#crossbar"),
):
    g = f"/tmp/{name}.graph"
    subprocess.run([bin_p, "build", entry, "-o", g], check=True)
    db_before, seal_before = sha(f"{g}/model.sqlite"), sha(f"{g}/trust/model.sqlite.json")
    env = dict(os.environ, COMPUTWIN_YOSYS="/e2e-native-only/yosys", COMPUTWIN_STAGE_TIMING="1")
    ops = {}
    for op_name, flags in (("reach", ["--reachability"]), ("ap", ["--articulation-points"]), ("bridges", ["--bridges"]), ("ec", ["--edge-connectivity", ec])):
        p = subprocess.run([bin_p, "analyze", g, *flags], env=env, capture_output=True, text=True, check=True)
        assert "flat_fabric_expand" not in p.stderr and "validate_flat_view" not in p.stderr
        assert "query_index_normalized_adjacency" not in p.stderr
        ops[op_name] = {"rc": p.returncode}
    assert sha(f"{g}/model.sqlite") == db_before and sha(f"{g}/trust/model.sqlite.json") == seal_before
    results[name] = ops
with open(f"{out_dir}/f11_t1_05.json", "w") as f:
    json.dump(results, f, indent=2)
PY
"""
            res = h.assert_ok(
                h.run_k8s_job(["HEAD"], script, cpu=32, memory="64Gi", out_dir=out_dir, timeout=7200),
                "k8s full 200mw & 2gw analyze",
            )
            rep_path = out_dir / "f11_t1_05.json"
            h.check(rep_path.is_file(), f"missing {rep_path} from cluster run:\n{res.combined[-1000:]}")
            rep = json.loads(rep_path.read_text())
            h.check("200mw" in rep and "2gw" in rep, f"incomplete cluster report: {rep}")
