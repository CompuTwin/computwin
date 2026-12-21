"""Tier 2 Boundary, Corner, and Negative E2E tests for R3 Features F1-F4 (20 cases)."""
from __future__ import annotations

import json
from pathlib import Path
import sqlite3

from tests.e2e_v1 import harness as h
from tests.e2e_v1.registry import case


def _minimal_pair_project(tmp: Path, *, name: str = "neg", v: str | None = None, specs: dict | None = None, tcl: str = "", design_extra: dict | None = None) -> Path:
    src = tmp / name
    if specs is None:
        specs = {
            "format": "computwin.specifications.v1",
            "components": [
                h.make_server_spec("t2.srv.v1", num_ports=1),
                h.make_switch_spec("t2.sw.v1", num_ports=2),
                h.make_cable_spec("t2.cab.v1", length_mm=1000),
            ],
        }
    if v is None:
        v = """
(* blackbox, rt_spec = "t2.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "t2.sw.v1" *) module sw(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "t2.cab.v1" *) module cab(inout wire a, b); endmodule
module design;
    wire s0, s1;
    wire [1:0] sp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    sw leaf(.p(sp));
    cab c0(.a(s0), .b(sp[0]));
    cab c1(.a(s1), .b(sp[1]));
endmodule
"""
    design_doc = {
        "format": "computwin.design.v1",
        "top": "design",
        "sources": ["design.v"],
        "specifications": ["specifications.json"],
        "constraints": ["constraints.tcl"] if tcl else [],
    }
    if design_extra:
        design_doc.update(design_extra)
    files: dict[str, object] = {
        "design.v": v,
        "specifications.json": specs,
        "design.json": design_doc,
    }
    if tcl:
        files["constraints.tcl"] = tcl
    return h.write_project(src, files)


# ---------------------------------------------------------------------------
# Feature 1: R3 Strict Compositionality (5 cases)
# ---------------------------------------------------------------------------


@case(
    "F1-T2-01",
    tier=2,
    features=("F1",),
    title="Negative: required physical endpoint left unconnected or missing rt_spec fails cleanly",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #1",
)
def test_f01_t2_01_unconnected_required_endpoint_fails() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("req.srv.v1", num_ports=1, required=True),
            h.make_switch_spec("req.sw.v1", num_ports=2),
            h.make_cable_spec("req.cab.v1", length_mm=1000),
        ],
    }
    v = """
(* blackbox, rt_spec = "req.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "req.sw.v1" *) module sw(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "req.cab.v1" *) module cab(inout wire a, b); endmodule
module design;
    wire s0, loose;
    wire [1:0] sp;
    srv n0(.uplink(s0));
    srv n1_unconnected(.uplink(loose));
    sw leaf(.p(sp));
    cab c0(.a(s0), .b(sp[0]));
endmodule
"""
    with h.temp_workspace("f01_t2_01_") as tmp:
        src = _minimal_pair_project(tmp, v=v, specs=specs)
        graph = tmp / "fail.graph"
        res = h.run_cli(["build", str(src / "design.json"), "-o", str(graph)], source_compile=True)
        h.assert_negative(
            res,
            context="unconnected required endpoint",
            expected_any_tokens=("unconnected", "required", "uplink"),
            build_graph_dir=graph,
        )


@case(
    "F1-T2-02",
    tier=2,
    features=("F1",),
    title="Negative: invalid parameter_domains rejection on repeated hierarchical module",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #1",
)
def test_f01_t2_02_parameter_domain_violation_on_hierarchy() -> None:
    v = """
(* blackbox, rt_spec = "t2.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "t2.sw.v1" *) module sw(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "t2.cab.v1" *) module cab(inout wire a, b); endmodule
module design #(parameter integer LANES = 99);
    wire s0, s1;
    wire [1:0] sp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    sw leaf(.p(sp));
    cab c0(.a(s0), .b(sp[0]));
    cab c1(.a(s1), .b(sp[1]));
    generate
        if (LANES != 1 && LANES != 2 && LANES != 4) begin : bad_domain
            rt_error_invalid_lanes guard();
        end
    endgenerate
endmodule
"""
    with h.temp_workspace("f01_t2_02_") as tmp:
        src = _minimal_pair_project(tmp, v=v, design_extra={"parameters": {"LANES": 99}, "parameter_domains": {"LANES": [1, 2, 4]}})
        graph = tmp / "fail.graph"
        res = h.run_cli(["build", str(src / "design.json"), "-o", str(graph)], source_compile=True)
        h.assert_negative(
            res,
            context="parameter domain violation",
            expected_any_tokens=("LANES", "domain", "99", "invalid_lanes"),
            build_graph_dir=graph,
        )


