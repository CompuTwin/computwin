"""Tier 2 Boundary, Corner, and Negative E2E tests for R4 & R5 Features F12-F17 (31 cases)."""
from __future__ import annotations

import json
from pathlib import Path
import re
import shutil
import sqlite3
import stat
import sys

from tests.e2e_v1 import harness as h
from tests.e2e_v1.registry import Registry, case
from tests.e2e_v1.test_tier1_r4_f12_f17 import _dod7_required_docs, _scan_doc_retired_drift


def _python3_bin() -> str:
    return shutil.which("python3") or sys.executable


def _copy_topologies_local(src_dir: Path) -> Path:
    """Copy repo libraries/topologies into src_dir/local_topos and rewrite design.json library_dirs."""
    local_topo = src_dir / "local_topos"
    shutil.copytree(h.REPO_ROOT / "libraries/topologies", local_topo)
    manifest = src_dir / "design.json"
    doc = json.loads(manifest.read_text())
    doc["library_dirs"] = [
        local_topo.name if d == "bundled:libraries/topologies" else d
        for d in doc.get("library_dirs", [])
    ]
    manifest.write_text(json.dumps(doc, indent=2) + "\n")
    return local_topo


# ---------------------------------------------------------------------------
# Feature 12: R4 (1318) Meta F16 Historical Budget Attribution (5 cases)
# ---------------------------------------------------------------------------


@case(
    "F12-T2-01",
    tier=2,
    features=("F12",),
    title="Negative: meta-f16-inspired with constraint_commands: 1 fails cleanly with zero panic and no model.sqlite",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #12",
)
def test_f12_t2_01_meta_f16_tight_command_budget_fails_cleanly() -> None:
    with h.temp_workspace("f12_t2_01_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/meta-f16-inspired", src, "design.json")
        doc = json.loads(entry.read_text())
        doc["resource_budgets"] = {"constraint_commands": 1}
        entry.write_text(json.dumps(doc, indent=2) + "\n")
        graph = tmp / "fail.graph"
        res = h.run_cli(["build", str(entry), "-o", str(graph)], source_compile=True)
        h.assert_negative(
            res,
            context="meta-f16 constraint_commands=1 exceeded",
            expected_any_tokens=("budget", "command", "resource_limit", "1"),
            build_graph_dir=graph,
        )


@case(
    "F12-T2-02",
    tier=2,
    features=("F12",),
    title="Boundary: corpus-shards.json memory/CPU/worker positive invariants & unique shard names",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #12",
)
def test_f12_t2_02_corpus_shards_positive_budgets() -> None:
    shards_doc = json.loads((h.REPO_ROOT / "tests/verilog/oracles/corpus-shards.json").read_text())
    names = set()
    for shard in shards_doc["shards"]:
        n = shard["name"]
        h.check(n not in names, f"duplicate shard name: {n}")
        names.add(n)
        h.check(shard.get("cpus", 0) >= 1 and shard.get("seconds", 0) > 0, f"invalid shard cpu/seconds on {n}")
        h.check(shard.get("peak_gb", 0) > 0, f"invalid peak_gb on {n}")
        h.check(len(shard.get("designs", [])) >= 1, f"empty designs list on shard {n}")


@case(
    "F12-T2-03",
    tier=2,
    features=("F12",),
    title="Negative: severed link defect in meta-f16-inspired copy caught without publishing model.sqlite",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #12",
)
def test_f12_t2_03_meta_f16_severed_link_caught() -> None:
    with h.temp_workspace("f12_t2_03_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/meta-f16-inspired", src, "design.json")
        local_topo = _copy_topologies_local(src)
        mutated = False
        for vf in sorted(local_topo.glob("*.v")):
            txt = vf.read_text()
            if "rt_meta_f16_datacenter" in txt and "rt_meta_f16_fiber" in txt:
                lines = txt.splitlines()
                new_lines = []
                for ln in lines:
                    if not mutated and "rt_meta_f16_fiber" in ln and "(" in ln and ";" in ln:
                        new_lines.append("// MUTATED SEVERED: " + ln)
                        mutated = True
                    else:
                        new_lines.append(ln)
                vf.write_text("\n".join(new_lines) + "\n")
                break
        h.check(mutated, "failed to sever rt_fiber in meta-f16 topology")
        graph = tmp / "fail.graph"
        res = h.run_cli(["build", "--require-checked", str(entry), "-o", str(graph)], source_compile=True)
        h.assert_negative(res, context="meta-f16 severed link defect", build_graph_dir=graph)


@case(
    "F12-T2-04",
    tier=2,
    features=("F12",),
    title="Boundary: meta-f16-inspired tight vs stock budget model.sqlite table-hash & target describe parity",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #12",
)
def test_f12_t2_04_meta_f16_budget_sqlite_and_describe_parity() -> None:
    with h.temp_workspace("f12_t2_04_") as tmp:
        hashes = []
        descs = []
        for label, cmds in (("stock", 200_000), ("tight", 5_000)):
            src = tmp / f"src_{label}"
            entry = h.stage_example_copy("examples/designs/meta-f16-inspired", src, "design.json")
            doc = json.loads(entry.read_text())
            doc["resource_budgets"] = {
                "elaboration_seconds": 120,
                "constraint_seconds": 120,
                "constraint_commands": cmds,
                "resolution_seconds": 120,
            }
            entry.write_text(json.dumps(doc, indent=2) + "\n")
            graph = tmp / f"g_{label}.graph"
            h.assert_ok(h.run_cli(["build", "--require-checked", str(entry), "-o", str(graph)], source_compile=True), f"build {label}")
            h.verify_built_model_dir(graph, require_checked=True)
            hashes.append(h.snapshot_table_hashes(graph, exclude_tables=("source_artifact",)))
            d = h.parse_json_stdout(
                h.assert_ok(h.run_cli(["target", "describe", str(graph / "model.sqlite"), "--json"], source_compile=False), f"describe {label}"),
                f"describe {label}",
            )
            d.pop("model_id", None)
            descs.append(d)
        h.check(hashes[0] == hashes[1], "meta-f16 normalized SQLite tables differed across budgets")
        h.check(descs[0].get("counts") == descs[1].get("counts"), f"target describe counts mismatch: {descs}")


