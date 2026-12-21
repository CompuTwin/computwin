"""Tier 1 Happy-Path E2E tests for R4 & R5 Features F12-F17 (32 cases)."""
from __future__ import annotations

import json
from dataclasses import replace
from pathlib import Path
import re
import shutil
import sqlite3
import stat
import sys

from tests.e2e_v1 import harness as h
from tests.e2e_v1.registry import REGISTRY, case


_PREFLIGHT_PANIC_CONTROL = re.compile(
    r"(?m)^(?:"
    r"thread 'integration_fails' \(\d+\) panicked at tests/integration\.rs:1:34:\r?\n"
    r"preflight sentinel"
    r"|\[(?P<lane>main|small)\] thread 'integration_fails' \(\d+\) "
    r"panicked at tests/integration\.rs:1:34:\r?\n\[(?P=lane)\] preflight sentinel"
    r")(?=\r?$)\r?\n?"
)


def _python3_bin() -> str:
    return shutil.which("python3") or sys.executable


def _compare_corpus_history(refs: list[str], design: str) -> None:
    import shlex
    import tempfile

    commits = []
    for ref in refs:
        resolved = h.run_subprocess(["git", "rev-parse", "--verify", f"{ref}^{{commit}}"], with_hdl_bin=False)
        h.assert_ok(resolved, f"resolve historical source {ref}")
        commits.append(resolved.stdout.strip())
    script = f'python3 "$SRC_{len(commits)}/tests/e2e_v1/compare_corpus_history.py" {shlex.join([design, *commits])}'
    # Keep the raw logs and report for attribution after the E2E runner exits.
    out = Path(tempfile.mkdtemp(prefix="computwin-corpus-history-"))
    print(f"Historical corpus evidence for {design} is in {out}", flush=True)
    h.assert_ok(h.run_k8s_job(commits, script, node="epyc", out_dir=out, timeout=7200), design)
    results = json.loads((out / "comparison.json").read_text())
    h.check(set(results) == set(commits), f"missing historical revision: {results}")
    for commit, run in results.items():
        h.check(run["source_commit"] == commit and re.fullmatch(r"[0-9a-f]{64}", run["rebuilt_binary_sha256"]),
                f"missing build identity: {commit}")
        h.check(run["wall_s"] > 0 and run["cpu_user_s"] > 0, f"missing CPU/wall evidence: {commit}")


def _assert_subsuite_ok(
    cmd: list[str],
    *,
    context: str,
    with_hdl_bin: bool = True,
    extra_env: dict[str, str] | None = None,
    timeout: int = 240,
) -> h.CliResult:
    env = {"COMPUTWIN_BIN": str(h.resolve_computwin_bin())}
    if extra_env:
        env.update(extra_env)
    res = h.run_subprocess(cmd, extra_env=env, with_hdl_bin=with_hdl_bin, timeout=timeout)
    panic_check = res
    if context == "make test-k8s":
        # The passing gate transcript includes this isolated negative preflight control.
        # Keep the original transcript untouched for receipt and lane assertions.
        panic_check = replace(
            res,
            stdout=_PREFLIGHT_PANIC_CONTROL.sub("", res.stdout),
            stderr=_PREFLIGHT_PANIC_CONTROL.sub("", res.stderr),
        )
    h.assert_no_panic(panic_check, context)
    if res.returncode != 0:
        raise h.RequirementFailure(
            f"{context}: command {' '.join(cmd)} exited {res.returncode}\nstdout:\n{res.stdout[-1500:]}\nstderr:\n{res.stderr[-1500:]}"
        )
    return res


def _run_case_file_entry(
    design_rel: str, entry: dict, work_tmp: Path, *, use_target_expect: bool = False
) -> None:
    case_id = entry["id"]
    case_src = work_tmp / f"src_{case_id}"
    design_entry = h.stage_example_copy(design_rel, case_src, "design.json")
    edits = entry.get("variant", {}).get("edits") if "variant" in entry else entry.get("edits", [])
    for ed in edits or []:
        fp = case_src / ed["file"]
        text = fp.read_text()
        find_s = ed["find"]
        h.check(find_s in text, f"{case_id}: edit find text missing in {ed['file']}: {find_s!r}")
        fp.write_text(text.replace(find_s, ed["replace"], 1))

    expect_spec = (
        entry.get("target", {}).get("expect")
        if (use_target_expect and "target" in entry)
        else (entry.get("expect") or entry.get("today"))
    )
    h.check(expect_spec is not None, f"{case_id}: missing expectation block")
    target_step = expect_spec["step"]
    expected_exit = expect_spec["exit"]
    graph = work_tmp / f"{case_id}.graph"

    outputs: list[h.CliResult] = []
    for idx, cmd_tpl in enumerate(entry["commands"]):
        args = [
            tok.replace("{design}", str(design_entry))
            .replace("{graph}", str(graph))
            .replace("{dir}", str(case_src))
            for tok in cmd_tpl
        ]
        is_src = args[0] in ("validate", "build") and "{design}" in " ".join(cmd_tpl)
        res = h.run_cli(args, source_compile=is_src)
        h.assert_no_panic(res, f"{case_id} step {idx}")
        outputs.append(res)
        if idx < target_step:
            h.assert_ok(res, f"{case_id} pre-step {idx}")
        if idx == target_step:
            break

    last = outputs[target_step]
    if expected_exit == 0:
        h.assert_ok(last, f"{case_id} step {target_step}")
    else:
        exp_toks = []
        for tok in expect_spec.get("contains", []):
            if tok.startswith("required physical endpoint pkg/die/"):
                exp_toks.extend(["required physical endpoint", tok.split("required physical endpoint ", 1)[1]])
            else:
                exp_toks.append(tok)
        h.assert_negative(
            last,
            context=f"{case_id} step {target_step}",
            expected_tokens=exp_toks,
            build_graph_dir=graph if entry["commands"][target_step][0] == "build" else None,
        )
    if expected_exit == 0:
        for tok in expect_spec.get("contains", []):
            h.check(tok in last.combined, f"{case_id} step {target_step} missing token {tok!r}\noutput:\n{last.combined[:1500]}")
    for chk in entry.get("checks", []):
        c_step = chk["step"]
        if c_step < len(outputs):
            for tok in chk.get("contains", []):
                h.check(tok in outputs[c_step].combined, f"{case_id} check step {c_step} missing token {tok!r}")


def _dod7_required_docs() -> list[Path]:
    docs = [
        h.REPO_ROOT / "README.md",
        h.REPO_ROOT / "AGENTS.md",
        h.REPO_ROOT / "docs/architecture.md",
        h.REPO_ROOT / "docs/quickstart.md",
        h.REPO_ROOT / "docs/agent-cli-guide.md",
        h.REPO_ROOT / "docs/agent-workflow.md",
        h.REPO_ROOT / "docs/known-limitations.md",
    ]
    docs.extend(sorted((h.REPO_ROOT / "docs/contracts").glob("*.md")))
    docs.extend(sorted((h.REPO_ROOT / "docs/site/cli/docs").rglob("*.md")))
    docs.extend(sorted((h.REPO_ROOT / "docs/wiki").glob("*.html")))
    wiki_readme = h.REPO_ROOT / "docs/wiki/README.md"
    if wiki_readme.is_file():
        docs.append(wiki_readme)
    return docs


def _scan_doc_retired_drift(paths: list[Path]) -> list[str]:
    neg_cues = (
        "gone",
        "removed",
        "retired",
        "no ",
        "not ",
        "never",
        "without",
        "don't",
        "do not",
        "dropped",
        "no longer",
        "rejected",
        "refused",
        "instead of",
        "replaced by",
    )
    active_archive_cues = ("rejected", "removed", "retired", "gone", "no longer", "replaced by")
    findings: list[str] = []
    for fp in paths:
        if not fp.is_file():
            findings.append(f"missing required doc: {fp.relative_to(h.REPO_ROOT)}")
            continue
        rel = fp.relative_to(h.REPO_ROOT).as_posix()
        lines = fp.read_text(errors="replace").splitlines()
        for line_no, line in enumerate(lines, 1):
            low = line.lower()
            next_low = lines[line_no].lower() if line_no < len(lines) else ""
            window = f"{low} {next_low}"
            for term in (
                "computwin mcp",
                "mcp server",
                "--yaml",
                ".yaml",
                ".star",
                "starlark",
                "racktwin.",
                "racktwin_",
                "projection v3",
                "machine.structure.yaml",
            ):
                if term == ".star" and not re.search(r"\.star\b", low):
                    continue
                if term in low and not any(c in window for c in neg_cues):
                    findings.append(f"{rel}:{line_no} unretired {term!r}: {line.strip()[:140]}")
            if "fabric-mcp" in low:
                # Active Cargo commands or live crate paths are drift even inside historical-note files
                if ("cargo " in low and "-p fabric-mcp" in low) or (
                    "crates/fabric-mcp/" in low and not any(c in window for c in neg_cues)
                ) or (not any(c in window for c in neg_cues)):
                    findings.append(f"{rel}:{line_no} active fabric-mcp reference: {line.strip()[:140]}")
            for arch_term in ("system-model.json", "query-index"):
                if arch_term in low and not any(c in window for c in active_archive_cues):
                    findings.append(f"{rel}:{line_no} active {arch_term!r} reference: {line.strip()[:140]}")
    return findings


def _ticket_unchecked_boxes(path: Path) -> list[str]:
    return [ln.strip() for ln in path.read_text(errors="replace").splitlines() if re.match(r"^\s*-\s+\[\s\]", ln)]