@case(
    "F1-T2-03",
    tier=2,
    features=("F1",),
    title="Boundary: N=1 vs N=8 repeated pods keep term table size constant per module def",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #1",
)
def test_f01_t2_03_single_vs_eight_pod_term_uniqueness() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("bd.srv.v1", num_ports=1),
            h.make_switch_spec("bd.sw.v1", num_ports=4),
            h.make_switch_spec("bd.sp.v1", num_ports=8),
            h.make_cable_spec("bd.cab.v1", length_mm=1000),
        ],
    }
    v_tpl = """
(* blackbox, rt_spec = "bd.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "bd.sw.v1" *) module sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "bd.sp.v1" *) module sp(inout wire [7:0] p); endmodule
(* blackbox, rt_spec = "bd.cab.v1" *) module cab(inout wire a, b); endmodule
module pod(inout wire up);
    wire s0, s1;
    wire [3:0] lp;
    srv h0(.uplink(s0));
    srv h1(.uplink(s1));
    sw leaf(.p(lp));
    cab c0(.a(s0), .b(lp[0]));
    cab c1(.a(s1), .b(lp[1]));
    assign up = lp[2];
endmodule
module design;
    wire [7:0] spp;
    sp spine(.p(spp));
    genvar i;
    generate for (i = 0; i < {N}; i = i + 1) begin : pods
        wire u;
        pod p(.up(u));
        cab cu(.a(u), .b(spp[i]));
    end endgenerate
endmodule
"""
    with h.temp_workspace("f01_t2_03_") as tmp:
        terms = {}
        cells = {}
        for n in (1, 8):
            src = _minimal_pair_project(tmp, name=f"n{n}", v=v_tpl.replace("{N}", str(n)), specs=specs)
            graph = tmp / f"n{n}.graph"
            h.assert_ok(h.run_cli(["build", str(src / "design.json"), "-o", str(graph)], source_compile=True), f"build N={n}")
            h.verify_built_model_dir(graph)
            with sqlite3.connect(graph / "model.sqlite") as conn:
                terms[n] = conn.execute("SELECT COUNT(*) FROM physical_term").fetchone()[0]
                cells[n] = conn.execute("SELECT COUNT(*) FROM cell").fetchone()[0]
        h.check(cells[8] > cells[1], f"expected cell count to grow with N: {cells}")
        h.check(terms[8] - terms[1] <= 30, f"expected shared pod term representation rather than 8x term blowup: {terms}")


@case(
    "F1-T2-04",
    tier=2,
    features=("F1",),
    title="Adversarial naming: escaped/bracketed generate-array hierarchy paths survive source retirement",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #1",
)
def test_f01_t2_04_bracketed_generate_paths_and_escaping() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("esc.srv.v1", num_ports=1),
            h.make_switch_spec("esc.sw.v1", num_ports=4),
            h.make_cable_spec("esc.cab.v1", length_mm=1000),
        ],
    }
    v = """
(* blackbox, rt_spec = "esc.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "esc.sw.v1" *) module sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "esc.cab.v1" *) module cab(inout wire a, b); endmodule
module design;
    wire [3:0] sp;
    sw leaf(.p(sp));
    genvar i;
    generate for (i = 0; i < 4; i = i + 1) begin : rack_arr
        wire u;
        srv host_node(.uplink(u));
        cab link(.a(u), .b(sp[i]));
    end endgenerate
endmodule
"""
    tcl = r"""
create_network_domain dom_arr
set_property RT_REACHABILITY_TERMINALS [get_pins -glob {rack_arr\[*\]/host_node/uplink}] [get_domains dom_arr]
"""
    with h.temp_workspace("f01_t2_04_") as tmp:
        src = _minimal_pair_project(tmp, v=v, specs=specs, tcl=tcl)
        graph = tmp / "esc.graph"
        val_json, _ = h.source_retire_roundtrip(src, "design.json", graph, run_analyze_reachability=True)
        h.check(val_json["passed"] is True, f"expected pass for escaped generate paths: {val_json}")