@case(
    "F12-T2-05",
    tier=2,
    features=("F12",),
    title="Boundary: meta-f16-inspired source-retired target session & valley-free analyze without flat fallback",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #12",
)
def test_f12_t2_05_meta_f16_retired_target_session_and_valley_free() -> None:
    with h.temp_workspace("f12_t2_05_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/meta-f16-inspired", src, "design.json")
        graph = tmp / "mf16.graph"
        h.assert_ok(h.run_cli(["build", "--require-checked", str(entry), "-o", str(graph)], source_compile=True), "build meta-f16")
        h.verify_built_model_dir(graph, require_checked=True)
        shutil.rmtree(src)
        db = graph / "model.sqlite"
        devs = h.target_session_list_all(db, kinds=["device"], page_size=500)
        h.check(len(devs) > 0, "expected devices in meta-f16 target session")
        vf = h.assert_ok(
            h.run_cli(["analyze", str(db), "--reachability", "--routing", "valley-free"], source_compile=False, stage_timing=True),
            "meta-f16 valley-free",
            forbid_flat=True,
            forbid_query_fallback=True,
        )
        m = h.analyze_metrics(vf.stdout)
        h.check(m.get("pairs_total", 0) > 0 and m.get("pairs_reachable") == m.get("pairs_total"), f"meta-f16 valley-free mismatch: {m}")


# ---------------------------------------------------------------------------
# Feature 13: R4 (1704) Summit Hop Runtime Variance Attribution (5 cases)
# ---------------------------------------------------------------------------


@case(
    "F13-T2-01",
    tier=2,
    features=("F13",),
    title="Negative: severed link defect in showcase-summit copy fails cleanly without publishing model.sqlite",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #13",
)
def test_f13_t2_01_showcase_summit_severed_link_fails() -> None:
    with h.temp_workspace("f13_t2_01_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/showcase-summit", src, "design.json")
        local_topo = _copy_topologies_local(src)
        mutated = False
        for vf in sorted(local_topo.glob("*.v")):
            txt = vf.read_text()
            if "rt_scl_planar_datacenter" in txt and "rt_scl_fiber" in txt:
                lines = txt.splitlines()
                new_lines = []
                for ln in lines:
                    if not mutated and "rt_scl_fiber" in ln and "leaf_up[c]" in ln and ";" in ln:
                        new_lines.append("// MUTATED SEVERED: " + ln)
                        mutated = True
                    else:
                        new_lines.append(ln)
                vf.write_text("\n".join(new_lines) + "\n")
                break
        h.check(mutated, "failed to sever rt_fiber in showcase-summit topology")
        graph = tmp / "fail.graph"
        res = h.run_cli(["build", "--require-checked", str(entry), "-o", str(graph)], source_compile=True)
        h.assert_negative(res, context="showcase-summit severed link", build_graph_dir=graph)


@case(
    "F13-T2-02",
    tier=2,
    features=("F13",),
    title="Negative: showcase-summit with impossible RT_MAX_HOP_COUNT 1 fails cleanly with no model.sqlite",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #13",
)
def test_f13_t2_02_showcase_summit_impossible_hop_count_fails() -> None:
    with h.temp_workspace("f13_t2_02_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/showcase-summit", src, "design.json")
        tcl = src / "constraints.tcl"
        tcl.write_text(
            tcl.read_text()
            + "\nset_property RT_MAX_HOP_COUNT 1 [get_domains -glob *]\n"
        )
        graph = tmp / "fail.graph"
        res = h.run_cli(["build", "--require-checked", str(entry), "-o", str(graph)], source_compile=True)
        h.assert_negative(
            res,
            context="showcase-summit RT_MAX_HOP_COUNT 1",
            expected_any_tokens=("hop", "1", "exceed", "bound"),
            build_graph_dir=graph,
        )


@case(
    "F13-T2-03",
    tier=2,
    features=("F13",),
    title="Boundary: showcase-summit analyze --edge-connectivity & trace across spine tier",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #13",
)
def test_f13_t2_03_showcase_summit_edge_connectivity_and_trace() -> None:
    with h.temp_workspace("f13_t2_03_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/showcase-summit", src, "design.json")
        graph = tmp / "summit.graph"
        h.assert_ok(h.run_cli(["build", "--require-checked", str(entry), "-o", str(graph)], source_compile=True), "build summit")
        h.verify_built_model_dir(graph, require_checked=True)
        shutil.rmtree(src)
        db = graph / "model.sqlite"
        devs = h.target_session_list_all(db, kinds=["device"], page_size=500)
        leaf_paths = sorted(
            ((d.get("entity") or {}).get("path") or d.get("path", ""))
            for d in devs
            if "leaf" in str((d.get("entity") or {}).get("path") or d.get("path", "")).lower()
            and "planes[0]" in str((d.get("entity") or {}).get("path") or d.get("path", "")).lower()
        )
        if len(leaf_paths) < 2:
            leaf_paths = sorted(
                ((d.get("entity") or {}).get("path") or d.get("path", ""))
                for d in devs
                if "leaf" in str((d.get("entity") or {}).get("path") or d.get("path", "")).lower()
            )
        h.check(len(leaf_paths) >= 2, f"expected >=2 leaf switches in showcase-summit, got {leaf_paths[:4]}")
        ec_pair = f"{leaf_paths[0]}#crossbar,{leaf_paths[-1]}#crossbar"
        ec = h.assert_ok(
            h.run_cli(["analyze", str(db), "--edge-connectivity", ec_pair], source_compile=False, stage_timing=True),
            "summit edge-connectivity",
            forbid_flat=True,
            forbid_query_fallback=True,
        )
        m = h.analyze_metrics(ec.stdout)
        h.check(m.get("edge_connectivity", 0) >= 1, f"expected positive edge-connectivity on summit leaves: {m}\n{ec.stdout}")


@case(
    "F13-T2-04",
    tier=2,
    features=("F13",),
    title="Boundary: showcase-summit target session cursor paging (page_size=100 vs 1000) lossless parity",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #13",
)
def test_f13_t2_04_showcase_summit_target_session_paging_parity() -> None:
    with h.temp_workspace("f13_t2_04_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/showcase-summit", src, "design.json")
        graph = tmp / "summit.graph"
        h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], source_compile=True), "build summit")
        h.verify_built_model_dir(graph)
        shutil.rmtree(src)
        db = graph / "model.sqlite"
        for kind in ("device", "cable"):
            p100 = h.target_session_list_all(db, kinds=[kind], page_size=100)
            p1000 = h.target_session_list_all(db, kinds=[kind], page_size=1000)
            paths100 = [((it.get("entity") or {}).get("path") or it.get("path")) for it in p100]
            paths1000 = [((it.get("entity") or {}).get("path") or it.get("path")) for it in p1000]
            h.check(len(paths100) > 100 and paths100 == paths1000, f"summit {kind} paging mismatch: {len(paths100)} vs {len(paths1000)}")


@case(
    "F13-T2-05",
    tier=2,
    features=("F13",),
    title="Negative: showcase-summit with constraint_commands: 1 fails cleanly with no panic or model.sqlite",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #13",
    cluster_gated=False,
)
def test_f13_t2_05_showcase_summit_tight_command_budget_fails() -> None:
    with h.temp_workspace("f13_t2_05_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/showcase-summit", src, "design.json")
        doc = json.loads(entry.read_text())
        doc["resource_budgets"] = {"constraint_commands": 1}
        entry.write_text(json.dumps(doc, indent=2) + "\n")
        graph = tmp / "fail.graph"
        res = h.run_cli(["build", str(entry), "-o", str(graph)], source_compile=True)
        h.assert_negative(
            res,
            context="showcase-summit constraint_commands=1 exceeded",
            expected_any_tokens=("budget", "command", "resource_limit", "1"),
            build_graph_dir=graph,
        )