def _ticket_is_open(path: Path) -> bool:
    for ln in path.read_text(errors="replace").splitlines()[:15]:
        m = re.match(r"^\s*(?:-\s*)?Status:\s*(.+)$", ln, re.IGNORECASE)
        if m:
            val = m.group(1).strip().lower()
            if val.startswith(("open", "in progress", "in_progress")):
                return True
    return False


# ---------------------------------------------------------------------------
# Feature 12: R4 (1318) Meta F16 Historical Budget Attribution (5 cases)
# ---------------------------------------------------------------------------


@case(
    "F12-T1-01",
    tier=1,
    features=("F12",),
    title="meta-f16-inspired validates, builds model.sqlite v1, and passes source-retired analyze",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #12",
)
def test_f12_t1_01_meta_f16_validate_build_and_analyze() -> None:
    with h.temp_workspace("f12_t1_01_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/meta-f16-inspired", src, "design.json")
        graph = tmp / "mf16.graph"
        val_json, insp_json = h.source_retire_roundtrip(
            src, "design.json", graph, require_checked=True, run_analyze_reachability=True
        )
        h.check(val_json.get("passed") is True, f"meta-f16-inspired validate failed: {val_json}")
        h.check(insp_json.get("format") == "computwin.model.v1", f"unexpected inspect format: {insp_json.get('format')}")
        ana = h.assert_ok(
            h.run_cli(["analyze", str(graph), "--reachability"], source_compile=False, stage_timing=True),
            "meta-f16 analyze",
            forbid_flat=True,
            forbid_query_fallback=True,
        )
        h.check(ana.elapsed_s < 30.0, f"meta-f16 analyze took {ana.elapsed_s:.2f}s (>=30s)")


@case(
    "F12-T1-02",
    tier=1,
    features=("F12",),
    title="corpus-shards.json mid shard & xl-tests.json integrity + mid-shard local builds",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #12",
)
def test_f12_t1_02_mid_shard_integrity_and_local_builds() -> None:
    shards_doc = json.loads((h.REPO_ROOT / "tests/verilog/oracles/corpus-shards.json").read_text())
    h.check(shards_doc.get("schema") == "computwin.corpus-shards/v1", f"unexpected shards schema: {shards_doc.get('schema')}")
    h.check(float(shards_doc["node_slowness"]["epyc"]) > 1.0, "expected epyc node_slowness > 1.0")
    mid = next((s for s in shards_doc.get("shards", []) if s.get("name") == "mid"), None)
    h.check(mid is not None, "missing mid shard in corpus-shards.json")
    h.check("examples/designs/meta-f16-inspired/design.v" in mid.get("designs", []), "mid shard missing meta-f16-inspired")
    h.check(mid.get("design_workers") == 3, f"expected mid.design_workers == 3, got {mid.get('design_workers')}")
    h.check(mid.get("cpus") == 32 and mid.get("peak_gb", 0) >= 33, f"unexpected mid shard limits: {mid}")
    for d in mid["designs"]:
        h.check((h.REPO_ROOT / d).is_file(), f"mid shard references missing design: {d}")

    xl_doc = json.loads((h.REPO_ROOT / "deploy/diag/xl-tests.json").read_text())
    h.check(xl_doc.get("schema") == "computwin.xl-test-registry/v1", f"unexpected xl schema: {xl_doc.get('schema')}")
    for entry in xl_doc.get("tests", []):
        h.check((h.REPO_ROOT / entry["file"]).is_file(), f"xl-tests.json missing file {entry.get('file')}")

    with h.temp_workspace("f12_t1_02_") as tmp:
        for rel in (
            "examples/designs/meta-f16-inspired",
            "examples/designs/cm2-hypercube",
            "examples/designs/riscv-hall",
        ):
            name = Path(rel).name
            src = tmp / f"src_{name}"
            entry = h.stage_example_copy(rel, src, "design.json")
            graph = tmp / f"{name}.graph"
            h.assert_ok(h.run_cli(["validate", str(entry), "--format", "json"], source_compile=True), f"validate {name}")
            h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], source_compile=True), f"build {name}")
            h.verify_built_model_dir(graph)


@case(
    "F12-T1-03",
    tier=1,
    features=("F12",),
    title="RT-ARCH-1318 ticket closed with epyc Meta F16 resolution-budget attribution recorded",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #12",
    pending_milestone="M5",
    pending_reason="RT-ARCH-1318 historical Meta F16 watchdog budget attribution on epyc still open",
)
def test_f12_t1_03_ticket_1318_budget_attribution_closed() -> None:
    t1318 = h.REPO_ROOT / "docs/tickets/1318-complete-meta-f16-term-comparison-within-the-resolution-budget.md"
    h.check(t1318.is_file(), f"missing {t1318}")
    h.check(not _ticket_is_open(t1318), "RT-ARCH-1318 Status is still open")
    unchecked = _ticket_unchecked_boxes(t1318)
    h.check(not unchecked, f"RT-ARCH-1318 still has unchecked boxes: {unchecked}")
    txt = t1318.read_text(errors="replace").lower()
    h.check("epyc" in txt and ("attribution" in txt or "identified" in txt or "competing" in txt), "RT-ARCH-1318 missing epyc attribution summary")


@case(
    "F12-T1-04",
    tier=1,
    features=("F12",),
    title="Cluster-gated epyc Meta F16 historical comparison (1c4ded701464 vs HEAD)",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #12",
    cluster_gated=True,
)
def test_f12_t1_04_cluster_1318_epyc_historical_comparison() -> None:
    for ref in ("1c4ded701464", "HEAD"):
        res_ref = h.run_subprocess(["git", "rev-parse", "--verify", f"{ref}^{{commit}}"], with_hdl_bin=False)
        h.assert_ok(res_ref, f"git rev-parse {ref}")
    k8s_script = h.REPO_ROOT / "deploy/diag/run-k8s-job.sh"
    h.check(k8s_script.is_file(), f"missing {k8s_script}")
    _assert_subsuite_ok(["bash", "-n", str(k8s_script)], context="bash -n run-k8s-job.sh", with_hdl_bin=False)

    shards_doc = json.loads((h.REPO_ROOT / "tests/verilog/oracles/corpus-shards.json").read_text())
    mid = next((s for s in shards_doc.get("shards", []) if s.get("name") == "mid"), None)
    h.check(mid is not None and "examples/designs/meta-f16-inspired/design.v" in mid.get("designs", []), "mid shard missing meta-f16-inspired")
    h.check(mid.get("design_workers") == 3 and mid.get("cpus") == 32 and mid.get("peak_gb", 0) >= 33, f"mid shard budget mismatch: {mid}")

    with h.temp_workspace("f12_t1_04_pre_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/meta-f16-inspired", src, "design.json")
        h.assert_ok(h.run_cli(["validate", str(entry), "--format", "json"], source_compile=True), "local validate meta-f16")
        graph = tmp / "mf16.graph"
        h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], source_compile=True), "local build meta-f16")
        h.verify_built_model_dir(graph)
        h.assert_ok(
            h.run_cli(["analyze", str(graph), "--reachability"], source_compile=False, stage_timing=True),
            "local analyze meta-f16",
            forbid_flat=True,
            forbid_query_fallback=True,
        )

    h.require_cluster("RT-ARCH-1318 epyc historical comparison requires cluster (COMPUTWIN_CLUSTER=1)")

    _compare_corpus_history(['1c4ded701464', 'HEAD'], "examples/designs/meta-f16-inspired/design.v")


@case(
    "F12-T1-05",
    tier=1,
    features=("F12",),
    title="meta-f16-inspired resource_budgets enforcement & zero flat expansion",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #12",
)
def test_f12_t1_05_meta_f16_resource_budgets_and_zero_flat() -> None:
    with h.temp_workspace("f12_t1_05_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/meta-f16-inspired", src, "design.json")
        doc = json.loads(entry.read_text())
        doc["resource_budgets"] = {
            "elaboration_seconds": 120,
            "constraint_seconds": 120,
            "resolution_seconds": 120,
        }
        entry.write_text(json.dumps(doc, indent=2) + "\n")
        graph = tmp / "mf16.graph"
        h.assert_ok(h.run_cli(["validate", str(entry), "--format", "json"], source_compile=True, stage_timing=True), "validate budgeted meta-f16", forbid_flat=True)
        h.assert_ok(h.run_cli(["build", "--require-checked", str(entry), "-o", str(graph)], source_compile=True, stage_timing=True), "build budgeted meta-f16", forbid_flat=True)
        h.verify_built_model_dir(graph, require_checked=True)
        h.assert_ok(
            h.run_cli(["analyze", str(graph), "--reachability"], source_compile=False, stage_timing=True),
            "analyze budgeted meta-f16",
            forbid_flat=True,
            forbid_query_fallback=True,
        )


# ---------------------------------------------------------------------------
# Feature 13: R4 (1704) Summit Hop Runtime Variance Attribution (5 cases)
# ---------------------------------------------------------------------------


@case(
    "F13-T1-01",
    tier=1,
    features=("F13",),
    title="showcase-summit validates, builds model.sqlite, and passes source-retired analyze",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #13",
)
def test_f13_t1_01_showcase_summit_validate_build_analyze() -> None:
    with h.temp_workspace("f13_t1_01_") as tmp:
        src = tmp / "src"
        h.stage_example_copy("examples/designs/showcase-summit", src, "design.json")
        graph = tmp / "summit.graph"
        val_json, insp_json = h.source_retire_roundtrip(
            src, "design.json", graph, require_checked=True, run_analyze_reachability=True
        )
        h.check(val_json.get("passed") is True, f"showcase-summit validate failed: {val_json}")
        h.check(insp_json.get("format") == "computwin.model.v1", f"unexpected inspect format: {insp_json.get('format')}")