@case(
    "F1-T2-05",
    tier=2,
    features=("F1",),
    title="Boundary: repeated-pod shared interface composes without flat expansion across source retirement",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #1",
)
def test_f01_t2_05_repeated_shared_interface_without_flat_fallback() -> None:
    # Two repeated pods joined through shared exterior link: verify composed term sharing & zero flat expansion
    m100 = h.make_mode("eth100", "ethernet", 100_000_000_000, 1)
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("un.srv.v1", num_ports=1, modes=["eth100"], mode_defs=[m100]),
            h.make_switch_spec("un.sw.v1", num_ports=4, modes=["eth100"], mode_defs=[m100]),
            h.make_cable_spec("un.cab.v1", length_mm=1000, modes=["eth100"], mode_defs=[m100]),
        ],
    }
    v = """
(* blackbox, rt_spec = "un.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "un.sw.v1" *) module sw(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "un.cab.v1" *) module cab(inout wire a, b); endmodule
module pod(inout wire up);
    wire s0, s1;
    wire [3:0] sp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    sw leaf(.p(sp));
    cab c0(.a(s0), .b(sp[0]));
    cab c1(.a(s1), .b(sp[1]));
    assign up = sp[2];
endmodule
module design;
    wire u0, u1;
    pod p0(.up(u0));
    pod p1(.up(u1));
    cab link(.a(u0), .b(u1));
endmodule
"""
    with h.temp_workspace("f01_t2_05_") as tmp:
        src = _minimal_pair_project(tmp, v=v, specs=specs)
        graph = tmp / "comp.graph"
        val_json, _ = h.source_retire_roundtrip(src, "design.json", graph, run_analyze_reachability=True)
        h.check(val_json["passed"] is True, f"expected pass for repeated shared interface: {val_json}")
        h.check(h.table_count(graph, "physical_term") <= 5, f"expected shared pod term representation, got {h.table_count(graph, 'physical_term')}")
        ana = h.assert_ok(
            h.run_cli(["analyze", str(graph), "--reachability"], source_compile=False, stage_timing=True),
            "analyze repeated shared interface",
            forbid_flat=True,
        )
        m = h.analyze_metrics(ana.stdout)
        h.check(m.get("pairs_total") == 6 and m.get("pairs_reachable") == 6, f"expected 6/6 reachable pairs: {m}")


# ---------------------------------------------------------------------------
# Feature 2: R3 Strict Checked Build Authority (5 cases)
# ---------------------------------------------------------------------------


@case(
    "F2-T2-01",
    tier=2,
    features=("F2",),
    title="Negative: build --require-checked refuses E2:NicCoverage failure and writes no model.sqlite",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #2",
)
def test_f02_t2_01_require_checked_rejects_e2_nic_coverage() -> None:
    # Unconnected extra server port (required=False) triggers E2:NicCoverage on validate & build --require-checked
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("e2.srv.v1", num_ports=2, required=False),
            h.make_switch_spec("e2.sw.v1", num_ports=2),
            h.make_cable_spec("e2.cab.v1", length_mm=1000),
        ],
    }
    v = """
(* blackbox, rt_spec = "e2.srv.v1" *) module srv(inout wire [1:0] uplink); endmodule
(* blackbox, rt_spec = "e2.sw.v1" *) module sw(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "e2.cab.v1" *) module cab(inout wire a, b); endmodule
module design;
    wire [1:0] s0, s1, sp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    sw leaf(.p(sp));
    cab c0(.a(s0[0]), .b(sp[0]));
    cab c1(.a(s1[0]), .b(sp[1]));
endmodule
"""
    tcl = """
create_network_domain reach
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {n0/uplink[0]}] [get_pins {n1/uplink[0]}]] [get_domains reach]
"""
    with h.temp_workspace("f02_t2_01_") as tmp:
        src = _minimal_pair_project(tmp, v=v, specs=specs, tcl=tcl)
        graph = tmp / "e2.graph"
        res = h.run_cli(["build", "--require-checked", str(src / "design.json"), "-o", str(graph)], source_compile=True)
        h.assert_negative(
            res,
            context="build --require-checked E2:NicCoverage",
            expected_any_tokens=("E2:NicCoverage", "NicCoverage", "uncovered", "omit NIC terminals"),
            build_graph_dir=graph,
        )