# ---------------------------------------------------------------------------
# Feature 14: R4 (DoD 7) Release Docs & Retired-Path Cleanup (5 cases)
# ---------------------------------------------------------------------------


@case(
    "F14-T2-01",
    tier=2,
    features=("F14",),
    title="Negative: docs/contracts/, docs/site/cli/docs/, guides, and wiki carry zero active retired MCP/YAML/system-model.json instructions",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #14",
    pending_milestone="M5",
    pending_reason="Full docs audit for stale MCP/YAML/Starlark/system-model.json wording in docs & contracts",
)
def test_f14_t2_01_docs_zero_retired_instructions() -> None:
    docs = [p for p in _dod7_required_docs() if p != h.REPO_ROOT / "README.md" and p != h.REPO_ROOT / "AGENTS.md"]
    findings = _scan_doc_retired_drift(docs)
    h.check(not findings, "Retired path instructions still active in docs:\n  " + "\n  ".join(findings[:20]))


@case(
    "F14-T2-02",
    tier=2,
    features=("F14",),
    title="Negative: deprecated YAML/Starlark/flat flags (--yaml, --starlark, --flat) & YAML inputs rejected",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #14",
)
def test_f14_t2_02_deprecated_format_flags_rejected() -> None:
    with h.temp_workspace("f14_t2_02_") as tmp:
        y = tmp / "design.yaml"
        y.write_text("top: design\n")
        for cmd in (
            ["build", "--yaml", str(y)],
            ["validate", "--starlark", "foo.star"],
            ["build", "--flat", "examples/designs/minimal-leaf-spine/design.v"],
            ["validate", str(y)],
        ):
            res = h.run_cli(cmd, source_compile=False)
            h.assert_negative(res, context=f"deprecated flag/format {' '.join(cmd)}")


@case(
    "F14-T2-03",
    tier=2,
    features=("F14",),
    title="Boundary: example, library, specification, and contract paths cited in core docs resolve on disk",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #14",
)
def test_f14_t2_03_documented_repo_paths_exist() -> None:
    for doc_rel in (
        "README.md",
        "AGENTS.md",
        "docs/architecture.md",
        "docs/quickstart.md",
        "docs/agent-cli-guide.md",
        "docs/contracts/verilog-design-conventions.md",
    ):
        p = h.REPO_ROOT / doc_rel
        h.check(p.is_file() and len(p.read_text(errors="replace")) > 400, f"missing or empty doc {doc_rel}")
    for rel in (
        "examples/designs/minimal-leaf-spine/design.v",
        "examples/designs/rack-to-chip/design.v",
        "examples/designs/site-to-die/design.json",
        "examples/designs/site-to-die-fursoy/design.json",
        "specifications/illustrative.json",
        "docs/contracts/verilog-design-conventions.md",
        "docs/contracts/routing-harness.md",
    ):
        h.check((h.REPO_ROOT / rel).is_file(), f"documented path missing: {rel}")


@case(
    "F14-T2-04",
    tier=2,
    features=("F14",),
    title="Negative: agent-cli-guide.md & quickstart.md carry zero active non-v1 format claims",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #14",
)
def test_f14_t2_04_guides_zero_non_v1_format_claims() -> None:
    bad_pat = re.compile(r"computwin\.[a-z0-9_-]+\.v([2-9]|[1-9][0-9]+)\b|\bformat\s+(?:v|version\s*)([2-9]|[1-9][0-9]+)\b", re.IGNORECASE)
    for rel in ("docs/agent-cli-guide.md", "docs/quickstart.md"):
        txt = (h.REPO_ROOT / rel).read_text(errors="replace")
        for line_no, ln in enumerate(txt.splitlines(), 1):
            m = bad_pat.search(ln)
            h.check(m is None, f"{rel}:{line_no} claims non-v1 format {m.group(0) if m else ''}: {ln}")


@case(
    "F14-T2-05",
    tier=2,
    features=("F14",),
    title="Boundary: site-to-die, fursoy, xiao, and nanodc READMEs document computwin CLI & primary commands pass",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #14",
)
def test_f14_t2_05_example_readmes_and_primary_commands_pass() -> None:
    for d in ("site-to-die", "site-to-die-fursoy", "xiao-uart-cluster", "nanodc-mixed-media"):
        readme = (h.REPO_ROOT / "examples/designs" / d / "README.md").read_text(errors="replace")
        low = readme.lower()
        h.check("computwin" in low, f"{d}/README.md missing computwin reference")
        h.check("computwin mcp" not in low and "racktwin " not in low, f"{d}/README.md retains retired racktwin/mcp command")
    with h.temp_workspace("f14_t2_05_") as tmp:
        for d in ("site-to-die", "site-to-die-fursoy", "xiao-uart-cluster", "nanodc-mixed-media"):
            src = tmp / f"src_{d}"
            entry = h.stage_example_copy(f"examples/designs/{d}", src, "design.json")
            graph = tmp / f"{d}.graph"
            h.assert_ok(h.run_cli(["build", "--require-checked", str(entry), "-o", str(graph)], source_compile=True), f"build {d}")
            h.verify_built_model_dir(graph, require_checked=True)


# ---------------------------------------------------------------------------
# Feature 15: R4 (DoD 6) Open P1 & Manifest Verification (5 cases)
# ---------------------------------------------------------------------------


def _validate_dod6_artifacts(cases_doc: dict, priorities_text: str) -> None:
    for entry in cases_doc.get("cases", []):
        if entry.get("status") == "pending":
            raise h.RequirementFailure(f"manifest contains pending entry: {entry.get('id')}")
    in_rev = False
    for ln in priorities_text.splitlines():
        if ln.startswith("## Repository review findings"):
            in_rev = True
            continue
        if in_rev and ln.startswith("## "):
            break
        if in_rev and ("(P1" in ln or "Priority: P1" in ln):
            raise h.RequirementFailure(f"Repository review findings contains open P1: {ln}")


@case(
    "F15-T2-01",
    tier=2,
    features=("F15",),
    title="Negative: DoD 6 validator rejects synthetic pending cases.json & synthetic open P1 in PRIORITIES.md",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #15",
)
def test_f15_t2_01_dod6_validator_rejects_pending_and_open_p1() -> None:
    try:
        _validate_dod6_artifacts({"cases": [{"id": "A99", "status": "pending"}]}, "## Repository review findings\n")
        raise AssertionError("DoD 6 validator accepted status=pending")
    except h.RequirementFailure:
        pass

    try:
        _validate_dod6_artifacts(
            {"cases": [{"id": "A1", "status": "pass"}]},
            "## Repository review findings\n- [RT-ARCH-9999: Fake](9999.md) (P1; open)\n",
        )
        raise AssertionError("DoD 6 validator accepted open P1 under Repository review findings")
    except h.RequirementFailure:
        pass