@case(
    "F13-T1-02",
    tier=1,
    features=("F13",),
    title="showcase-summit source-retired analyze (any/valley-free/AP/bridges) with RSS < 1 GiB",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #13",
)
def test_f13_t1_02_showcase_summit_all_analyze_ops_and_rss() -> None:
    with h.temp_workspace("f13_t1_02_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/showcase-summit", src, "design.json")
        graph = tmp / "summit.graph"
        h.assert_ok(h.run_cli(["build", "--require-checked", str(entry), "-o", str(graph)], source_compile=True), "build summit")
        h.verify_built_model_dir(graph, require_checked=True)
        shutil.rmtree(src)
        for flags in (
            ["--reachability", "--routing", "any"],
            ["--reachability", "--routing", "valley-free"],
            ["--articulation-points"],
            ["--bridges"],
        ):
            res = h.assert_ok(
                h.run_cli(["analyze", str(graph), *flags], source_compile=False, stage_timing=True, measure_rss=True),
                f"summit {flags}",
                forbid_flat=True,
                forbid_query_fallback=True,
            )
            if res.max_rss_bytes is not None:
                h.check(res.max_rss_bytes < 1024**3, f"summit {flags} RSS >= 1 GiB: {res.max_rss_bytes / 1024**3:.2f} GiB")


@case(
    "F13-T1-03",
    tier=1,
    features=("F13",),
    title="RT-ARCH-1704 ticket closed with same-host 3a74629a2316 vs e491ca628535 attribution",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #13",
    pending_milestone="M5",
    pending_reason="RT-ARCH-1704 Summit hop runtime variance same-host attribution still open",
)
def test_f13_t1_03_ticket_1704_variance_attribution_closed() -> None:
    t1704 = h.REPO_ROOT / "docs/tickets/1704-explain-summit-hop-comparison-runtime-variance.md"
    h.check(t1704.is_file(), f"missing {t1704}")
    h.check(not _ticket_is_open(t1704), "RT-ARCH-1704 Status is still Open")
    unchecked = _ticket_unchecked_boxes(t1704)
    h.check(not unchecked, f"RT-ARCH-1704 still has unchecked boxes: {unchecked}")
    txt = t1704.read_text(errors="replace")
    h.check("3a74629a2316" in txt and "e491ca628535" in txt, "RT-ARCH-1704 missing historical commit IDs")


@case(
    "F13-T1-04",
    tier=1,
    features=("F13",),
    title="Cluster-gated epyc Summit contrast (3a74629a2316 vs e491ca628535 vs HEAD)",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #13",
    cluster_gated=True,
)
def test_f13_t1_04_cluster_1704_epyc_summit_contrast() -> None:
    for ref in ("3a74629a2316", "e491ca628535", "HEAD"):
        h.assert_ok(h.run_subprocess(["git", "rev-parse", "--verify", f"{ref}^{{commit}}"], with_hdl_bin=False), f"git rev-parse {ref}")
    k8s_script = h.REPO_ROOT / "deploy/diag/run-k8s-job.sh"
    h.check(k8s_script.is_file(), f"missing {k8s_script}")
    _assert_subsuite_ok(["bash", "-n", str(k8s_script)], context="bash -n run-k8s-job.sh", with_hdl_bin=False)

    shards_doc = json.loads((h.REPO_ROOT / "tests/verilog/oracles/corpus-shards.json").read_text())
    mid = next((s for s in shards_doc.get("shards", []) if s.get("name") == "mid"), None)
    h.check(mid is not None and "examples/designs/showcase-summit/design.v" in mid.get("designs", []), "mid shard missing showcase-summit")

    with h.temp_workspace("f13_t1_04_pre_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/showcase-summit", src, "design.json")
        h.assert_ok(h.run_cli(["validate", str(entry), "--format", "json"], source_compile=True), "local validate summit")
        graph = tmp / "summit.graph"
        h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], source_compile=True), "local build summit")
        h.verify_built_model_dir(graph)
        h.assert_ok(
            h.run_cli(["analyze", str(graph), "--reachability"], source_compile=False, stage_timing=True),
            "local analyze summit",
            forbid_flat=True,
            forbid_query_fallback=True,
        )

    h.require_cluster("RT-ARCH-1704 epyc contrast requires cluster (COMPUTWIN_CLUSTER=1)")

    _compare_corpus_history(['3a74629a2316', 'e491ca628535', 'HEAD'], "examples/designs/showcase-summit/design.v")


@case(
    "F13-T1-05",
    tier=1,
    features=("F13",),
    title="showcase-summit repeated analyze (dir vs model.sqlite, cold vs warm) SHA-256 invariance & <15s",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #13",
)
def test_f13_t1_05_showcase_summit_repeated_analyze_invariance() -> None:
    with h.temp_workspace("f13_t1_05_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/showcase-summit", src, "design.json")
        graph = tmp / "summit.graph"
        h.assert_ok(h.run_cli(["build", "--require-checked", str(entry), "-o", str(graph)], source_compile=True), "build summit")
        h.verify_built_model_dir(graph, require_checked=True)
        shutil.rmtree(src)
        db_sha = h.sha256_file(graph / "model.sqlite")
        seal_sha = h.sha256_file(graph / "trust/model.sqlite.json")

        r1 = h.assert_ok(
            h.run_cli(["analyze", str(graph), "--reachability"], source_compile=False, stage_timing=True),
            "summit dir cold",
            forbid_flat=True,
            forbid_query_fallback=True,
        )
        r2 = h.assert_ok(
            h.run_cli(["analyze", str(graph / "model.sqlite"), "--reachability"], source_compile=False, stage_timing=True),
            "summit sqlite warm",
            forbid_flat=True,
            forbid_query_fallback=True,
        )
        h.check(h.strip_analyze_times(r1.stdout) == h.strip_analyze_times(r2.stdout), "dir vs sqlite analyze mismatch on summit")
        h.check(r1.elapsed_s < 15.0 and r2.elapsed_s < 15.0, f"summit analyze too slow: {r1.elapsed_s:.2f}s / {r2.elapsed_s:.2f}s")
        h.check(h.sha256_file(graph / "model.sqlite") == db_sha, "model.sqlite mutated")
        h.check(h.sha256_file(graph / "trust/model.sqlite.json") == seal_sha, "seal mutated")


# ---------------------------------------------------------------------------
# Feature 14: R4 (DoD 7) Release Docs & Retired-Path Cleanup (5 cases)
# ---------------------------------------------------------------------------


@case(
    "F14-T1-01",
    tier=1,
    features=("F14",),
    title="DoD 7: All release docs describe site-to-die & v1 formats with zero retired MCP/YAML/Starlark/system-model.json drift",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #14",
    pending_milestone="M5",
    pending_reason="DoD 7 doc cleanup across agent-cli-guide.md, system-model.md, and contracts/*.md still pending M5",
)
def test_f14_t1_01_dod7_release_docs_full_audit() -> None:
    core_docs = (
        h.REPO_ROOT / "README.md",
        h.REPO_ROOT / "AGENTS.md",
        h.REPO_ROOT / "docs/architecture.md",
        h.REPO_ROOT / "docs/quickstart.md",
        h.REPO_ROOT / "docs/agent-cli-guide.md",
    )
    for fp in core_docs:
        h.check(fp.is_file(), f"missing core doc: {fp}")
        txt = fp.read_text(errors="replace")
        h.check("site-to-die" in txt.lower() or "site to die" in txt.lower(), f"{fp.name} missing site-to-die coverage")

    combined_core = "\n".join(fp.read_text(errors="replace") for fp in core_docs)
    conventions = (h.REPO_ROOT / "docs/contracts/verilog-design-conventions.md").read_text(errors="replace")
    all_core_plus_conv = combined_core + "\n" + conventions
    for fmt_id in ("computwin.model.v1", "computwin.design.v1", "computwin.specifications.v1"):
        h.check(fmt_id in all_core_plus_conv, f"core docs missing v1 format identifier {fmt_id}")
    h.check("computwin.model.v1" in (h.REPO_ROOT / "docs/architecture.md").read_text(errors="replace"), "docs/architecture.md missing computwin.model.v1")

    findings = _scan_doc_retired_drift(_dod7_required_docs())
    h.check(not findings, "DoD 7 retired-path doc drift found:\n  " + "\n  ".join(findings[:20]))


@case(
    "F14-T1-02",
    tier=1,
    features=("F14",),
    title="Live CLI & JSON v1 format identifier truth (validate, validation-report-v1, inspect, target)",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #14",
)
def test_f14_t1_02_live_cli_v1_format_identifiers_truth() -> None:
    conventions = (h.REPO_ROOT / "docs/contracts/verilog-design-conventions.md").read_text(errors="replace")
    for tok in ("computwin.design.v1", "computwin.specifications.v1", "computwin.model.v1"):
        h.check(tok in conventions, f"verilog-design-conventions.md missing {tok}")

    with h.temp_workspace("f14_t1_02_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/minimal-leaf-spine", src)
        graph = tmp / "mls.graph"
        h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], source_compile=True), "build mls")
        h.verify_built_model_dir(graph)

        val_doc = h.parse_json_stdout(
            h.assert_ok(h.run_cli(["validate", str(graph), "--format", "json"], source_compile=False), "validate json"),
            "validate json",
        )
        h.check(val_doc.get("format") == "computwin.validate-json/v1", f"unexpected validate format: {val_doc.get('format')}")

        vr_doc = h.parse_json_stdout(
            h.assert_ok(h.run_cli(["validate", str(graph), "--format", "validation-report-v1"], source_compile=False), "validation-report-v1"),
            "validation-report-v1",
        )
        h.check(vr_doc.get("schema") == "computwin.validation-report/v1", f"unexpected report schema: {vr_doc.get('schema')}")

        insp_doc = h.parse_json_stdout(
            h.assert_ok(h.run_cli(["inspect", str(graph)], source_compile=False), "inspect json"),
            "inspect json",
        )
        h.check(insp_doc.get("format") == "computwin.model.v1", f"unexpected inspect format: {insp_doc.get('format')}")

        for sub in ("describe", "brief", "guide"):
            tdoc = h.parse_json_stdout(
                h.assert_ok(h.run_cli(["target", sub, str(graph / "model.sqlite"), "--json"], source_compile=False), f"target {sub}"),
                f"target {sub}",
            )
            h.check(str(tdoc.get("format", "")).startswith("computwin.target-") and str(tdoc.get("format", "")).endswith(".v1"), f"bad target {sub} format: {tdoc.get('format')}")