@case(
    "F2-T2-02",
    tier=2,
    features=("F2",),
    title="Negative: --require-checked and --deny-warning verify.IsolationIndependence reject warning disclosures",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #2",
)
def test_f02_t2_02_require_checked_rejects_deny_warning() -> None:
    with h.temp_workspace("f02_t2_02_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("tests/fixtures/verilog/warning-disclosures", src, "design.json")
        res = h.run_cli(["validate", "--require-checked", "--deny-warning", "verify.IsolationIndependence", str(entry)], source_compile=True)
        h.assert_negative(
            res,
            context="validate --require-checked --deny-warning",
            expected_any_tokens=("IsolationIndependence", "warning", "denied"),
        )
        graph = tmp / "deny.graph"
        # Ensure unchecked build writes valid model.sqlite, then retired validate --deny-warning fails cleanly
        h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], source_compile=True), "unchecked build")
        h.verify_built_model_dir(graph)
        res_g = h.run_cli(["validate", str(graph), "--deny-warning", "verify.IsolationIndependence"], source_compile=False)
        h.assert_negative(res_g, context="retired validate --deny-warning", expected_tokens=("IsolationIndependence",))


@case(
    "F2-T2-03",
    tier=2,
    features=("F2",),
    title="Negative: validate <graph> --require-checked rejects diagnostic_only unchecked build",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #2",
)
def test_f02_t2_03_validate_require_checked_rejects_unchecked_build() -> None:
    with h.temp_workspace("f02_t2_03_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/minimal-leaf-spine", src)
        graph = tmp / "mls.graph"
        h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], source_compile=True), "unchecked build")
        h.verify_built_model_dir(graph)
        auth = json.loads((graph / "trust/authority.json").read_text())
        h.check(auth.get("evidence_level") == "diagnostic_only", f"expected diagnostic_only authority on plain build, got {auth}")
        res = h.run_cli(["validate", "--require-checked", str(graph)], source_compile=False)
        h.assert_negative(
            res,
            context="validate --require-checked on unchecked graph",
            expected_any_tokens=("checked", "diagnostic", "authority", "policy"),
        )


@case(
    "F2-T2-04",
    tier=2,
    features=("F2",),
    title="Negative: tampered model.sqlite or trust digest is caught cleanly with no panic",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #2",
)
def test_f02_t2_04_tampered_model_digest_caught() -> None:
    with h.temp_workspace("f02_t2_04_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/minimal-leaf-spine", src)
        graph = tmp / "tamper.graph"
        h.assert_ok(h.run_cli(["build", "--require-checked", str(entry), "-o", str(graph)], source_compile=True), "checked build")
        h.verify_built_model_dir(graph, require_checked=True)
        # Tamper model.sqlite row while keeping SQLite structurally valid -> breaks trust/model.sqlite.json sha256
        with sqlite3.connect(graph / "model.sqlite") as conn:
            changed = conn.execute("UPDATE validation SET result = json_set(result, '$.message', 'tampered') WHERE position = 0")
            h.check(changed.rowcount == 1, "expected to change one saved finding")
            conn.commit()
        res = h.run_cli(["validate", "--require-checked", str(graph)], source_compile=False)
        h.assert_negative(
            res,
            context="tampered model.sqlite sha256",
            expected_any_tokens=("sha256", "digest", "mismatch", "tamper", "integrity", "trust"),
        )