@case(
    "F15-T2-02",
    tier=2,
    features=("F15",),
    title="Negative: all negative variants in site-to-die & site-to-die-fursoy cases.json reject with no model.sqlite",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #15",
)
def test_f15_t2_02_site_to_die_and_fursoy_negative_variants() -> None:
    for s_rel, use_tgt in (("examples/designs/site-to-die", True), ("examples/designs/site-to-die-fursoy", False)):
        cases_doc = json.loads((h.REPO_ROOT / s_rel / "cases.json").read_text())
        negs = []
        for c in cases_doc["cases"]:
            exp = c.get("target", {}).get("expect") if use_tgt else (c.get("expect") or c.get("today"))
            if exp and exp.get("exit", 0) != 0:
                negs.append((c, exp))
        h.check(len(negs) >= 2, f"expected >=2 negative variants in {s_rel}/cases.json")
        with h.temp_workspace("f15_t2_02_") as tmp:
            for entry, exp in negs:
                cid = entry["id"]
                csrc = tmp / f"src_{Path(s_rel).name}_{cid}"
                design_entry = h.stage_example_copy(s_rel, csrc, "design.json")
                edits = entry.get("variant", {}).get("edits") if "variant" in entry else entry.get("edits", [])
                for ed in edits or []:
                    fp = csrc / ed["file"]
                    fp.write_text(fp.read_text().replace(ed["find"], ed["replace"], 1))
                if exp["step"] == 0 and entry["commands"][0][0] == "validate":
                    res = h.run_cli(["validate", str(design_entry)], source_compile=True)
                    exp_toks = []
                    for tok in exp.get("contains", ()):
                        if tok.startswith("required physical endpoint pkg/die/"):
                            exp_toks.extend(
                                ["required physical endpoint", tok.split("required physical endpoint ", 1)[1]]
                            )
                        else:
                            exp_toks.append(tok)
                    h.assert_negative(res, context=f"{s_rel} negative {cid}", expected_tokens=exp_toks)


@case(
    "F15-T2-03",
    tier=2,
    features=("F15",),
    title="Negative: opg256-shared-nics (E2:NicCoverage) & site-to-die severed PSU cord (P3:PowerLoadSourced) leave no model.sqlite",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #15",
)
def test_f15_t2_03_opg256_and_site_to_die_severed_cord_fail() -> None:
    with h.temp_workspace("f15_t2_03_") as tmp:
        src1 = tmp / "src_opg"
        e_opg = h.stage_example_copy("examples/designs/opg256-shared-nics", src1)
        g_opg = tmp / "opg.graph"
        r_opg = h.run_cli(["build", "--require-checked", str(e_opg), "-o", str(g_opg)], source_compile=True)
        h.assert_negative(r_opg, context="opg256 E2", expected_tokens=("E2:NicCoverage",), build_graph_dir=g_opg)

        src2 = tmp / "src_s2d"
        e_s2d = h.stage_example_copy("examples/designs/site-to-die", src2)
        severed = False
        for vfile in sorted(src2.glob("*.v")):
            vt = vfile.read_text()
            if any(k in vt for k in ("psu_to_board", "ups_to_pdu", "pdu_to_node", "power_cord")):
                new_lines = []
                for ln in vt.splitlines():
                    if not severed and any(k in ln for k in ("psu_to_board", "ups_to_pdu", "pdu_to_node", "power_cord")) and "(" in ln:
                        new_lines.append("// SEVERED: " + ln)
                        severed = True
                    else:
                        new_lines.append(ln)
                vfile.write_text("\n".join(new_lines) + "\n")
                if severed:
                    break
        h.check(severed, "could not sever power cord in site-to-die")
        g_s2d = tmp / "s2d_fail.graph"
        r_s2d = h.run_cli(["build", "--require-checked", str(e_s2d), "-o", str(g_s2d)], source_compile=True)
        h.assert_negative(r_s2d, context="severed power cord P3", expected_any_tokens=("P3", "PowerLoadSourced", "unconnected", "power"), build_graph_dir=g_s2d)


@case(
    "F15-T2-04",
    tier=2,
    features=("F15",),
    title="Boundary: site-to-die inspect --power-budget --member-limit 1 fails vs --member-limit 10 succeeds",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #15",
)
def test_f15_t2_04_site_to_die_power_budget_member_limit() -> None:
    with h.temp_workspace("f15_t2_04_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/site-to-die", src)
        tcl_p = src / "constraints.tcl"
        tcl_p.write_text(
            tcl_p.read_text()
            + "\nset _pm [concat [get_cells {SITE/hall/row/racks[0]/rack/nodes[0]/node/psu}] [get_cells {SITE/hall/row/racks[0]/rack/nodes[1]/node/psu}]]\n"
            + "set_property RT_POWER_MEMBERS $_pm [get_cells {SITE/hall/row/racks[0]/rack}]\n"
            + "set_property RT_MAX_POWER_MILLIWATTS 400000 [get_cells {SITE/hall/row/racks[0]/rack}]\n"
        )
        graph = tmp / "s2d.graph"
        h.assert_ok(h.run_cli(["build", "--require-checked", str(entry), "-o", str(graph)], source_compile=True), "build s2d")
        h.verify_built_model_dir(graph, require_checked=True)
        res_fail = h.run_cli(["inspect", str(graph), "--power-budget", "SITE/hall/row/racks[0]/rack", "--member-limit", "1"], source_compile=False)
        h.assert_negative(res_fail, context="member-limit=1 exceeded", expected_any_tokens=("member", "limit"))
        res_ok = h.assert_ok(
            h.run_cli(["inspect", str(graph), "--power-budget", "SITE/hall/row/racks[0]/rack", "--member-limit", "10"], source_compile=False),
            "member-limit=10 passes",
        )
        h.check("SITE/hall/row/racks[0]/rack" in res_ok.stdout, f"unexpected power-budget output:\n{res_ok.stdout}")


@case(
    "F15-T2-05",
    tier=2,
    features=("F15",),
    title="Boundary: deploy/diag/xl-tests.json unique entries, valid classes, and active ticket refs",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #15",
)
def test_f15_t2_05_xl_tests_invariants_and_tickets() -> None:
    xl = json.loads((h.REPO_ROOT / "deploy/diag/xl-tests.json").read_text())
    seen: set[tuple[str, str]] = set()
    allowed_classes = {"gate", "xl", "not_run", "external"}
    for entry in xl["tests"]:
        cls = entry.get("class")
        h.check(cls in allowed_classes, f"unexpected class {cls!r} on {entry.get('function')}")
        key = (entry.get("package", entry.get("file")), entry.get("test", entry.get("function")))
        h.check(key not in seen, f"duplicate xl-tests entry: {key}")
        seen.add(key)
        if cls in ("not_run", "pin_xl", "pin_main"):
            h.check(bool(entry.get("ticket") or entry.get("basis")), f"{cls} missing ticket/basis: {entry}")
        t_ref = entry.get("ticket")
        if t_ref and str(t_ref).startswith("RT-ARCH-"):
            num = str(t_ref).split("-")[-1]
            matches = list((h.REPO_ROOT / "docs/tickets").glob(f"{num}-*.md"))
            h.check(len(matches) == 1, f"xl-tests.json references missing ticket {t_ref}")