@case(
    "F14-T1-03",
    tier=1,
    features=("F14",),
    title="No pages for retired paths in docs/ and mkdocs.yml matches .github/workflows/docs.yml output dir",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #14",
)
def test_f14_t1_03_no_retired_doc_pages_and_mkdocs_parity() -> None:
    retired_stems = ("intent-expansion", "starlark", "mcp-server", "fabric-mcp", "yaml-dsl")
    for p in (h.REPO_ROOT / "docs").rglob("*"):
        if p.is_file():
            rel = p.relative_to(h.REPO_ROOT / "docs").as_posix()
            if rel.startswith("tickets/") or rel.startswith("reviews/"):
                continue
            low = p.name.lower()
            for stem in retired_stems:
                h.check(stem not in low, f"found retired-path doc page: docs/{rel}")

    mkdocs = (h.REPO_ROOT / "docs/site/cli/mkdocs.yml").read_text(errors="replace")
    wf = (h.REPO_ROOT / ".github/workflows/docs.yml").read_text(errors="replace")
    h.check("site/docs/computwin" in mkdocs and "site/docs/computwin" in wf, "mkdocs.yml site_dir and docs.yml upload path mismatch")


@case(
    "F14-T1-04",
    tier=1,
    features=("F14",),
    title="CLI --help across all documented subcommands & validate --checks list truth",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #14",
)
def test_f14_t1_04_cli_help_all_subcommands_and_checks_list() -> None:
    top_help = h.assert_ok(h.run_cli(["--help"], source_compile=False), "top --help")
    for sub in (
        "validate",
        "build",
        "inspect",
        "analyze",
        "route",
        "view",
        "target",
        "trace",
        "simulate",
        "design",
        "gather",
        "plan",
        "diff",
        "artifacts",
    ):
        h.check(sub in top_help.stdout, f"subcommand {sub!r} missing from top --help")
        sub_help = h.assert_ok(h.run_cli([sub, "--help"], source_compile=False), f"{sub} --help")
        h.check(len(sub_help.stdout.strip()) > 40, f"unexpectedly short --help for {sub}")
    checks_res = h.assert_ok(
        h.run_cli(["validate", "--checks", "list", str(h.REPO_ROOT / "examples/designs/minimal-leaf-spine/design.v")], source_compile=True),
        "validate --checks list",
    )
    for expected_code in ("E2:NicCoverage", "P2:PowerLinkCompatibility", "P3:PowerLoadSourced"):
        h.check(expected_code in checks_res.combined, f"expected check {expected_code} in --checks list:\n{checks_res.combined}")


@case(
    "F14-T1-05",
    tier=1,
    features=("F14",),
    title="learning-path.html & quickstart.md live walkthroughs + target query --context caller-context.v1",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #14",
)
def test_f14_t1_05_learning_path_and_quickstart_live_walkthrough() -> None:
    lp = h.REPO_ROOT / "docs/wiki/learning-path.html"
    qs = h.REPO_ROOT / "docs/quickstart.md"
    h.check(lp.is_file() and lp.stat().st_size > 1024, f"missing or empty {lp}")
    h.check(qs.is_file() and "site-to-die" in qs.read_text(errors="replace"), "quickstart.md missing site-to-die walkthrough")
    h.check("computwin" in lp.read_text(errors="replace"), "learning-path.html missing computwin guidance")

    with h.temp_workspace("f14_t1_05_") as tmp:
        # 1. minimal-leaf-spine build + target query --context computwin.caller-context.v1
        src_mls = tmp / "src_mls"
        e_mls = h.stage_example_copy("examples/designs/minimal-leaf-spine", src_mls)
        g_mls = tmp / "mls.graph"
        h.assert_ok(h.run_cli(["build", str(e_mls), "-o", str(g_mls)], source_compile=True), "build mls")
        h.verify_built_model_dir(g_mls)
        ctx_p = tmp / "caller_ctx.json"
        ctx_p.write_text(json.dumps({"format": "computwin.caller-context.v1", "isa": "rv32i", "os": "bare metal", "toolchain": "clang 17"}))
        tq = h.parse_json_stdout(
            h.assert_ok(
                h.run_cli(
                    ["target", "query", str(g_mls / "model.sqlite"), "--operation", "list", "--arguments", '{"kinds":["device"],"page_size":50}', "--context", str(ctx_p), "--json"],
                    source_compile=False,
                ),
                "target query --context",
            ),
            "target query --context",
        )
        h.check(len(tq.get("items", [])) == 11, f"expected 11 devices, got {len(tq.get('items', []))}")

        # 2. site-to-die checked build + ports + trace
        src_s2d = tmp / "src_s2d"
        e_s2d = h.stage_example_copy("examples/designs/site-to-die", src_s2d)
        g_s2d = tmp / "s2d.graph"
        h.assert_ok(h.run_cli(["build", str(e_s2d), "--require-checked", "-o", str(g_s2d)], source_compile=True), "build s2d")
        h.verify_built_model_dir(g_s2d, require_checked=True)
        h.assert_ok(h.run_cli(["target", "describe", str(g_s2d / "model.sqlite"), "--json"], source_compile=False), "target describe s2d")
        h.assert_ok(h.run_cli(["ports", str(g_s2d), "SITE/hall/row/racks[0]/rack/nodes[0]/node/board/pkg/die"], source_compile=False), "ports die")
        h.assert_ok(
            h.run_cli(["trace", str(g_s2d), "--from", "SITE/hall/row/racks[0]/rack/nodes[0]/node/board/pkg/die/tx", "--to", "SITE/hall/row/racks[1]/rack/nodes[0]/node/board/pkg/die/rx"], source_compile=False),
            "trace s2d",
        )


# ---------------------------------------------------------------------------
# Feature 15: R4 (DoD 6) Open P1 & Manifest Verification (5 cases)
# ---------------------------------------------------------------------------


@case(
    "F15-T1-01",
    tier=1,
    features=("F15",),
    title="DoD 6: PRIORITIES.md 'Repository review findings' has zero open P1s",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #15",
)
def test_f15_t1_01_priorities_repository_review_zero_open_p1s() -> None:
    prio_path = h.REPO_ROOT / "docs/tickets/PRIORITIES.md"
    lines = prio_path.read_text(errors="replace").splitlines()
    in_sec = False
    sec_lines: list[tuple[int, str]] = []
    for idx, ln in enumerate(lines, 1):
        if ln.startswith("## Repository review findings"):
            in_sec = True
            continue
        if in_sec and ln.startswith("## "):
            break
        if in_sec:
            sec_lines.append((idx, ln))
    h.check(len(sec_lines) > 0, "missing '## Repository review findings' section in PRIORITIES.md")
    for idx, ln in sec_lines:
        if ln.lstrip().startswith("- "):
            h.check("(P1" not in ln and "Priority: P1" not in ln, f"PRIORITIES.md:{idx} open P1 under Repository review findings: {ln}")
            m = re.search(r"\(([^)]+\.md)\)", ln)
            if m:
                tpath = h.REPO_ROOT / "docs/tickets" / m.group(1)
                if tpath.is_file():
                    ttxt = tpath.read_text(errors="replace")
                    if _ticket_is_open(tpath):
                        h.check(not re.search(r"^\s*(?:-\s*)?Priority:\s*P1\b", ttxt, re.MULTILINE), f"open P1 ticket linked under Repository review findings: {tpath.name}")


@case(
    "F15-T1-02",
    tier=1,
    features=("F15",),
    title="site-to-die/cases.json has zero 'pending' entries and all A1..A19 pass target.expect",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #15",
)
def test_f15_t1_02_site_to_die_zero_pending_and_all_pass() -> None:
    s2d_rel = "examples/designs/site-to-die"
    cases_doc = json.loads((h.REPO_ROOT / s2d_rel / "cases.json").read_text())
    h.check(cases_doc.get("format") == "computwin.site-to-die-cases/v1", f"unexpected format: {cases_doc.get('format')}")
    cases = cases_doc.get("cases", [])
    h.check(len(cases) >= 18, f"expected >=18 site-to-die cases, got {len(cases)}")
    pending = [c["id"] for c in cases if c.get("status") != "pass"]
    h.check(not pending, f"site-to-die/cases.json still has non-pass/pending entries: {pending}")
    with h.temp_workspace("f15_t1_02_") as tmp:
        for entry in cases:
            _run_case_file_entry(s2d_rel, entry, tmp, use_target_expect=True)