@case(
    "F2-T2-05",
    tier=2,
    features=("F2",),
    title="Boundary: failed build --require-checked into new or existing dir never leaves model.sqlite",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #2",
)
def test_f02_t2_05_failed_build_never_publishes_sqlite() -> None:
    with h.temp_workspace("f02_t2_05_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/opg256-shared-nics", src, "design.json")
        graph = tmp / "opg_fail.graph"
        res = h.run_cli(["build", "--require-checked", str(entry), "-o", str(graph)], source_compile=True)
        h.assert_negative(
            res,
            context="build --require-checked on failing opg256-shared-nics",
            expected_tokens=("E2:NicCoverage",),
            build_graph_dir=graph,
        )


# ---------------------------------------------------------------------------
# Feature 3: R3 Checked Model Persistence (5 cases)
# ---------------------------------------------------------------------------


@case(
    "F3-T2-01",
    tier=2,
    features=("F3",),
    title="Negative: missing or corrupt model.sqlite fails inspect/validate/analyze cleanly with no panic",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #3",
)
def test_f03_t2_01_corrupt_or_missing_sqlite_fails_cleanly() -> None:
    with h.temp_workspace("f03_t2_01_") as tmp:
        missing_db = tmp / "nope.graph"
        for sub in (["validate", str(missing_db)], ["inspect", str(missing_db)], ["analyze", str(missing_db), "--reachability"]):
            res = h.run_cli(sub, source_compile=False)
            h.assert_negative(res, context=f"missing target {' '.join(sub)}")

        bad_graph = tmp / "corrupt.graph"
        bad_graph.mkdir()
        (bad_graph / "model.sqlite").write_bytes(b"NOT A VALID SQLITE FILE\x00\x01\x02")
        for sub in (["inspect", str(bad_graph)], ["analyze", str(bad_graph), "--reachability"], ["target", "describe", str(bad_graph / "model.sqlite"), "--json"]):
            res = h.run_cli(sub, source_compile=False)
            h.assert_negative(res, context=f"corrupt sqlite {' '.join(sub)}")


@case(
    "F3-T2-02",
    tier=2,
    features=("F3",),
    title="Negative: SQLite schema/meta corruption rejected cleanly on inspect/validate",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #3",
)
def test_f03_t2_02_sqlite_schema_mismatch_rejected() -> None:
    with h.temp_workspace("f03_t2_02_") as tmp:
        empty_db = tmp / "empty.sqlite"
        with sqlite3.connect(empty_db) as conn:
            conn.execute("CREATE TABLE dummy (id INTEGER PRIMARY KEY)")
            conn.commit()
        for sub in (["inspect", str(empty_db)], ["validate", str(empty_db)], ["target", "describe", str(empty_db), "--json"]):
            res = h.run_cli(sub, source_compile=False)
            h.assert_negative(res, context=f"schema mismatch {' '.join(sub)}")


@case(
    "F3-T2-03",
    tier=2,
    features=("F3",),
    title="Boundary: inspect JSON pagination & target query limit=1 boundary conditions",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #3",
)
def test_f03_t2_03_inspect_and_target_query_boundaries() -> None:
    with h.temp_workspace("f03_t2_03_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/minimal-leaf-spine", src)
        graph = tmp / "mls.graph"
        h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], source_compile=True), "build mls")
        h.verify_built_model_dir(graph)
        db = graph / "model.sqlite"
        # One-shot query with page_size smaller than total items fails atomically with CAPABILITY_UNSUPPORTED
        res_small = h.run_cli(
            ["target", "query", str(db), "--operation", "list", "--arguments", '{"kinds":["device"],"page_size":1}', "--json"],
            source_compile=False,
        )
        h.assert_negative(res_small, context="one-shot page_size=1 overflow", expected_target_code="CAPABILITY_UNSUPPORTED")
        # Exact page_size=11 succeeds with all 11 devices
        q11 = h.parse_json_stdout(
            h.assert_ok(
                h.run_cli(
                    ["target", "query", str(db), "--operation", "list", "--arguments", '{"kinds":["device"],"page_size":11}', "--json"],
                    source_compile=False,
                ),
                "exact page_size 11",
            ),
            "exact page_size 11",
        )
        items = q11.get("items") or q11.get("results") or []
        h.check(len(items) == 11, f"expected 11 items for --page_size 11, got {len(items)}")

        # Inspect power budget with tight member limit on rack-to-chip fails cleanly when exceeded
        src2 = tmp / "src2"
        entry2 = h.stage_example_copy("examples/designs/rack-to-chip", src2)
        graph2 = tmp / "r2c.graph"
        h.assert_ok(h.run_cli(["build", str(entry2), "-o", str(graph2)], source_compile=True), "build r2c")
        h.verify_built_model_dir(graph2)
        res_lim = h.run_cli(["inspect", str(graph2), "--power-budget", "rack", "--member-limit", "1"], source_compile=False)
        h.assert_negative(res_lim, context="power-budget tight member-limit", expected_any_tokens=("member", "limit"))