# ---------------------------------------------------------------------------
# Feature 16: R4 (1403) & R5 Normalized Producer Convergence + Ticket/Priority Sync (5 cases)
# ---------------------------------------------------------------------------


@case(
    "F16-T2-01",
    tier=2,
    features=("F16",),
    title="Negative (1403): conflicting authored choice fails checked build without legacy fallback & tampered DB rejected",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #16",
)
def test_f16_t2_01_conflicting_choice_and_tampered_sqlite_rejected() -> None:
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("c14.srv.v1", num_ports=1),
            h.make_switch_spec("c14.sw2.v1", num_ports=2, switch_tier="leaf"),
            h.make_cable_spec("c14.cab.v1", length_mm=1000),
        ],
    }
    v = """
(* blackbox, rt_spec = "c14.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "c14.sw2.v1" *) module sw(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "c14.cab.v1" *) module cab(inout wire a, b); endmodule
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
    tcl = """
set_property RT_ALLOWED_DEVICES {c14.sw2.v1} [get_cells leaf]
set_property RT_PREFERRED_DEVICE {does.not.exist.v1} [get_cells leaf]
"""
    with h.temp_workspace("f16_t2_01_") as tmp:
        src = tmp / "src_bad"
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
        g_fail = tmp / "fail.graph"
        res = h.run_cli(["build", "--require-checked", str(src / "design.json"), "-o", str(g_fail)], source_compile=True)
        h.assert_negative(res, context="conflicting authored choice fails checked build", build_graph_dir=g_fail)

        # Tamper a built model.sqlite and verify validate/inspect/target reject it
        src_ok = tmp / "src_ok"
        e_ok = h.stage_example_copy("examples/designs/minimal-leaf-spine", src_ok)
        g_ok = tmp / "ok.graph"
        h.assert_ok(h.run_cli(["build", "--require-checked", str(e_ok), "-o", str(g_ok)], source_compile=True), "build mls")
        h.verify_built_model_dir(g_ok, require_checked=True)
        with sqlite3.connect(g_ok / "model.sqlite") as conn:
            changed = conn.execute("UPDATE validation SET result = json_set(result, '$.message', 'tampered') WHERE position = 0")
            h.check(changed.rowcount == 1, "expected to change one saved finding")
            conn.commit()
        for sub in (["validate", "--require-checked", str(g_ok)], ["inspect", str(g_ok)], ["target", "describe", str(g_ok / "model.sqlite"), "--json"]):
            r_tamper = h.run_cli(sub, source_compile=False)
            h.assert_negative(r_tamper, context=f"tampered sqlite rejected by {' '.join(sub)}")


@case(
    "F16-T2-02",
    tier=2,
    features=("F16",),
    title="Negative: zero production instance-count thresholds & >5000-instance build writes model.sqlite v1 only",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #16",
)
def test_f16_t2_02_zero_instance_thresholds_and_5k_build() -> None:
    verilog_rs = (h.REPO_ROOT / "crates/fabric-engine/src/verilog.rs").read_text()
    h.check("flat-oracle" not in verilog_rs, "verilog.rs must not contain flat-oracle")
    h.check("compile_flat_from_path" not in verilog_rs, "verilog.rs must not contain compile_flat_from_path")
    h.check("BuildTrack" not in verilog_rs, "verilog.rs must not contain BuildTrack")
    compiler_rs = (h.REPO_ROOT / "crates/fabric-engine/src/model_store/physical/compiler.rs").read_text()
    h.check("pub fn build_archive" in compiler_rs, "compiler.rs must own pub fn build_archive")

    n_pods = 1300  # >5000 total placed instances (1300 * 4 + spine)
    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("n5k.srv.v1", num_ports=1),
            h.make_switch_spec("n5k.leaf.v1", num_ports=4, switch_tier="leaf"),
            h.make_switch_spec("n5k.spine.v1", num_ports=n_pods, switch_tier="spine"),
            h.make_cable_spec("n5k.fib.v1", length_mm=1500),
        ],
    }
    v = f"""