@case(
    "F15-T1-03",
    tier=1,
    features=("F15",),
    title="site-to-die-fursoy/cases.json has zero 'pending' entries and executes all F1..F7 cases",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #15",
)
def test_f15_t1_03_site_to_die_fursoy_cases() -> None:
    fursoy_rel = "examples/designs/site-to-die-fursoy"
    cases_doc = json.loads((h.REPO_ROOT / fursoy_rel / "cases.json").read_text())
    h.check(cases_doc.get("format") == "computwin.site-to-die-fursoy-cases/v1", f"unexpected format: {cases_doc.get('format')}")
    cases = cases_doc.get("cases", [])
    h.check(len(cases) >= 7, f"expected >=7 fursoy cases, got {len(cases)}")
    for c in cases:
        if "status" in c:
            h.check(c["status"] == "pass", f"fursoy case {c['id']} status != pass: {c['status']}")
    with h.temp_workspace("f15_t1_03_") as tmp:
        for entry in cases:
            _run_case_file_entry(fursoy_rel, entry, tmp, use_target_expect=False)


@case(
    "F15-T1-04",
    tier=1,
    features=("F15",),
    title="Curated example corpus sweep & validation-outcomes.json oracle match",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #15",
)
def test_f15_t1_04_curated_corpus_and_validation_outcomes() -> None:
    outcomes = json.loads((h.REPO_ROOT / "examples/designs/validation-outcomes.json").read_text())
    h.check(outcomes.get("format") == "computwin.native-example-outcomes.v1", f"unexpected format: {outcomes}")

    passing_examples = (
        ("examples/designs/minimal-leaf-spine", "design.json"),
        ("examples/designs/rack-to-chip", "design.json"),
        ("examples/designs/dual-rail-clos", "design.json"),
        ("examples/designs/lane-shuffle-800g", "design.json"),
        ("examples/designs/oriented-frames", "design.json"),
        ("examples/designs/site-to-die", "design.json"),
        ("examples/designs/xiao-uart-cluster", "design.json"),
        ("examples/designs/nanodc-mixed-media", "design.json"),
        ("examples/designs/dual-row-leaf", "design.json"),
        ("examples/designs/fat-tree-k4", "design.json"),
        ("examples/designs/nvl72-two-racks", "design.json"),
    )
    with h.temp_workspace("f15_t1_04_") as tmp:
        for rel, entry_rel in passing_examples:
            name = Path(rel).name
            src = tmp / f"src_{name}"
            entry = h.stage_example_copy(rel, src, entry_rel)
            val_res = h.assert_ok(h.run_cli(["validate", str(entry), "--format", "json"], source_compile=True), f"validate {name}")
            val_doc = h.parse_json_stdout(val_res, f"validate json {name}")
            h.check(val_doc.get("passed") is True, f"{name} expected validate pass, got {val_doc}")
            graph = tmp / f"{name}.graph"
            h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], source_compile=True), f"build {name}")
            h.verify_built_model_dir(graph)

        for bad_name, exp in outcomes.get("expected_failures", {}).items():
            src_bad = tmp / f"src_{bad_name}"
            entry_bad = h.stage_example_copy(f"examples/designs/{bad_name}", src_bad, "design.json")
            res_bad = h.run_cli(["validate", str(entry_bad), "--format", "json"], source_compile=True)
            h.assert_negative(
                res_bad,
                context=f"expected validation failure for {bad_name}",
                expected_tokens=[exp["check_name"]],
            )


@case(
    "F15-T1-05",
    tier=1,
    features=("F15",),
    title="DoD 6 closure: PRIORITIES.md V1 Step 6 open list resolved, RT-ARCH-966 & RT-ARCH-778 closed",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #15",
    pending_milestone="M5",
    pending_reason="PRIORITIES.md V1 Step 6 open items, RT-ARCH-966, and RT-ARCH-778 still open",
)
def test_f15_t1_05_dod6_priorities_step6_and_tickets_closed() -> None:
    prio = (h.REPO_ROOT / "docs/tickets/PRIORITIES.md").read_text(errors="replace")
    # Check V1 Step 6 has no remaining Open: items
    m_v1 = re.search(r"## V1 target:.*?(?=\n## )", prio, re.DOTALL)
    h.check(m_v1 is not None, "missing ## V1 target section in PRIORITIES.md")
    v1_txt = m_v1.group(0)
    h.check("Open:\n" not in v1_txt and "Open:" not in v1_txt, "PRIORITIES.md V1 target Step 6 still lists Open: tickets")

    t966 = h.REPO_ROOT / "docs/tickets/966-validate-on-the-term-track-prints-one-document-per-fault-whatever-the-track.md"
    h.check(not _ticket_is_open(t966), "RT-ARCH-966 is still Open")
    h.check(not _ticket_unchecked_boxes(t966), f"RT-ARCH-966 has unchecked boxes: {_ticket_unchecked_boxes(t966)}")

    t778 = h.REPO_ROOT / "docs/tickets/778-refresh-onboarding-docs-and-catalog.md"
    h.check(not _ticket_is_open(t778), "RT-ARCH-778 is still In Progress/Open")
    h.check(not _ticket_unchecked_boxes(t778), f"RT-ARCH-778 has unchecked boxes: {_ticket_unchecked_boxes(t778)}")


# ---------------------------------------------------------------------------
# Feature 16: R4 (1403) & R5 Normalized Producer Convergence + Ticket/Priority Sync (6 cases)
# ---------------------------------------------------------------------------


@case(
    "F16-T1-01",
    tier=1,
    features=("F16",),
    title="Single model.sqlite v1 writer & zero instance-count thresholds across small/medium/>1000-instance builds",
    requirement="ORIGINAL_REQUEST §R4,§R5, PROJECT.md #16",
)
def test_f16_t1_01_single_normalized_writer_across_scales() -> None:
    with h.temp_workspace("f16_t1_01_") as tmp:
        # 1. Small (minimal-leaf-spine)
        src_s = tmp / "src_small"
        h.stage_example_copy("examples/designs/minimal-leaf-spine", src_s)
        g_s = tmp / "small.graph"
        h.source_retire_roundtrip(src_s, "design.json", g_s, require_checked=True, run_analyze_reachability=True)

        # 2. Medium (rack-to-chip)
        src_m = tmp / "src_med"
        h.stage_example_copy("examples/designs/rack-to-chip", src_m)
        g_m = tmp / "med.graph"
        h.source_retire_roundtrip(src_m, "design.json", g_m, require_checked=True, run_analyze_reachability=True)

        # 3. >1000-instance build (350 repeated pods)
        n_pods = 350
        specs = {
            "format": "computwin.specifications.v1",
            "components": [
                h.make_server_spec("n1k.srv.v1", num_ports=1),
                h.make_switch_spec("n1k.leaf.v1", num_ports=4, switch_tier="leaf"),
                h.make_switch_spec("n1k.spine.v1", num_ports=n_pods, switch_tier="spine"),
                h.make_cable_spec("n1k.fib.v1", length_mm=1500),
            ],
        }
        v = f"""
(* blackbox, rt_spec = "n1k.srv.v1" *) module srv(inout wire uplink); endmodule
(* blackbox, rt_spec = "n1k.leaf.v1" *) module leaf(inout wire [3:0] p); endmodule
(* blackbox, rt_spec = "n1k.spine.v1" *) module spine(inout wire [{n_pods - 1}:0] p); endmodule
(* blackbox, rt_spec = "n1k.fib.v1" *) module fib(inout wire a, b); endmodule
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
        src_l = tmp / "src_1k"
        h.write_project(
            src_l,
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
        g_l = tmp / "big1k.graph"
        h.assert_ok(h.run_cli(["build", "--require-checked", str(src_l / "design.json"), "-o", str(g_l)], source_compile=True, stage_timing=True), "build >1000 instances", forbid_flat=True)
        info = h.verify_built_model_dir(g_l, require_checked=True)
        h.check(int(info["meta"].get("instances", "0")) > 1000, f"expected >1000 instances: {info['meta']}")


@case(
    "F16-T1-02",
    tier=1,
    features=("F16",),
    title="RT-ARCH-1403 tight vs stock resource_budgets normalized model.sqlite table-hash invariance",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #16",
)
def test_f16_t1_02_1403_budget_invariance_across_examples() -> None:
    with h.temp_workspace("f16_t1_02_") as tmp:
        for rel in (
            "examples/designs/minimal-leaf-spine",
            "examples/designs/rack-to-chip",
            "examples/designs/nvl72-one-rack",
        ):
            name = Path(rel).name
            hashes = []
            for label, cmds in (("stock", 200_000), ("tight", 5_000)):
                src = tmp / f"src_{name}_{label}"
                entry = h.stage_example_copy(rel, src, "design.json")
                doc = json.loads(entry.read_text())
                doc["resource_budgets"] = {
                    "elaboration_seconds": 120,
                    "constraint_seconds": 120,
                    "constraint_commands": cmds,
                    "resolution_seconds": 120,
                }
                entry.write_text(json.dumps(doc, indent=2) + "\n")
                graph = tmp / f"g_{name}_{label}.graph"
                h.assert_ok(h.run_cli(["build", "--require-checked", str(entry), "-o", str(graph)], source_compile=True), f"build {name} {label}")
                h.verify_built_model_dir(graph, require_checked=True)
                hashes.append(h.snapshot_table_hashes(graph, exclude_tables=("source_artifact",)))
            h.check(hashes[0] == hashes[1], f"{name}: normalized model.sqlite tables differed across budgets")


@case(
    "F16-T1-03",
    tier=1,
    features=("F16",),
    title="Regression fixture corpus normalized producer convergence via model.sqlite v1 & source retirement",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #16",
)
def test_f16_t1_03_regression_fixtures_normalized_convergence() -> None:
    with h.temp_workspace("f16_t1_03_") as tmp:
        src_st = tmp / "src_switch_tier"
        h.stage_example_copy("tests/fixtures/verilog/switch-tier-instances", src_st, "design.json")
        h.source_retire_roundtrip(src_st, "design.json", tmp / "switch_tier.graph", run_analyze_reachability=False)

        for rel, req_chk in (
            ("tests/fixtures/verilog/ranked-route-stock", True),
            ("tests/fixtures/verilog/ranked-rack-pool", True),
            ("tests/fixtures/verilog/composite-switch", True),
            ("tests/fixtures/verilog/multilane-harness", True),
            ("tests/fixtures/verilog/panel-breakout", False),
            ("tests/fixtures/verilog/warning-disclosures", True),
            ("examples/designs/board-pads", True),
        ):
            name = Path(rel).name
            src_w = tmp / f"src_{name}"
            entry_w = h.stage_example_copy(rel, src_w, "design.json")
            graph_w = tmp / f"{name}.graph"
            cmd = ["build", "--require-checked", str(entry_w), "-o", str(graph_w)] if req_chk else ["build", str(entry_w), "-o", str(graph_w)]
            h.assert_ok(h.run_cli(cmd, source_compile=True), f"build {name}")
            h.verify_built_model_dir(graph_w, require_checked=req_chk)
            shutil.rmtree(src_w)
            insp = h.parse_json_stdout(
                h.assert_ok(h.run_cli(["inspect", str(graph_w)], source_compile=False), f"inspect {name} retired"),
                f"inspect {name}",
            )
            h.check(insp.get("format") == "computwin.model.v1", f"{name} inspect format mismatch: {insp.get('format')}")


@case(
    "F16-T1-04",
    tier=1,
    features=("F16",),
    title="target CLI & consumer convergence on model.sqlite v1 (pagination >1000, export, native/packages)",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #16",
)
def test_f16_t1_04_target_cli_and_consumer_convergence() -> None:
    h.check((h.REPO_ROOT / "native/memdev_observe").is_dir(), "missing native/memdev_observe")
    h.check(any((h.REPO_ROOT / "native/memdev_observe").rglob("*.[ch]")), "missing C/H sources in native/memdev_observe")
    h.check((h.REPO_ROOT / "packages").is_dir() and any((h.REPO_ROOT / "packages").iterdir()), "missing packages/ clients")
    h.check((h.REPO_ROOT / "contracts").is_dir() and any((h.REPO_ROOT / "contracts").iterdir()), "missing contracts/")

    specs = {
        "format": "computwin.specifications.v1",
        "components": [
            h.make_server_spec("pg.srv.v1", num_ports=2),
            h.make_switch_spec("pg.sw.v1", num_ports=64, switch_tier="leaf"),
            h.make_switch_spec("pg.sp.v1", num_ports=16, switch_tier="spine"),
            h.make_cable_spec("pg.cab.v1", length_mm=1500),
            h.make_rack_spec("pg.rack.v1"),
        ],
    }
    v = """