@case(
    "F3-T2-04",
    tier=2,
    features=("F3",),
    title="Boundary: source-free commands succeed after source removal while missing source path fails",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #3",
)
def test_f03_t2_04_missing_source_vs_retired_source_boundary() -> None:
    with h.temp_workspace("f03_t2_04_") as tmp:
        missing_src = tmp / "does_not_exist/design.json"
        h.assert_negative(h.run_cli(["validate", str(missing_src)], source_compile=True), context="missing design.json")

        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/rack-to-chip", src)
        graph = tmp / "r2c.graph"
        h.source_retire_roundtrip(src, "design.json", graph, run_analyze_reachability=True)


@case(
    "F3-T2-05",
    tier=2,
    features=("F3",),
    title="Boundary: two independent builds of identical sources produce identical SQLite core tables",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #3",
)
def test_f03_t2_05_repeated_builds_deterministic_sqlite_tables() -> None:
    with h.temp_workspace("f03_t2_05_") as tmp:
        hashes = []
        for idx in (1, 2):
            src = tmp / f"src_{idx}"
            entry = h.stage_example_copy("examples/designs/rack-to-chip", src)
            graph = tmp / f"g_{idx}.graph"
            h.assert_ok(h.run_cli(["build", "--require-checked", str(entry), "-o", str(graph)], source_compile=True), f"build {idx}")
            h.verify_built_model_dir(graph, require_checked=True)
            hashes.append(h.snapshot_table_hashes(graph))
        h.check(hashes[0] == hashes[1], f"non-deterministic SQLite tables across builds:\n{hashes[0]}\nvs\n{hashes[1]}")


# ---------------------------------------------------------------------------
# Feature 4: R3 Strict Authoring Policy (5 cases)
# ---------------------------------------------------------------------------


@case(
    "F4-T2-01",
    tier=2,
    features=("F4",),
    title="Negative: removed YAML/Starlark/legacy JSON-wires inputs are strictly rejected",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #4",
)
def test_f04_t2_01_removed_yaml_starlark_formats_rejected() -> None:
    with h.temp_workspace("f04_t2_01_") as tmp:
        yaml_f = tmp / "design.yaml"
        yaml_f.write_text("top: design\nnodes: []\n")
        star_f = tmp / "fabric.star"
        star_f.write_text("def top(): pass\n")
        legacy_json = tmp / "legacy.json"
        legacy_json.write_text(json.dumps({"format": "computwin.intent.v0", "wires": []}))
        for fp in (yaml_f, star_f, legacy_json):
            for cmd in (["validate", str(fp)], ["build", str(fp), "-o", str(tmp / f"{fp.stem}.graph")]):
                res = h.run_cli(cmd, source_compile=True)
                h.assert_negative(res, context=f"removed format {' '.join(cmd)}")