(* blackbox, rt_spec = "n5k.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "n5k.leaf.v1" *) module leaf(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "n5k.spine.v1" *) module spine(inout wire [{n_pods - 1}:0] p); endmodule
(* blackbox, rt_spec = "n5k.fib.v1" *) module fib(inout wire a, b); endmodule
module pod(inout wire up);
    wire s0, s1;
    wire [3:0] lp;
    srv n0(.uplink(s0));
    srv n1(.uplink(s1));
    leaf sw(.p(lp));
    fib c0(.a(s0), .b(lp[0]));
    fib c1(.a(s1), .b(lp[1]));
    assign up = lp[2];
endmodule
module design;
    wire [{n_pods - 1}:0] spp;
    spine core(.p(spp));
    genvar i;
    generate for (i = 0; i < {n_pods}; i = i + 1) begin : pods
        wire u;
        pod p(.up(u));
        fib tr(.a(u), .b(spp[i]));
    end endgenerate
endmodule
"""
    with h.temp_workspace("f16_t2_02_") as tmp:
        src = tmp / "src"
        h.write_project(src, {"design.v": v, "specifications.json": specs, "design.json": {"format": "computwin.design.v1", "top": "design", "sources": ["design.v"], "specifications": ["specifications.json"], "constraints": []}})
        graph = tmp / "big5k.graph"
        h.assert_ok(h.run_cli(["build", "--require-checked", str(src / "design.json"), "-o", str(graph)], source_compile=True, stage_timing=True), "build >5000 instances", forbid_flat=True)
        info = h.verify_built_model_dir(graph, require_checked=True)
        h.check(int(info["meta"].get("instances", "0")) > 5000, f"expected >5000 instances: {info['meta']}")


@case(
    "F16-T2-03",
    tier=2,
    features=("F16",),
    title="Negative: minimal-leaf-spine severed cable & target query invalid args/kind/entity/context rejected",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #16",
)
def test_f16_t2_03_severed_cable_and_target_query_negatives() -> None:
    with h.temp_workspace("f16_t2_03_") as tmp:
        src_bad = tmp / "src_bad"
        entry_bad = h.stage_example_copy("examples/designs/minimal-leaf-spine", src_bad)
        dv = src_bad / "design.v"
        lines = dv.read_text().splitlines()
        mutated = []
        removed = False
        for ln in lines:
            if not removed and ("rt_fiber" in ln or "rt_cable" in ln or ("(" in ln and ";" in ln and ("fib" in ln or "cab" in ln))):
                mutated.append("// MUTATED SEVERED: " + ln)
                removed = True
            else:
                mutated.append(ln)
        h.check(removed, "failed to sever cable in minimal-leaf-spine/design.v")
        dv.write_text("\n".join(mutated) + "\n")
        h.assert_negative(h.run_cli(["validate", str(entry_bad)], source_compile=True), context="severed link defect caught")

        src = tmp / "src_ok"
        entry = h.stage_example_copy("examples/designs/minimal-leaf-spine", src)
        graph = tmp / "mls.graph"
        h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], source_compile=True), "build mls")
        h.verify_built_model_dir(graph)
        db = graph / "model.sqlite"

        h.assert_negative(
            h.run_cli(["target", "query", str(db), "--operation", "list", "--arguments", '{"unknown_key": 1}', "--json"], source_compile=False),
            context="unknown arg",
            expected_target_code="INVALID_ARGUMENT",
        )
        h.assert_negative(
            h.run_cli(["target", "query", str(db), "--operation", "list", "--arguments", '{"kinds":["totally_fake_kind"]}', "--json"], source_compile=False),
            context="bad kind",
            expected_target_code="INVALID_ARGUMENT",
        )
        h.assert_negative(
            h.run_cli(["target", "query", str(db), "--operation", "inspect", "--arguments", '{"entity":{"kind":"device","path":"no/such/device"}}', "--json"], source_compile=False),
            context="missing entity",
        )
        bad_ctx = tmp / "bad_ctx.json"
        bad_ctx.write_text(json.dumps({"format": "wrong.context.v0", "facts": []}))
        h.assert_negative(
            h.run_cli(["target", "query", str(db), "--operation", "list", "--arguments", '{"kinds":["device"],"page_size":50}', "--context", str(bad_ctx), "--json"], source_compile=False),
            context="malformed caller-context",
            expected_target_code="INVALID_ARGUMENT",
        )


@case(
    "F16-T2-04",
    tier=2,
    features=("F16",),
    title="Boundary: target session cursor page_size=2 vs 100 lossless 11-device parity & Python missing-DB error",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #16",
)
def test_f16_t2_04_target_session_cursor_parity_and_missing_db() -> None:
    py_src = str(h.REPO_ROOT / "python/computwin_topology/src")
    with h.temp_workspace("f16_t2_04_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/minimal-leaf-spine", src)
        graph = tmp / "mls.graph"
        h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], source_compile=True), "build mls")
        h.verify_built_model_dir(graph)
        db = graph / "model.sqlite"
        items_p2 = h.target_session_list_all(db, kinds=["device"], page_size=2)
        items_p100 = h.target_session_list_all(db, kinds=["device"], page_size=100)
        paths2 = [(d.get("entity") or {}).get("path", d.get("path")) for d in items_p2]
        paths100 = [(d.get("entity") or {}).get("path", d.get("path")) for d in items_p100]
        h.check(len(paths2) == 11 and len(set(paths2)) == 11, f"expected 11 unique devices, got {len(paths2)}")
        h.check(paths2 == paths100, f"cursor page_size=2 vs 100 mismatch: {paths2} != {paths100}")

        missing = tmp / "missing.sqlite"
        code = (
            "import sys\n"
            "from computwin_topology.target import TargetSession\n"
            "try:\n"
            "  with TargetSession(sys.argv[1]) as s:\n"
            "    s.describe()\n"
            "  sys.exit(0)\n"
            "except Exception as e:\n"
            "  print(type(e).__name__, e, file=sys.stderr)\n"
            "  sys.exit(2)\n"
        )
        res = h.run_subprocess(
            [_python3_bin(), "-c", code, str(missing)],
            extra_env={"PYTHONPATH": py_src, "COMPUTWIN_YOSYS": "/e2e-native-only/yosys"},
        )
        h.assert_negative(res, context="Python TargetSession missing DB")


@case(
    "F16-T2-05",
    tier=2,
    features=("F16",),
    title="Negative: site-to-die/board/st-board.dsn mutated copper (RX_CAP_CAGE severed) fails route check --design",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #16",
)
def test_f16_t2_05_st_board_mutated_copper_fails_route_check_design() -> None:
    with h.temp_workspace("f16_t2_05_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/site-to-die", src, "design.json")
        graph = tmp / "s2d.graph"
        h.assert_ok(h.run_cli(["build", "--require-checked", str(entry), "-o", str(graph)], source_compile=True), "build s2d")
        h.verify_built_model_dir(graph, require_checked=True)

        dsn = tmp / "mutated_st_board.dsn"
        orig_txt = (src / "board/st-board.dsn").read_text()
        target_line = "(wire (path F.Cu 200  6500 -3000  11000 -3000)(net RX_CAP_CAGE)(type normal))"
        h.check(target_line in orig_txt, "expected RX_CAP_CAGE wire in st-board.dsn")
        dsn.write_text(orig_txt.replace(target_line, "", 1))

        job_p = tmp / "job.json"
        chk_p = tmp / "chk.json"
        h.assert_ok(h.run_cli(["route", "job", str(dsn), "-o", str(job_p)], source_compile=False), "route job")
        res = h.run_cli(
            ["route", "check", str(job_p), str(dsn), "--design", str(graph / "model.sqlite"), "-o", str(chk_p)],
            source_compile=False,
        )
        h.assert_negative(res, context="severed RX_CAP_CAGE copper", expected_tokens=("RX_CAP_CAGE", "missing"))


# ---------------------------------------------------------------------------
# Feature 17: Final E2E Suite, Tier 5 Adversarial Hardening & Release Gate (6 cases)
# ---------------------------------------------------------------------------


@case(
    "F17-T2-01",
    tier=2,
    features=("F17",),
    title="Negative: strict_docs.py rejects broken snippet in unittest.TestCase & assert_ok/negative enforce contracts",
    requirement="ORIGINAL_REQUEST §Acceptance, PROJECT.md #17",
)
def test_f17_t2_01_strict_docs_unittest_and_harness_guards() -> None:
    strict_docs = h.REPO_ROOT / "deploy/diag/strict_docs.py"
    comp_bin = str(h.resolve_computwin_bin())

    # 1. Positive control: passing unittest.TestCase calling --help must exit 0 with "Ran 1 test"
    with h.temp_workspace("f17_t2_01_ok_") as tmp_ok:
        good_test = tmp_ok / "test_passing_doc.py"
        good_test.write_text(
            "import os, subprocess, unittest\n"
            "class PassingDocSnippet(unittest.TestCase):\n"
            "    def test_help(self):\n"
            "        r = subprocess.run([os.environ['COMPUTWIN_BIN'], '--help'], capture_output=True, text=True)\n"
            "        self.assertEqual(r.returncode, 0, r.stderr)\n"
        )
        ok_res = h.run_subprocess(
            [_python3_bin(), str(strict_docs), str(tmp_ok), "test_*.py"],
            extra_env={"COMPUTWIN_BIN": comp_bin},
        )
        h.assert_ok(ok_res, "strict_docs positive control")
        h.check("Ran 1 test" in ok_res.stderr, f"expected 'Ran 1 test' in strict_docs positive control:\n{ok_res.stderr}")

    # 2. Negative test: broken flag inside unittest.TestCase must fail ONLY when CLI rejects bad flag (catches fake_zero.sh!)
    with h.temp_workspace("f17_t2_01_bad_") as tmp_bad:
        bad_test = tmp_bad / "test_broken_doc.py"
        bad_test.write_text(
            "import os, subprocess, unittest\n"
            "class BrokenDocSnippet(unittest.TestCase):\n"
            "    def test_bad_flag(self):\n"
            "        r = subprocess.run([os.environ['COMPUTWIN_BIN'], '--definitely-invalid-doc-flag'], capture_output=True, text=True)\n"
            "        self.assertEqual(r.returncode, 0, f'bad flag failed: {r.returncode}')\n"
        )
        bad_res = h.run_subprocess(
            [_python3_bin(), str(strict_docs), str(tmp_bad), "test_*.py"],
            extra_env={"COMPUTWIN_BIN": comp_bin},
        )
        h.assert_negative(
            bad_res,
            context="strict_docs catches failing unittest snippet",
            expected_tokens=("Ran 1 test", "FAIL: test_bad_flag"),
        )

    # 3. Harness guards: assert_ok rejects flat_fabric_expand, query_index_normalized_adjacency, and panic; assert_negative rejects bad schemas
    flat_res = h.CliResult(["analyze"], 0, "Reachability: 1/1", "", 0.1, None, ["stage_timing: flat_fabric_expand 12ms"])
    try:
        h.assert_ok(flat_res, "must reject flat_fabric_expand", forbid_flat=True)
        raise AssertionError("assert_ok allowed flat_fabric_expand")
    except h.RequirementFailure:
        pass

    fallback_res = h.CliResult(["analyze"], 0, "Reachability: 1/1", "stage_timing: query_index_normalized_adjacency 5ms", 0.1)
    try:
        h.assert_ok(fallback_res, "must reject query_index_normalized_adjacency", forbid_query_fallback=True)
        raise AssertionError("assert_ok allowed query_index_normalized_adjacency")
    except h.RequirementFailure:
        pass

    panic_res = h.CliResult(["build"], 1, "", "thread 'main' panicked at engine.rs:42", 0.1)
    try:
        h.assert_ok(panic_res, "must reject panic")
        raise AssertionError("assert_ok allowed panic")
    except h.RequirementFailure:
        pass

    err_res = h.CliResult(["validate"], 1, '{"format":"computwin.authoring-error.v1","class":"wrong_class","diagnostics":[]}', "missing token", 0.01)
    try:
        h.assert_negative(err_res, expected_error_class="authoring_error")
        raise AssertionError("assert_negative accepted wrong_class")
    except h.RequirementFailure:
        pass


@case(
    "F17-T2-02",
    tier=2,
    features=("F17",),
    title="Boundary/Negative: Registry rejects duplicates, stage_example_copy isolates .., run.py rejects bad filters",
    requirement="ORIGINAL_REQUEST §Acceptance, PROJECT.md #17",
)
def test_f17_t2_02_registry_staging_and_runner_negatives() -> None:
    reg = Registry()
    reg.register("DUP-1", 1, ("F1",), "first", "req")(lambda: None)
    try:
        def second() -> None:
            pass
        reg.register("DUP-1", 1, ("F1",), "second", "req")(second)
        raise AssertionError("Registry allowed duplicate case_id across distinct functions")
    except ValueError as exc:
        h.check("duplicate case_id" in str(exc), f"unexpected error: {exc}")

    with h.temp_workspace("f17_t2_02_") as tmp:
        for ex in ("examples/designs/site-to-die-fursoy", "examples/designs/riscv-hall"):
            src = tmp / f"staged_{Path(ex).name}"
            entry = h.stage_example_copy(ex, src, "design.json")
            doc = json.loads(entry.read_text())
            for sp in doc.get("specifications", []):
                h.check(not sp.startswith(".."), f"{ex}: expected resolved spec without '..', got {sp}")
                h.check(sp.startswith("bundled:") or (src / sp).is_file(), f"{ex}: missing staged spec {sp}")

    py = _python3_bin()
    h.assert_negative(
        h.run_subprocess([py, str(h.REPO_ROOT / "tests/e2e_v1/run.py"), "--mode", "bogus_mode"]),
        context="run.py rejects invalid --mode",
    )
    res_case = h.run_subprocess([py, str(h.REPO_ROOT / "tests/e2e_v1/run.py"), "--case", "NO-SUCH-CASE-999"])
    h.check(res_case.returncode != 0 or "0 selected" in res_case.combined.lower(), f"expected non-zero or empty selection warning:\n{res_case.combined}")


@case(
    "F17-T2-03",
    tier=2,
    features=("F17",),
    title="Negative: panic-free CLI robustness across subcommands (unknown flags, missing paths, bad simulate/trace)",
    requirement="ORIGINAL_REQUEST §Acceptance, PROJECT.md #17",
)
def test_f17_t2_03_cli_panic_free_robustness() -> None:
    for sub in ("validate", "build", "inspect", "analyze", "route", "view", "target", "trace", "simulate"):
        res = h.run_cli([sub, "--nonexistent-unknown-flag"], source_compile=False)
        h.assert_negative(res, context=f"{sub} rejects unknown flag")

    with h.temp_workspace("f17_t2_03_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/site-to-die", src)
        graph = tmp / "s2d.graph"
        h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], source_compile=True), "build s2d")
        h.verify_built_model_dir(graph)
        h.assert_negative(
            h.run_cli(["simulate", str(graph), "--fail-vertex", "SITE/hall/no_such_vertex"], source_compile=False),
            context="simulate nonexistent vertex",
        )
        h.assert_negative(
            h.run_cli(["trace", str(graph), "--from", "SITE/hall/row/racks[0]/rack/nodes[0]/node/board/pkg/die/tx", "--to", "SITE/missing/pin"], source_compile=False),
            context="trace nonexistent --to terminal",
        )


def _dsn_with_rules() -> str:
    txt = (h.REPO_ROOT / "tests/fixtures/route/small.dsn").read_text()
    return txt.replace(
        "(via \"Via[0-2]_600:300_um\")",
        "(via \"Via[0-2]_600:300_um\")\n    (rule (width 200) (clearance 150))",
    )


@case(
    "F17-T2-04",
    tier=2,
    features=("F17",),
    title="Negative/Boundary: route check DSN SHA-256 mismatch & length budget exceeded (SIG=0.5mm)",
    requirement="ORIGINAL_REQUEST §Acceptance, PROJECT.md #17",
)
def test_f17_t2_04_route_check_sha_mismatch_and_budget_exceeded() -> None:
    ses_text = """(session test.ses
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
    with h.temp_workspace("f17_t2_04_") as tmp:
        dsn = tmp / "small.dsn"
        dsn.write_text(_dsn_with_rules())
        job_path = tmp / "job.json"
        h.assert_ok(h.run_cli(["route", "job", str(dsn), "-o", str(job_path)], source_compile=False), "route job")
        dsn.write_text(_dsn_with_rules() + "\n")
        res_sha = h.run_cli(["route", "check", str(job_path), str(dsn)], source_compile=False)
        h.assert_negative(res_sha, context="DSN sha256 mismatch", expected_any_tokens=("sha", "digest", "changed", "differ", "mismatch", "names board", "routed on board"))

        dsn2 = tmp / "small2.dsn"
        dsn2.write_text(_dsn_with_rules())
        ses = tmp / "routed.ses"
        ses.write_text(ses_text)
        job2 = tmp / "job2.json"
        chk2 = tmp / "chk2.json"
        h.assert_ok(h.run_cli(["route", "job", str(dsn2), "--budget", "SIG=0.5mm", "-o", str(job2)], source_compile=False), "route job tight budget")
        res_len = h.run_cli(["route", "check", str(job2), str(dsn2), "--session", str(ses), "-o", str(chk2)], source_compile=False)
        h.assert_negative(res_len, context="SIG 4mm > 0.5mm budget", expected_any_tokens=("SIG", "0.5", "4 mm", "budget"))


@case(
    "F17-T2-05",
    tier=2,
    features=("F17",),
    title="Negative: route run forbidden --setting keys, malformed DSN/missing SES, & failing router preserves DSN",
    requirement="ORIGINAL_REQUEST §Acceptance, PROJECT.md #17",
)
def test_f17_t2_05_route_run_settings_malformed_dsn_and_failing_router() -> None:
    mock_java = """#!/usr/bin/env python3
import sys
args = sys.argv[1:]
if "-version" in args or "--version" in args:
    print('openjdk version "21.0.1"', file=sys.stderr)
    sys.exit(0)
print("simulated router failure", file=sys.stderr)
sys.exit(3)
"""
    with h.temp_workspace("f17_t2_05_") as tmp:
        bad_dsn = tmp / "bad.dsn"
        bad_dsn.write_text("(pcb broken (unclosed")
        h.assert_negative(h.run_cli(["route", "job", str(bad_dsn), "-o", str(tmp / "j.json")], source_compile=False), context="malformed DSN")

        dsn_bytes = _dsn_with_rules()
        dsn = tmp / "small.dsn"
        dsn.write_text(dsn_bytes)
        jar = tmp / "mock.jar"
        jar.write_bytes(b"PK\x05\x06" + b"\x00" * 18)
        job_path = tmp / "job.json"
        h.assert_ok(h.run_cli(["route", "job", str(dsn), "-o", str(job_path)], source_compile=False), "route job")
        h.assert_negative(
            h.run_cli(["route", "check", str(job_path), str(dsn), "--session", str(tmp / "missing.ses")], source_compile=False),
            context="missing SES",
        )
        for bad_setting in ("gui.enabled=true", "-Xmx=4g", "passes=two words"):
            h.assert_negative(
                h.run_cli(["route", "run", str(job_path), str(dsn), "--freerouting-jar", str(jar), "--setting", bad_setting, "-o", str(tmp / "out_set")], source_compile=False),
                context=f"forbidden setting {bad_setting!r}",
            )

        java_bin = tmp / "mock_java"
        java_bin.write_text(mock_java)
        java_bin.chmod(java_bin.stat().st_mode | stat.S_IXUSR)
        out_dir = tmp / "out_fail"
        res_fail = h.run_cli(["route", "run", str(job_path), str(dsn), "--freerouting-jar", str(jar), "--java", str(java_bin), "-o", str(out_dir)], source_compile=False)
        h.assert_negative(res_fail, context="failing external router run")
        h.check(dsn.read_text() == dsn_bytes, "board DSN was modified by failed route run")
        rep = json.loads((out_dir / "report.json").read_text())
        h.check((rep.get("outcome") or {}).get("outcome") != "passed", f"expected failed outcome in report.json: {rep}")


@case(
    "F17-T2-06",
    tier=2,
    features=("F17",),
    title="Negative: hpc_policy.py without HPC_BASE_REF / K8S_CONTEXT or invalid base ref fails cleanly & test_hpc_policy passes",
    requirement="ORIGINAL_REQUEST §Acceptance, PROJECT.md #17",
)
def test_f17_t2_06_hpc_policy_admission_negatives_and_unit_suite() -> None:
    py = _python3_bin()
    policy = h.REPO_ROOT / "deploy/diag/hpc_policy.py"
    h.check(policy.is_file(), f"missing {policy}")

    res_no_ref = h.run_subprocess(
        [py, str(policy), "--check"],
        extra_env={"HPC_BASE_REF": "", "K8S_CONTEXT": ""},
        with_hdl_bin=False,
    )
    h.assert_negative(res_no_ref, context="hpc_policy missing HPC_BASE_REF", expected_any_tokens=("HPC_BASE_REF", "blocked"))

    git_bin = shutil.which("git") or "git"
    log_res = h.run_subprocess(
        [git_bin, "log", "-n", "2", "--format=%H", "--", "crates/"],
        with_hdl_bin=False,
    )
    h.assert_ok(log_res, "git log crates/")
    commits = [ln.strip() for ln in log_res.stdout.splitlines() if ln.strip()]
    engine_base = commits[-1] if commits else "HEAD~1"

    res_empty_ctx = h.run_subprocess(
        [py, str(policy), "--check"],
        extra_env={"HPC_BASE_REF": engine_base, "K8S_CONTEXT": ""},
        with_hdl_bin=False,
    )
    h.assert_negative(res_empty_ctx, context="hpc_policy empty K8S_CONTEXT", expected_any_tokens=("K8S_CONTEXT", "blocked"))

    res_bad_ref = h.run_subprocess(
        [py, str(policy), "--check"],
        extra_env={"HPC_BASE_REF": "nonexistent-base-ref-999", "K8S_CONTEXT": "nonexistent-k8s-context-999"},
        with_hdl_bin=False,
    )
    h.assert_negative(res_bad_ref, context="hpc_policy invalid HPC_BASE_REF")

    res_unit = h.run_subprocess(
        [py, "-m", "unittest", str(h.REPO_ROOT / "deploy/diag/test_hpc_policy.py")],
        with_hdl_bin=False,
        timeout=300,
    )
    h.assert_ok(res_unit, "deploy/diag/test_hpc_policy.py")