(* blackbox, rt_spec = "pg.srv.v1" *) module srv(inout wire [1:0] uplink); endmodule
(* blackbox, rt_spec = "pg.sw.v1" *) module sw(inout wire [63:0] p); endmodule
(* blackbox, rt_spec = "pg.sp.v1" *) module sp(inout wire [15:0] p); endmodule
(* blackbox, rt_spec = "pg.cab.v1" *) module cab(inout wire a, b); endmodule
module rack32(inout wire [1:0] up);
    wire [63:0] lp;
    sw leaf(.p(lp));
    genvar i;
    generate for (i = 0; i < 30; i = i + 1) begin : hosts
        wire [1:0] h;
        srv s(.uplink(h));
        cab c0(.a(h[0]), .b(lp[2*i]));
        cab c1(.a(h[1]), .b(lp[2*i + 1]));
    end endgenerate
    assign up = lp[61:60];
endmodule
module design;
    wire [15:0] sp_p;
    sp spine(.p(sp_p));
    genvar r;
    generate for (r = 0; r < 8; r = r + 1) begin : racks
        wire [1:0] u;
        rack32 rk(.up(u));
        cab u0(.a(u[0]), .b(sp_p[2*r]));
        cab u1(.a(u[1]), .b(sp_p[2*r + 1]));
    end endgenerate