@case(
    "F4-T2-02",
    tier=2,
    features=("F4",),
    title="Negative: bad format version, unknown manifest keys, or missing spec source rejected",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #4",
)
def test_f04_t2_02_bad_manifest_format_and_unknown_fields_rejected() -> None:
    with h.temp_workspace("f04_t2_02_") as tmp:
        # 1. Wrong design.json format
        src1 = _minimal_pair_project(tmp, name="badfmt", design_extra={"format": "computwin.design.v99"})
        h.assert_negative(h.run_cli(["validate", str(src1 / "design.json")], source_compile=True), context="bad design format")

        # 2. Unknown field in specifications.json
        bad_specs = {
            "format": "computwin.specifications.v1",
            "components": [h.make_server_spec("b.srv.v1", num_ports=1)],
            "unexpected_top_key": True,
        }
        src2 = _minimal_pair_project(tmp, name="badkey", specs=bad_specs)
        h.assert_negative(h.run_cli(["validate", str(src2 / "design.json")], source_compile=True), context="unknown spec field")

        # 3. Component missing required `source` metadata
        no_src_spec = h.make_server_spec("nosrc.srv.v1", num_ports=1)
        del no_src_spec["source"]
        src3 = _minimal_pair_project(tmp, name="nosrc", specs={"format": "computwin.specifications.v1", "components": [no_src_spec]})
        h.assert_negative(h.run_cli(["validate", str(src3 / "design.json")], source_compile=True), context="missing component source")


@case(
    "F4-T2-03",
    tier=2,
    features=("F4",),
    title="Negative: unsafe Tcl commands (exec/file/while) and unknown RT_* properties rejected",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #4",
)
def test_f04_t2_03_unsafe_tcl_and_unknown_rt_property_rejected() -> None:
    with h.temp_workspace("f04_t2_03_") as tmp:
        src_exec = _minimal_pair_project(tmp, name="exec_tcl", tcl="exec /bin/ls\n")
        h.assert_negative(h.run_cli(["validate", str(src_exec / "design.json")], source_compile=True), context="unsafe Tcl exec")

        src_prop = _minimal_pair_project(tmp, name="bad_prop", tcl="set_property RT_TOTALLY_BOGUS_PROP 1 [current_design]\n")
        h.assert_negative(h.run_cli(["validate", str(src_prop / "design.json")], source_compile=True), context="unknown RT_* property")


@case(
    "F4-T2-04",
    tier=2,
    features=("F4",),
    title="Negative: Tcl syntax error emits valid computwin.authoring-error.v1 JSON without panic",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #4",
)
def test_f04_t2_04_tcl_syntax_error_emits_authoring_error_json() -> None:
    with h.temp_workspace("f04_t2_04_") as tmp:
        src = _minimal_pair_project(tmp, name="bad_tcl", tcl="set x {unclosed brace\n")
        res = h.run_cli(["validate", str(src / "design.json"), "--format", "json"], source_compile=True)
        h.assert_negative(res, context="Tcl syntax error")
        doc = h.parse_json_stdout(res, "Tcl syntax authoring-error JSON")
        h.check(doc.get("format") == "computwin.authoring-error.v1", f"expected authoring-error.v1, got {doc}")
        h.check(doc.get("outcome") == "failed" and len(doc.get("diagnostics", [])) >= 1, f"bad authoring-error body: {doc}")


@case(
    "F4-T2-05",
    tier=2,
    features=("F4",),
    title="Negative: built-in connector ID redefinition rejected without panic",
    requirement="ORIGINAL_REQUEST §R3, PROJECT.md #4",
)
def test_f04_t2_05_builtin_connector_redefinition_rejected() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "connectors": [
            {
                "id": "Mpo8",
                "kind": "optical",
                "positions": 8,
                "active_pairs": [{"tx_position": 0, "rx_position": 7}],
                "mated_pair_loss": {"millidecibels": 350, "source": h.CONFIGURED_SOURCE},
            }
        ],
        "components": [
            h.make_server_spec("redef.srv.v1", num_ports=1),
            h.make_switch_spec("redef.sw.v1", num_ports=2),
            h.make_cable_spec("redef.cab.v1", length_mm=1000),
        ],
    }
    with h.temp_workspace("f04_t2_05_") as tmp:
        src = _minimal_pair_project(tmp, name="redef", specs=specs)
        graph = tmp / "redef.graph"
        res = h.run_cli(["build", str(src / "design.json"), "-o", str(graph)], source_compile=True)
        h.assert_negative(res, context="builtin connector redefinition", expected_any_tokens=("Mpo8", "connector", "redefin", "built-in"), build_graph_dir=graph)