endmodule
"""
    with h.temp_workspace("f16_t1_04_") as tmp:
        src = tmp / "src"
        h.write_project(src, {"design.v": v, "specifications.json": specs, "design.json": {"format": "computwin.design.v1", "top": "design", "sources": ["design.v"], "specifications": ["specifications.json"], "constraints": []}})
        graph = tmp / "big.graph"
        h.assert_ok(h.run_cli(["build", str(src / "design.json"), "-o", str(graph)], source_compile=True), "build >1000 ports")
        h.verify_built_model_dir(graph)
        db = graph / "model.sqlite"
        with sqlite3.connect(db) as conn:
            sqlite_terms = conn.execute("SELECT COUNT(*) FROM physical_term").fetchone()[0]
        h.check(sqlite_terms <= 20, f"expected normalized shared terms (<=20), got {sqlite_terms}")

        h.assert_ok(h.run_cli(["target", "describe", str(db), "--json"], source_compile=False), "target describe")
        h.assert_ok(h.run_cli(["target", "brief", str(db), "--json"], source_compile=False), "target brief")
        sess_devs = h.target_session_list_all(db, kinds=["device"], page_size=250)
        sess_ports = h.target_session_list_all(db, kinds=["fabric_port"], page_size=250)
        h.check(len(sess_devs) == 249, f"expected 249 devices, got {len(sess_devs)}")
        h.check(len(sess_ports) == 1008, f"expected 1008 fabric_ports, got {len(sess_ports)}")

        res_oneshot = h.run_cli(
            ["target", "query", str(db), "--operation", "list", "--arguments", '{"kinds":["fabric_port"],"page_size":1000}', "--json"],
            source_compile=False,
        )
        h.assert_negative(res_oneshot, context="oneshot >1000 refusal", expected_target_code="CAPABILITY_UNSUPPORTED")

        exp_out = tmp / "devices.jsonl"
        h.assert_ok(h.run_cli(["target", "export", str(db), "--kind", "device", "--output", str(exp_out)], source_compile=False), "target export")
        h.check(exp_out.is_file() and len(exp_out.read_text().splitlines()) == 249, f"expected 249 exported lines in {exp_out}")


@case(
    "F16-T1-05",
    tier=1,
    features=("F16",),
    title="Pathway trace & board copper route check --design reconcile site-to-die model.sqlite with st-board.dsn",
    requirement="ORIGINAL_REQUEST §R4, PROJECT.md #16",
)
def test_f16_t1_05_route_check_design_and_trace_on_site_to_die() -> None:
    with h.temp_workspace("f16_t1_05_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/site-to-die", src, "design.json")
        graph = tmp / "s2d.graph"
        h.assert_ok(h.run_cli(["build", "--require-checked", str(entry), "-o", str(graph)], source_compile=True), "build s2d")
        h.verify_built_model_dir(graph, require_checked=True)

        tr = h.assert_ok(
            h.run_cli(
                [
                    "trace",
                    str(graph / "model.sqlite"),
                    "--verbose",
                    "--from",
                    "SITE/hall/row/racks[0]/rack/nodes[0]/node/board/pkg/die/tx",
                    "--to",
                    "SITE/hall/row/racks[1]/rack/nodes[0]/node/board/pkg/die/rx",
                ],
                source_compile=False,
            ),
            "trace die-to-die on model.sqlite",
        )
        h.check("Path trace" in tr.stdout and "length=" in tr.stdout and "medium=" in tr.stdout, f"incomplete trace:\n{tr.stdout}")

        dsn = src / "board/st-board.dsn"
        h.check(dsn.is_file(), f"missing {dsn}")
        job_path = tmp / "job.json"
        chk_path = tmp / "reconcile.json"
        h.assert_ok(h.run_cli(["route", "job", str(dsn), "-o", str(job_path)], source_compile=False), "route job st-board")
        h.assert_ok(
            h.run_cli(["route", "check", str(job_path), str(dsn), "--design", str(graph / "model.sqlite"), "-o", str(chk_path)], source_compile=False),
            "route check --design site-to-die",
        )
        rep = json.loads(chk_path.read_text())
        h.check(rep.get("summary", {}).get("passed") == 4 and rep.get("summary", {}).get("failed") == 0, f"expected 4 passed, 0 failed in st-board reconcile: {rep}")


@case(
    "F16-T1-06",
    tier=1,
    features=("F16",),
    title="R4 (1403) & R5 Ticket/Priority Sync: RT-ARCH-1403 & all V1 Step 6 tickets closed and synced",
    requirement="ORIGINAL_REQUEST §R4,§R5, PROJECT.md #16",
    pending_milestone="M6",
    pending_reason="RT-ARCH-1403 box 2, V1 Step 6 tickets, and PRIORITIES.md sync await M6 closure",
)
def test_f16_t1_06_1403_and_v1_step6_tickets_synced() -> None:
    t1403 = h.REPO_ROOT / "docs/tickets/1403-publish-one-normalized-system-model.md"
    h.check(not _ticket_is_open(t1403), "RT-ARCH-1403 Status is still In progress/Open")
    h.check(not _ticket_unchecked_boxes(t1403), f"RT-ARCH-1403 has unchecked boxes: {_ticket_unchecked_boxes(t1403)}")

    step6_tickets = (
        "1007-the-latency-fold-falls-back-to-an-expansion-on-the-200mw-domains.md",
        "1017-candidate-searches-switch-tier-link-requests-and-port-pools-build-as-terms.md",
        "1018-isolation-planes-contracts-and-wiring-rules-build-as-terms.md",
        "1019-boards-pin-tables-power-budgets-and-constraint-validation-build-as-terms.md",
        "1020-bandwidth-passive-path-modes-and-optical-tuples-build-as-terms.md",
        "1023-analyze-runs-on-the-term-model.md",
        "1044-root-checks-and-invariants-walk-every-placement.md",
        "1047-the-root-universe-composes-its-children-s-universes-by-reference.md",
        "1913-compose-planes-through-connected-exterior-switches.md",
        "1318-complete-meta-f16-term-comparison-within-the-resolution-budget.md",
        "1704-explain-summit-hop-comparison-runtime-variance.md",
        "1403-publish-one-normalized-system-model.md",
    )
    open_issues: list[str] = []
    for fname in step6_tickets:
        tp = h.REPO_ROOT / "docs/tickets" / fname
        h.check(tp.is_file(), f"missing ticket {tp}")
        if _ticket_is_open(tp):
            open_issues.append(f"{fname}: status open")
        boxes = _ticket_unchecked_boxes(tp)
        if boxes:
            open_issues.append(f"{fname}: {len(boxes)} unchecked box(es)")
    h.check(not open_issues, "V1 Step 6 tickets not closed:\n  " + "\n  ".join(open_issues))

    prio = (h.REPO_ROOT / "docs/tickets/PRIORITIES.md").read_text(errors="replace")
    m_v1 = re.search(r"## V1 target:.*?(?=\n## )", prio, re.DOTALL)
    h.check(m_v1 is not None and "Open:" not in m_v1.group(0), "PRIORITIES.md V1 Step 6 still lists Open: items")


# ---------------------------------------------------------------------------
# Feature 17: Final E2E Suite, Tier 5 Adversarial Hardening & Release Gate (6 cases)
# ---------------------------------------------------------------------------


@case(
    "F17-T1-01",
    tier=1,
    features=("F17",),
    title="E2E suite registry completeness, Tiers 1-4 distribution (216 cases), and run.py classification",
    requirement="ORIGINAL_REQUEST §Acceptance, PROJECT.md #17",
    cluster_gated=False,
)
def test_f17_t1_01_registry_completeness_and_runner_classification() -> None:
    import importlib
    from tests.e2e_v1 import run as runner

    for mod in runner.TEST_MODULES:
        if mod != __name__:
            importlib.import_module(mod)

    all_cases = REGISTRY.all_cases()
    h.check(len(all_cases) == 216, f"expected 216 registered E2E cases, got {len(all_cases)}")
    by_tier = {1: [], 2: [], 3: [], 4: []}
    cluster_cases = []
    for spec, _ in all_cases:
        by_tier[spec.tier].append(spec)
        if spec.cluster_gated:
            cluster_cases.append(spec.case_id)
        if spec.pending_milestone is not None:
            h.check(spec.pending_milestone in {"M1", "M2", "M3", "M4", "M5", "M6"}, f"bad milestone on {spec.case_id}: {spec.pending_milestone}")
            h.check(bool(spec.pending_reason and spec.pending_reason.strip()), f"missing pending_reason on {spec.case_id}")
    h.check(len(by_tier[1]) == 88, f"expected 88 Tier 1 cases, got {len(by_tier[1])}")
    h.check(len(by_tier[2]) == 91, f"expected 91 Tier 2 cases, got {len(by_tier[2])}")
    h.check(len(by_tier[3]) == 22, f"expected 22 Tier 3 cases, got {len(by_tier[3])}")
    h.check(len(by_tier[4]) == 15, f"expected 15 Tier 4 cases, got {len(by_tier[4])}")
    h.check(
        set(cluster_cases) == {"F11-T1-05", "F11-T2-05", "F12-T1-04", "F13-T1-04", "F17-T1-05"},
        f"unexpected cluster_gated case set: {cluster_cases}",
    )
    for fnum in range(1, 18):
        fid = f"F{fnum}"
        t1_f = [s for s in by_tier[1] if fid in s.features]
        t2_f = [s for s in by_tier[2] if fid in s.features]
        t3_f = [s for s in by_tier[3] if fid in s.features]
        t4_f = [s for s in by_tier[4] if fid in s.features]
        h.check(len(t1_f) >= 5, f"{fid} has only {len(t1_f)} Tier 1 cases (<5)")
        h.check(len(t2_f) >= 5, f"{fid} has only {len(t2_f)} Tier 2 cases (<5)")
        h.check(len(t3_f) >= 1, f"{fid} has 0 Tier 3 cases")
        h.check(len(t4_f) >= 1, f"{fid} has 0 Tier 4 cases")

    py = _python3_bin()
    res_list = _assert_subsuite_ok([py, str(h.REPO_ROOT / "tests/e2e_v1/run.py"), "--list"], context="run.py --list", with_hdl_bin=False)
    h.check("F17-T1-01" in res_list.stdout and "F1-T1-01" in res_list.stdout, "run.py --list missing cases")
    from unittest.mock import patch
    from tests.e2e_v1.registry import Registry

    calibration = Registry()

    @calibration.register("CONTROL", 1, ("F17",), "Deliberate failure", "Runner calibration",
                          pending_milestone="M1", pending_reason="Exercise pending classification")
    def fail_control():
        raise h.RequirementFailure("deliberately unmet requirement")

    with patch.object(runner, "REGISTRY", calibration), h.temp_workspace("f17_t1_01_") as tmp:
        for mode, exit_code, classification in (
            ("strict", 1, "UNEXPECTED_FAILURE"), ("preflight", 0, "EXPECTED_PENDING_M1"),
        ):
            report = tmp / f"{mode}.json"
            actual_exit = runner.main(["--mode", mode, "--case", "CONTROL", "--json-out", str(report)])
            result, = json.loads(report.read_text())["results"]
            h.check(actual_exit == exit_code, f"{mode} control returned {actual_exit}")
            h.check(result["classification"] == classification, f"{mode} misclassified control: {result}")


@case(
    "F17-T1-02",
    tier=1,
    features=("F17",),
    title="strict_docs.py passes on tests/docs & docs/site/cli/tests + source-retirement isolation",
    requirement="ORIGINAL_REQUEST §Acceptance, PROJECT.md #17",
)
def test_f17_t1_02_strict_docs_and_source_retirement() -> None:
    strict_docs = h.REPO_ROOT / "deploy/diag/strict_docs.py"
    h.check(strict_docs.is_file(), f"missing {strict_docs}")
    _assert_subsuite_ok([_python3_bin(), str(strict_docs), str(h.REPO_ROOT / "tests/docs"), "test_*.py"], context="strict_docs tests/docs")
    _assert_subsuite_ok([_python3_bin(), str(strict_docs), str(h.REPO_ROOT / "docs/site/cli/tests"), "test_*.py"], context="strict_docs docs/site/cli/tests")

    with h.temp_workspace("f17_t1_02_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/minimal-leaf-spine", src, "design.json")
        blocked = h.run_cli(["validate", str(entry)], source_compile=False)
        h.assert_negative(blocked, context="source validate blocked under source_compile=False")
        graph = tmp / "mls.graph"
        h.source_retire_roundtrip(src, "design.json", graph, run_analyze_reachability=True)


@case(
    "F17-T1-03",
    tier=1,
    features=("F17",),
    title="Client & workload subsuites (npm contracts, Python TargetSession, budget scheduler, riscv_life JS)",
    requirement="ORIGINAL_REQUEST §Acceptance, PROJECT.md #17",
)
def test_f17_t1_03_client_and_workload_subsuites() -> None:
    py = _python3_bin()
    py_src = str(h.REPO_ROOT / "python/computwin_topology/src")
    _assert_subsuite_ok(["npm", "run", "test:contracts"], context="npm run test:contracts", with_hdl_bin=False)
    _assert_subsuite_ok(
        [py, "-m", "unittest", str(h.REPO_ROOT / "python/computwin_topology/tests/test_target_session.py")],
        context="python unittest test_target_session.py",
        with_hdl_bin=True,
        extra_env={"PYTHONPATH": py_src},
    )
    _assert_subsuite_ok([py, str(h.REPO_ROOT / "deploy/diag/test_budget_scheduler.py")], context="test_budget_scheduler.py", with_hdl_bin=False)
    _assert_subsuite_ok(["node", str(h.REPO_ROOT / "tests/workloads/riscv_life/test_viewer.mjs")], context="test_viewer.mjs", with_hdl_bin=False)
    _assert_subsuite_ok(["node", str(h.REPO_ROOT / "tests/workloads/riscv_life/test_capture_writer.mjs")], context="test_capture_writer.mjs", with_hdl_bin=False)

    with h.temp_workspace("f17_t1_03_") as tmp:
        src = tmp / "src"
        entry = h.stage_example_copy("examples/designs/rack-to-chip", src)
        graph = tmp / "r2c.graph"
        h.assert_ok(h.run_cli(["build", str(entry), "-o", str(graph)], source_compile=True), "build r2c")
        h.verify_built_model_dir(graph)
        probe_code = """
import json, sys
from computwin_topology.target import TargetSession
with TargetSession(sys.argv[1], executable=sys.argv[2]) as sess:
    desc = sess.describe()
    devs = sess.query("list", kinds=["device"], page_size=200)
    ports = sess.query("list", kinds=["fabric_port"], page_size=200)
    print(json.dumps({"desc": desc, "devs": len(devs.get("items", [])), "ports": len(ports.get("items", []))}))
"""
        res = _assert_subsuite_ok(
            [py, "-c", probe_code, str(graph / "model.sqlite"), str(h.resolve_computwin_bin())],
            context="live python TargetSession",
            with_hdl_bin=False,
            extra_env={"PYTHONPATH": py_src, "COMPUTWIN_YOSYS": "/e2e-native-only/yosys"},
        )
        out = json.loads(res.stdout)
        h.check(out["devs"] > 0 and out["ports"] > 0, f"expected live TargetSession devs/ports > 0: {out}")


@case(
    "F17-T1-04",
    tier=1,
    features=("F17",),
    title="Native diagnostic suites, Configured provenance rule, and assert_negative contract",
    requirement="ORIGINAL_REQUEST §Acceptance, PROJECT.md #17",
)
def test_f17_t1_04_native_diag_provenance_and_assert_negative() -> None:
    py = _python3_bin()
    with h.temp_workspace("f17_t1_04_") as tmp:
        _assert_subsuite_ok([py, str(h.REPO_ROOT / "tests/fixtures/native_diag/native_gate.py"), "bugs", "--out", str(tmp / "native_bugs")], context="native_gate.py bugs")
        _assert_subsuite_ok([py, "-B", str(h.REPO_ROOT / "tests/fixtures/native_diag/test_design_space.py")], context="test_design_space.py")
        _assert_subsuite_ok([py, "-B", str(h.REPO_ROOT / "tests/fixtures/native_diag/authored_choice_suite.py"), "--scratch", str(tmp / "authored_scratch")], context="authored_choice_suite.py")

    cfg_dir = h.REPO_ROOT / "specifications/configured"
    h.check(cfg_dir.is_dir(), f"missing {cfg_dir}")
    cfg_files = sorted(cfg_dir.glob("*.json"))
    h.check(len(cfg_files) >= 3, f"expected >=3 configured specification files, found {len(cfg_files)}")
    spec_count = 0
    for fp in cfg_files:
        doc = json.loads(fp.read_text())
        if fp.name.endswith(".sources.json"):
            h.check("provenance" in str(doc.get("format", "")), f"{fp.name}: bad provenance format {doc.get('format')}")
            continue
        spec_count += 1
        h.check(doc.get("format") == "computwin.specifications.v1", f"{fp.name}: bad format {doc.get('format')}")
        for comp in doc.get("components", []):
            src = comp.get("source")
            h.check(isinstance(src, dict) and src.get("title") and src.get("reference"), f"{fp.name}:{comp.get('id')} missing source attribution")
    h.check(spec_count >= 2, f"expected >=2 specification catalogs in {cfg_dir}")
    h.check("Configured" in h.CONFIGURED_SOURCE["title"], "CONFIGURED_SOURCE must mention Configured")

    ok_res = h.CliResult(["x"], 0, "ok", "", 0.01)
    try:
        h.assert_negative(ok_res, context="must reject rc=0")
        raise AssertionError("assert_negative accepted rc=0")
    except h.RequirementFailure:
        pass


@case(
    "F17-T1-05",
    tier=1,
    features=("F17",),
    title="Cluster-gated full release gate (xl_lane check locally; hpc_policy --check + make test-k8s on cluster)",
    requirement="ORIGINAL_REQUEST §Acceptance, PROJECT.md #17",
    cluster_gated=True,
)
def test_f17_t1_05_release_gate_xl_lane_and_make_test_k8s() -> None:
    py = _python3_bin()
    _assert_subsuite_ok([py, str(h.REPO_ROOT / "deploy/diag/xl_lane.py"), "check"], context="xl_lane.py check", with_hdl_bin=False)
    _assert_subsuite_ok(
        [py, "-m", "unittest", str(h.REPO_ROOT / "deploy/diag/test_xl_lane.py"), str(h.REPO_ROOT / "deploy/diag/test_budget_scheduler.py")],
        context="test_xl_lane & test_budget_scheduler",
        with_hdl_bin=False,
    )
    k8s_script = h.REPO_ROOT / "deploy/diag/run-k8s-job.sh"
    h.check(k8s_script.is_file(), f"missing {k8s_script}")
    _assert_subsuite_ok(["bash", "-n", str(k8s_script)], context="bash -n run-k8s-job.sh", with_hdl_bin=False)
    img_ref = (h.REPO_ROOT / "deploy/ci/image.ref").read_text().strip()
    h.check("@sha256:" in img_ref, f"deploy/ci/image.ref missing @sha256: digest: {img_ref}")
    makefile = (h.REPO_ROOT / "Makefile").read_text()
    h.check("test-k8s" in makefile and "hpc_policy.py" in makefile, "Makefile missing test-k8s -> hpc_policy.py")

    h.require_cluster("Full make test-k8s release gate requires cluster runner (COMPUTWIN_CLUSTER=1)")

    import os
    h.check(bool(os.environ.get("HPC_BASE_REF")) and bool(os.environ.get("K8S_CONTEXT")), "HPC_BASE_REF and K8S_CONTEXT must be set when COMPUTWIN_CLUSTER=1")
    _assert_subsuite_ok([py, str(h.REPO_ROOT / "deploy/diag/hpc_policy.py"), "--check"], context="hpc_policy --check", with_hdl_bin=False)
    gate_res = _assert_subsuite_ok(["make", "test-k8s"], context="make test-k8s", with_hdl_bin=True, timeout=14400)
    receipt = None
    for line in reversed(gate_res.stdout.splitlines()):
        s = line.strip()
        if s.startswith("{") and "canonical_gate_lanes_verified" in s:
            receipt = json.loads(s)
            break
    h.check(receipt is not None, f"missing final JSON receipt in make test-k8s output:\n{gate_res.stdout[-1500:]}")
    h.check({"main", "xl", "corpus"}.issubset(set(receipt.get("canonical_gate_lanes_verified", []))), f"missing required lanes in receipt: {receipt}")
    h.check(int(receipt.get("corpus_designs_swept", 0)) >= 136, f"expected >=136 corpus designs swept: {receipt}")


def _small_dsn_with_rules() -> str:
    txt = (h.REPO_ROOT / "tests/fixtures/route/small.dsn").read_text()
    return txt.replace(
        "(via \"Via[0-2]_600:300_um\")",
        "(via \"Via[0-2]_600:300_um\")\n    (rule (width 200) (clearance 150))",
    )


def _valid_ses_for_small_dsn() -> str:
    return """(session test.ses
  (base_design test.dsn)
  (routes
    (resolution um 1)
    (network_out
      (net SIG
        (wire (path F.Cu 200  1500 -1000  5000 -1000  5000 -1500)(type protect))
      )
      (net GND
        (wire (path F.Cu 200  500 -1000  500 -8000  8000 -8000)(type protect))
      )
    )
  )
)
"""


@case(
    "F17-T1-06",
    tier=1,
    features=("F17",),
    title="Routing harness happy-path suite (route job, lint, check --session, route run SHA-256 provenance)",
    requirement="ORIGINAL_REQUEST §Acceptance, PROJECT.md #17",
)
def test_f17_t1_06_routing_harness_happy_path_suite() -> None:
    ses_body = _valid_ses_for_small_dsn()
    mock_java = f"""#!/usr/bin/env python3
import sys
from pathlib import Path
args = sys.argv[1:]
if "-version" in args or "--version" in args:
    print('openjdk version "21.0.1" 2023-10-17', file=sys.stderr)
    sys.exit(0)
out_ses = Path(args[args.index("-do") + 1])
print("Freerouting version 2.0.0-mock")
out_ses.write_text({ses_body!r})
sys.exit(0)
"""
    with h.temp_workspace("f17_t1_06_") as tmp:
        dsn = tmp / "small.dsn"
        dsn.write_text(_small_dsn_with_rules())
        ses = tmp / "routed.ses"
        ses.write_text(ses_body)
        job_path = tmp / "job.json"
        lint_path = tmp / "lint.json"
        chk_path = tmp / "check.json"

        h.assert_ok(
            h.run_cli(["route", "job", str(dsn), "--budget", "SIG=50mm", "--budget", "GND=50mm", "-o", str(job_path)], source_compile=False),
            "route job",
        )
        job = json.loads(job_path.read_text())
        h.check(job.get("format") == "computwin.route-job.v1", f"unexpected job format: {job}")
        h.assert_ok(h.run_cli(["route", "lint", str(dsn), "-o", str(lint_path)], source_compile=False), "route lint")
        h.assert_ok(
            h.run_cli(["route", "check", str(job_path), str(dsn), "--session", str(ses), "-o", str(chk_path)], source_compile=False),
            "route check with ses",
        )
        chk = json.loads(chk_path.read_text())
        h.check(chk.get("summary", {}).get("passed") == 2 and chk.get("summary", {}).get("failed") == 0, f"expected 2 passed 0 failed: {chk}")

        jar = tmp / "mock-freerouting.jar"
        jar.write_bytes(b"PK\x05\x06" + b"\x00" * 18)
        java_bin = tmp / "mock_java"
        java_bin.write_text(mock_java)
        java_bin.chmod(java_bin.stat().st_mode | stat.S_IXUSR)
        out_dir = tmp / "route_out"
        h.assert_ok(
            h.run_cli(["route", "run", str(job_path), str(dsn), "--freerouting-jar", str(jar), "--java", str(java_bin), "-o", str(out_dir)], source_compile=False),
            "route run",
        )
        rep = json.loads((out_dir / "report.json").read_text())
        h.check(rep.get("format") == "computwin.route-harness.v1" and (rep.get("outcome") or {}).get("outcome") == "passed", f"route run failed: {rep}")
        h.check(bool(rep["attempts"][0]["provenance"]["input"]["sha256"]), f"missing sha256 provenance: {rep}")
