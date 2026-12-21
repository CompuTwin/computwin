"""Shared opaque-box E2E test harness for CompuTwin V1."""
from __future__ import annotations

from contextlib import contextmanager
from dataclasses import dataclass, field
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
from typing import Any, Iterable, Iterator, Optional


REPO_ROOT = Path(__file__).resolve().parents[2]
CONFIGURED_SOURCE = {
    "title": "Configured illustrative test specification; not a vendor fact",
    "reference": "tests/e2e_v1",
    "revision": "1",
}


class RequirementFailure(AssertionError):
    """Raised when the product under test fails a requirement assertion."""


class ClusterGatedError(Exception):
    """Raised when a test requires cluster resources (COMPUTWIN_CLUSTER=1)."""


class EnvironmentPrerequisiteError(RuntimeError):
    """Raised when local host binary/toolchain prerequisites are missing."""


def fail(msg: str) -> None:
    raise RequirementFailure(msg)


def check(cond: bool, msg: str) -> None:
    if not cond:
        raise RequirementFailure(msg)


def resolve_computwin_bin() -> Path:
    env_bin = os.environ.get("COMPUTWIN_BIN")
    if env_bin:
        p = Path(env_bin)
        if p.is_file():
            return p
        raise EnvironmentPrerequisiteError(f"COMPUTWIN_BIN not found: {p}")
    rel = REPO_ROOT / "target/release/computwin"
    if rel.is_file():
        return rel
    dbg = REPO_ROOT / "target/debug/computwin"
    if dbg.is_file():
        return dbg
    raise EnvironmentPrerequisiteError(
        "No computwin binary found at target/release/computwin or target/debug/computwin"
    )


def resolve_hdl_bin() -> Path:
    env_hdl = os.environ.get("COMPUTWIN_HDL_BIN")
    if env_hdl:
        p = Path(env_hdl)
        if p.is_dir():
            return p
        raise EnvironmentPrerequisiteError(f"COMPUTWIN_HDL_BIN not found: {p}")
    for installed in (Path.home() / ".local/computwin-hdl/bin", Path("/opt/computwin/installed-verilog/bin")):
        if installed.is_dir():
            return installed
    raise EnvironmentPrerequisiteError(
        "Pinned HDL toolchain missing from the local and cluster install paths (set COMPUTWIN_HDL_BIN)"
    )


def cluster_enabled() -> bool:
    return (
        os.environ.get("COMPUTWIN_CLUSTER") == "1"
        or os.environ.get("COMPUTWIN_RUN_FULL_SCALE") == "1"
    )


def in_cluster_pod() -> bool:
    return os.environ.get("COMPUTWIN_IN_CLUSTER_POD") == "1"


def require_cluster(reason: str) -> None:
    if not cluster_enabled():
        raise ClusterGatedError(reason)


@dataclass
class CliResult:
    args: list[str]
    returncode: int
    stdout: str
    stderr: str
    elapsed_s: float
    max_rss_bytes: Optional[int] = None
    stage_marks: list[str] = field(default_factory=list)
    build_out_dir: Optional[Path] = None

    @property
    def combined(self) -> str:
        return f"{self.stdout}\n{self.stderr}"


def _parse_macos_time_l(stderr: str) -> tuple[str, Optional[int]]:
    rss: Optional[int] = None
    kept_lines: list[str] = []
    for line in stderr.splitlines():
        m = re.match(r"^\s*(\d+)\s+maximum resident set size\s*$", line)
        if m:
            rss = int(m.group(1))
            continue
        # Strip /usr/bin/time -l summary lines so stderr checks stay clean
        if re.match(
            r"^\s*[\d.]+\s+(real|user|sys)\b|^\s*\d+\s+(instructions retired|cycles elapsed|peak memory footprint|page reclaims|page faults|voluntary context switches|involuntary context switches|messages sent|messages received|signals received|block input operations|block output operations)\b",
            line,
        ):
            continue
        kept_lines.append(line)
    return "\n".join(kept_lines), rss


def _parse_stage_marks(stderr: str) -> list[str]:
    marks: list[str] = []
    for line in stderr.splitlines():
        if any(tok in line for tok in ("stage_timing", "analyze_", "validate_", "flat_", "query_index")):
            marks.append(line.strip())
    return marks


def _configure_env(
    *,
    source_compile: bool,
    stage_timing: bool = False,
    extra_env: Optional[dict[str, str]] = None,
) -> dict[str, str]:
    env = os.environ.copy()
    if source_compile:
        hdl_bin = resolve_hdl_bin()
        env["PATH"] = f"{hdl_bin}{os.pathsep}{env.get('PATH', '')}"
        env.pop("COMPUTWIN_YOSYS", None)
    else:
        env["COMPUTWIN_YOSYS"] = "/e2e-native-only/yosys"
        hdl_strs: set[str] = set()
        try:
            hdl_path = resolve_hdl_bin()
            hdl_strs.add(str(hdl_path))
            hdl_strs.add(str(hdl_path.resolve()))
        except EnvironmentPrerequisiteError:
            pass
        parts: list[str] = []
        for p in env.get("PATH", "").split(os.pathsep):
            if not p or "computwin-hdl" in p:
                continue
            if p in hdl_strs:
                continue
            try:
                if str(Path(p).resolve()) in hdl_strs:
                    continue
            except OSError:
                pass
            parts.append(p)
        env["PATH"] = os.pathsep.join(parts)

    if stage_timing:
        env["COMPUTWIN_STAGE_TIMING"] = "1"
    else:
        env.pop("COMPUTWIN_STAGE_TIMING", None)

    if extra_env:
        env.update(extra_env)
    return env


def _extract_build_out_dir(args: list[str], base_cwd: Path) -> Optional[Path]:
    if not args or args[0] != "build":
        return None
    raw: Optional[str] = None
    for idx, tok in enumerate(args[1:], start=1):
        if tok in ("-o", "--output") and idx + 1 < len(args):
            raw = args[idx + 1]
            break
        if tok.startswith("--output="):
            raw = tok.split("=", 1)[1]
            break
    if not raw:
        return None
    p = Path(raw)
    return p if p.is_absolute() else (base_cwd / p)


def run_cli(
    args: list[str],
    *,
    source_compile: bool = True,
    stage_timing: Optional[bool] = None,
    measure_rss: bool = False,
    cwd: Optional[Path] = None,
    stdin_text: Optional[str] = None,
    timeout: int = 180,
    extra_env: Optional[dict[str, str]] = None,
) -> CliResult:
    bin_path = resolve_computwin_bin()
    effective_stage_timing = bool(args and args[0] == "analyze") if stage_timing is None else stage_timing
    env = _configure_env(
        source_compile=source_compile,
        stage_timing=effective_stage_timing,
        extra_env=extra_env,
    )
    run_cwd = cwd or REPO_ROOT
    build_out_dir = _extract_build_out_dir(args, run_cwd)

    cmd = [str(bin_path), *args]
    if measure_rss and sys.platform == "darwin" and Path("/usr/bin/time").is_file():
        cmd = ["/usr/bin/time", "-l", *cmd]
    elif measure_rss and sys.platform == "linux":
        cmd = ["/usr/bin/time", "-q", "-f", "\ne2e_peak_rss_kib=%M", *cmd]

    t0 = time.monotonic()
    proc = subprocess.run(
        cmd,
        cwd=str(run_cwd),
        env=env,
        input=stdin_text,
        text=True,
        capture_output=True,
        timeout=timeout,
    )
    elapsed = time.monotonic() - t0
    stderr = proc.stderr
    rss: Optional[int] = None
    if measure_rss and sys.platform == "darwin":
        stderr, rss = _parse_macos_time_l(stderr)
    elif measure_rss and sys.platform == "linux":
        measurement = re.search(r"\ne2e_peak_rss_kib=(\d+)\n\Z", stderr)
        check(measurement is not None, "GNU time did not report peak resident memory")
        rss = int(measurement.group(1)) * 1024
        stderr = stderr[:measurement.start()]
    marks = _parse_stage_marks(stderr)
    return CliResult(
        args=args,
        returncode=proc.returncode,
        stdout=proc.stdout,
        stderr=stderr,
        elapsed_s=elapsed,
        max_rss_bytes=rss,
        stage_marks=marks,
        build_out_dir=build_out_dir,
    )


def run_subprocess(
    cmd: list[str],
    *,
    cwd: Optional[Path] = None,
    extra_env: Optional[dict[str, str]] = None,
    with_hdl_bin: bool = False,
    timeout: int = 180,
) -> CliResult:
    merged_extra = {"COMPUTWIN_BIN": str(resolve_computwin_bin())}
    if extra_env:
        merged_extra.update(extra_env)
    env = _configure_env(
        source_compile=with_hdl_bin,
        stage_timing=False,
        extra_env=merged_extra,
    )
    t0 = time.monotonic()
    proc = subprocess.run(
        cmd,
        cwd=str(cwd or REPO_ROOT),
        env=env,
        text=True,
        capture_output=True,
        timeout=timeout,
    )
    elapsed = time.monotonic() - t0
    return CliResult(
        args=cmd,
        returncode=proc.returncode,
        stdout=proc.stdout,
        stderr=proc.stderr,
        elapsed_s=elapsed,
        max_rss_bytes=None,
        stage_marks=[],
    )


def run_k8s_job(
    commits: list[str],
    script: str,
    *,
    cpu: int = 32,
    memory: str = "41Gi",
    node: Optional[str] = None,
    out_dir: Path,
    timeout: int = 3600,
) -> CliResult:
    k8s_script = REPO_ROOT / "deploy/diag/run-k8s-job.sh"
    check(k8s_script.is_file(), f"missing {k8s_script}")
    out_dir.mkdir(parents=True, exist_ok=True)
    cmd: list[str] = ["bash", str(k8s_script)]
    for c in commits:
        cmd.extend(["--commit", c])
    cmd.extend(["--cpu", str(cpu), "--memory", memory])
    if node:
        cmd.extend(["--node", node])
    cmd.extend(["--out", str(out_dir), "--", script])
    return run_subprocess(cmd, with_hdl_bin=False, timeout=timeout)


def assert_no_panic(res: CliResult, context: str = "") -> None:
    prefix = f"[{context}] " if context else ""
    if "panicked at" in res.stderr or "panicked at" in res.stdout:
        raise RequirementFailure(
            f"{prefix}Rust panic detected in CLI output:\n{res.stderr[:1000]}"
        )


FLAT_EXPANSION_MARKS = (
    "flat_hdl_expand",
    "flat_fabric_construct",
    "flat_fabric_expand",
    "flat_fabric_view",
    "flat_model_list_placements",
    "validate_flat_view",
)


def assert_no_flat_expansion(res: CliResult, context: str = "") -> None:
    prefix = f"[{context}] " if context else ""
    for forbidden in FLAT_EXPANSION_MARKS:
        if forbidden in res.stderr or any(forbidden in m for m in res.stage_marks):
            raise RequirementFailure(
                f"{prefix}Forbidden flat expansion marker `{forbidden}` in stderr/stage_marks"
            )


def assert_no_query_fallback(res: CliResult, context: str = "") -> None:
    prefix = f"[{context}] " if context else ""
    forbidden = "query_index_normalized_adjacency"
    if forbidden in res.stderr or any(forbidden in m for m in res.stage_marks):
        raise RequirementFailure(
            f"{prefix}Forbidden analyzer fallback marker `{forbidden}` in stderr/stage_marks"
        )


def assert_ok(
    res: CliResult,
    context: str = "",
    *,
    forbid_flat: bool = True,
    forbid_query_fallback: Optional[bool] = None,
    verify_build: bool = True,
) -> CliResult:
    assert_no_panic(res, context)
    if forbid_flat:
        assert_no_flat_expansion(res, context)
    check_fallback = bool(res.args and res.args[0] == "analyze") if forbid_query_fallback is None else forbid_query_fallback
    if check_fallback:
        assert_no_query_fallback(res, context)
    if res.returncode != 0:
        if "environment_error" in res.combined and "cannot start elaborator" in res.combined:
            raise EnvironmentPrerequisiteError(
                f"{context}: elaborator environment error:\n{res.combined[:800]}"
            )
        raise RequirementFailure(
            f"{context}: expected exit 0, got {res.returncode}\ncmd: {' '.join(res.args)}\nstdout:\n{res.stdout[:1200]}\nstderr:\n{res.stderr[:1200]}"
        )
    if verify_build and res.build_out_dir is not None:
        verify_built_model_dir(
            res.build_out_dir,
            require_checked=("--require-checked" in res.args),
        )
    return res


def assert_negative(
    res: CliResult,
    *,
    context: str = "",
    expected_tokens: Iterable[str] = (),
    expected_any_tokens: Iterable[str] = (),
    expected_error_class: Optional[str] = None,
    expected_target_code: Optional[str] = None,
    build_graph_dir: Optional[Path] = None,
) -> CliResult:
    assert_no_panic(res, context)
    prefix = f"[{context}] " if context else ""
    if res.returncode == 0:
        raise RequirementFailure(
            f"{prefix}expected non-zero exit code, got 0\ncmd: {' '.join(res.args)}\nstdout:\n{res.stdout[:800]}"
        )
    if build_graph_dir is not None:
        if (build_graph_dir / "model.sqlite").exists():
            raise RequirementFailure(
                f"{prefix}failed build unexpectedly published model.sqlite at {build_graph_dir}"
            )
        if (build_graph_dir / "system-model.json").exists():
            raise RequirementFailure(
                f"{prefix}failed build unexpectedly published system-model.json at {build_graph_dir}"
            )
    if expected_error_class is not None:
        doc = parse_json_stdout(res, context=f"{context} authoring-error")
        check(
            doc.get("format") == "computwin.authoring-error.v1",
            f"{prefix}expected format computwin.authoring-error.v1, got {doc.get('format')}",
        )
        check(
            doc.get("class") == expected_error_class,
            f"{prefix}expected authoring error class `{expected_error_class}`, got `{doc.get('class')}`: {doc}",
        )
    if expected_target_code is not None:
        err_line = res.stderr.strip().splitlines()[-1] if res.stderr.strip() else ""
        try:
            err_doc = json.loads(err_line)
        except json.JSONDecodeError as exc:
            raise RequirementFailure(
                f"{prefix}expected computwin.target-error.v1 JSON on stderr, got: {res.stderr[:500]}"
            ) from exc
        check(
            str(err_doc.get("format", "")).startswith("computwin.target-error."),
            f"{prefix}expected target-error format, got {err_doc.get('format')}",
        )
        actual_code = (err_doc.get("error") or {}).get("code") if isinstance(err_doc.get("error"), dict) else err_doc.get("code")
        check(
            actual_code == expected_target_code,
            f"{prefix}expected target error code `{expected_target_code}`, got `{actual_code}`",
        )
    combined_low = res.combined.lower()
    for tok in expected_tokens:
        if tok.lower() not in combined_low:
            raise RequirementFailure(
                f"{prefix}missing expected token `{tok}` in output:\nstdout:\n{res.stdout[:1000]}\nstderr:\n{res.stderr[:1000]}"
            )
    any_list = list(expected_any_tokens)
    if any_list and not any(tok.lower() in combined_low for tok in any_list):
        raise RequirementFailure(
            f"{prefix}missing any expected token {any_list} in output:\nstdout:\n{res.stdout[:1000]}\nstderr:\n{res.stderr[:1000]}"
        )
    return res


def parse_json_stdout(res: CliResult, context: str = "") -> dict[str, Any]:
    try:
        data = json.loads(res.stdout)
    except json.JSONDecodeError as exc:
        raise RequirementFailure(
            f"[{context}] stdout is not valid JSON: {exc}\nstdout:\n{res.stdout[:1000]}\nstderr:\n{res.stderr[:500]}"
        ) from exc
    if not isinstance(data, dict):
        raise RequirementFailure(f"[{context}] expected JSON object on stdout, got {type(data).__name__}")
    return data


def validate_report_json_schema(doc: dict[str, Any], fmt: str = "computwin.validate-json/v1") -> None:
    check(doc.get("format" if fmt == "computwin.validate-json/v1" else "schema") == fmt, f"expected format/schema {fmt}, got {doc.get('format') or doc.get('schema')}")
    check(isinstance(doc.get("passed"), bool), "missing bool `passed`")
    auth = doc.get("authority")
    check(isinstance(auth, dict) and "policy" in auth and "evidence_level" in auth, f"invalid authority block: {auth}")
    summary = doc.get("summary")
    check(isinstance(summary, dict) and "total" in summary and "passed" in summary, f"invalid summary block: {summary}")
    if fmt == "computwin.validate-json/v1":
        check(isinstance(doc.get("checks"), list), "missing checks list")


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def open_model_sqlite(graph_or_db: Path) -> sqlite3.Connection:
    db_path = graph_or_db / "model.sqlite" if graph_or_db.is_dir() else graph_or_db
    check(db_path.is_file(), f"missing model.sqlite at {db_path}")
    return sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)


def snapshot_metadata(graph_or_db: Path) -> dict[str, Any]:
    with open_model_sqlite(graph_or_db) as conn:
        [(model_format,)] = conn.execute("SELECT format FROM snapshot")
        # Placement counts include the top module and may exceed SQLite's integer width.
        instances = sum(int(n) for (n,) in conn.execute("SELECT placements FROM physical_term")) - 1
    return {"format": model_format, "instances": instances}


def table_names(graph_or_db: Path) -> set[str]:
    with open_model_sqlite(graph_or_db) as conn:
        rows = conn.execute(
            "SELECT name FROM sqlite_master WHERE type='table'"
        ).fetchall()
    return {str(r[0]) for r in rows}


def table_count(graph_or_db: Path, table: str) -> int:
    with open_model_sqlite(graph_or_db) as conn:
        row = conn.execute(f"SELECT count(*) FROM {table}").fetchone()
    return int(row[0])


def snapshot_table_hashes(
    graph_or_db: Path, exclude_tables: tuple[str, ...] = ()
) -> dict[str, str]:
    out: dict[str, str] = {}
    with open_model_sqlite(graph_or_db) as conn:
        tables = sorted(
            r[0]
            for r in conn.execute(
                "SELECT name FROM sqlite_master WHERE type='table'"
            ).fetchall()
            if r[0] not in exclude_tables
        )
        for tbl in tables:
            rows = conn.execute(f"SELECT * FROM {tbl}").fetchall()
            h = hashlib.sha256()
            for r in rows:
                h.update(repr(r).encode("utf-8"))
                h.update(b"\n")
            out[tbl] = h.hexdigest()
    return out


def verify_built_model_dir(graph_dir: Path, *, require_checked: bool = False) -> dict[str, Any]:
    check(graph_dir.is_dir(), f"missing built graph directory {graph_dir}")
    top_entries = {p.name for p in graph_dir.iterdir()}
    allowed_top = {"model.sqlite", "trust", "elaboration-evidence.json"}
    unexpected = top_entries - allowed_top
    check(
        not unexpected,
        f"unexpected artifacts in built graph dir {graph_dir}: {sorted(unexpected)}",
    )
    check("model.sqlite" in top_entries, f"missing model.sqlite in {graph_dir}")
    check("trust" in top_entries, f"missing trust/ in {graph_dir}")
    for forbidden in ("system-model.json", "edges.bin", "vertices.bin", "query-index"):
        check(not (graph_dir / forbidden).exists(), f"forbidden legacy artifact {forbidden} in {graph_dir}")

    meta = snapshot_metadata(graph_dir)
    check(
        meta.get("format") == "computwin.physical-snapshot.v1",
        f"expected computwin.physical-snapshot.v1 in the snapshot table, got {meta.get('format')}",
    )
    seal_path = graph_dir / "trust/model.sqlite.json"
    check(seal_path.is_file(), f"missing seal {seal_path}")
    seal = json.loads(seal_path.read_text())
    check(
        seal.get("format") == "computwin.model-integrity.v1",
        f"expected seal format computwin.model-integrity.v1, got {seal.get('format')}",
    )
    expected_sha = f"sha256:{sha256_file(graph_dir / 'model.sqlite')}"
    seal_sha = seal.get("sha256")
    if not str(seal_sha).startswith("sha256:"):
        seal_sha = f"sha256:{seal_sha}"
    check(
        seal_sha == expected_sha,
        f"seal sha256 mismatch: seal={seal_sha}, actual={expected_sha}",
    )
    check(seal.get("model_format") == meta["format"], f"seal declares the wrong model format: {seal}")
    check(seal.get("model_id") == expected_sha, f"model identity differs from file digest: {seal}")
    auth_path = graph_dir / "trust/authority.json"
    check(auth_path.is_file(), f"missing {auth_path}")
    auth = json.loads(auth_path.read_text())
    check(
        auth.get("system_model_format") == meta["format"],
        f"expected authority to name the published snapshot format, got {auth.get('system_model_format')}",
    )
    if require_checked:
        check(
            (graph_dir / "trust/native-design.json").is_file(),
            f"missing trust/native-design.json under --require-checked in {graph_dir}",
        )
        check(
            auth.get("evidence_level") == "checked" and auth.get("policy_satisfied") is True,
            f"expected checked authority under --require-checked, got {auth}",
        )
    return {"meta": meta, "seal": seal, "authority": auth}


def normalize_validate_json(doc: dict[str, Any]) -> dict[str, Any]:
    out = dict(doc)
    out.pop("duration_ms", None)
    return out


def _json_diff_summary(a: dict[str, Any], b: dict[str, Any]) -> str:
    diffs = []
    for k in sorted(set(a) | set(b)):
        if a.get(k) != b.get(k):
            diffs.append(f"key={k}: {str(a.get(k))[:200]} != {str(b.get(k))[:200]}")
    return "; ".join(diffs)


def source_retire_roundtrip(
    source_dir: Path,
    entry_rel: str,
    graph_dir: Path,
    *,
    require_checked: bool = False,
    constraints: str = "strict",
    run_analyze_reachability: bool = False,
    forbid_query_fallback: Optional[bool] = None,
) -> tuple[dict[str, Any], dict[str, Any]]:
    entry = source_dir / entry_rel
    val_args = ["validate", str(entry), "--format", "json"]
    build_args = ["build", str(entry), "-o", str(graph_dir)]
    if require_checked:
        val_args.append("--require-checked")
        build_args.append("--require-checked")
    if constraints != "strict":
        val_args.extend(["--constraints", constraints])
        build_args.extend(["--constraints", constraints])

    val_src = assert_ok(run_cli(val_args, source_compile=True), "validate source")
    val_src_json = parse_json_stdout(val_src, "validate source")
    validate_report_json_schema(val_src_json, "computwin.validate-json/v1")

    assert_ok(run_cli(build_args, source_compile=True), "build")
    verify_built_model_dir(graph_dir, require_checked=require_checked)

    insp_src = assert_ok(run_cli(["inspect", str(entry)], source_compile=True), "inspect source")
    insp_src_json = parse_json_stdout(insp_src, "inspect source")

    db_sha_before = sha256_file(graph_dir / "model.sqlite")
    seal_sha_before = sha256_file(graph_dir / "trust/model.sqlite.json")

    ana_before_text = None
    if run_analyze_reachability:
        ana_before_text = assert_ok(
            run_cli(["analyze", str(graph_dir), "--reachability"], source_compile=False, stage_timing=True),
            "analyze before retire",
            forbid_flat=True,
            forbid_query_fallback=forbid_query_fallback,
        ).stdout

    # Retire the entire source directory
    retired = source_dir.with_name(source_dir.name + "_retired")
    source_dir.rename(retired)
    shutil.rmtree(retired)

    for target_path, label in ((graph_dir, "dir"), (graph_dir / "model.sqlite", "sqlite")):
        v_args = ["validate", str(target_path), "--format", "json"]
        if require_checked:
            v_args.append("--require-checked")
        if constraints != "strict":
            v_args.extend(["--constraints", constraints])
        v_det = assert_ok(run_cli(v_args, source_compile=False), f"validate retired {label}")
        v_det_json = parse_json_stdout(v_det, f"validate retired {label}")
        na = normalize_validate_json(v_det_json)
        nb = normalize_validate_json(val_src_json)
        check(
            na == nb,
            f"validate JSON mismatch after source retirement ({label}): {_json_diff_summary(na, nb)}",
        )
        i_det = assert_ok(run_cli(["inspect", str(target_path)], source_compile=False), f"inspect retired {label}")
        i_det_json = parse_json_stdout(i_det, f"inspect retired {label}")
        check(
            i_det_json == insp_src_json,
            f"inspect JSON mismatch after source retirement ({label}): {_json_diff_summary(i_det_json, insp_src_json)}",
        )
        if run_analyze_reachability:
            a_det = assert_ok(
                run_cli(["analyze", str(target_path), "--reachability"], source_compile=False, stage_timing=True),
                f"analyze retired {label}",
                forbid_flat=True,
                forbid_query_fallback=forbid_query_fallback,
            )
            strip_time = lambda s: "\n".join(
                ln for ln in s.splitlines() if not ln.strip().startswith("Time:")
            )
            check(
                strip_time(a_det.stdout) == strip_time(ana_before_text or ""),
                f"analyze stdout mismatch after source retirement ({label})",
            )

    check(
        sha256_file(graph_dir / "model.sqlite") == db_sha_before,
        "model.sqlite SHA-256 mutated by source-retired reads",
    )
    check(
        sha256_file(graph_dir / "trust/model.sqlite.json") == seal_sha_before,
        "trust/model.sqlite.json SHA-256 mutated by source-retired reads",
    )
    return val_src_json, insp_src_json


@contextmanager
def temp_workspace(prefix: str = "e2e_v1_") -> Iterator[Path]:
    with tempfile.TemporaryDirectory(prefix=prefix) as tmpdir:
        yield Path(tmpdir)


def write_project(dest: Path, files: dict[str, Any]) -> Path:
    dest.mkdir(parents=True, exist_ok=True)
    for rel, content in files.items():
        target = dest / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        if isinstance(content, (dict, list)):
            target.write_text(json.dumps(content, indent=2) + "\n")
        else:
            target.write_text(str(content))
    return dest


def copy_example(rel_path: str, dest: Path) -> Path:
    src = REPO_ROOT / rel_path
    shutil.copytree(src, dest)
    return dest


def stage_example_copy(rel_path: str, dest: Path, manifest_rel: str = "design.json") -> Path:
    """Copy a repo example/fixture to `dest` and rewrite `..` paths to `bundled:` or local copies."""
    src_dir = (REPO_ROOT / rel_path).resolve()
    shutil.copytree(src_dir, dest)
    staged_idx = 0
    for manifest_path in dest.rglob("design.json"):
        rel_sub = manifest_path.parent.relative_to(dest)
        orig_parent = src_dir / rel_sub
        doc = json.loads(manifest_path.read_text())
        for key in ("library_dirs", "include_dirs", "specifications"):
            items = doc.get(key)
            if isinstance(items, list):
                resolved = []
                for item in items:
                    if isinstance(item, str) and not item.startswith("bundled:") and ".." in Path(item).parts:
                        target_abs = (orig_parent / item).resolve()
                        try:
                            repo_rel = target_abs.relative_to(REPO_ROOT.resolve())
                            if key in ("library_dirs", "include_dirs") or (
                                repo_rel.parts and repo_rel.parts[0] in ("specifications", "libraries")
                            ):
                                resolved.append(f"bundled:{repo_rel.as_posix()}")
                            else:
                                staged_idx += 1
                                local_copy = manifest_path.parent / f"_staged_{staged_idx}_{target_abs.name}"
                                shutil.copy2(target_abs, local_copy)
                                resolved.append(local_copy.name)
                        except ValueError:
                            resolved.append(os.path.relpath(target_abs, manifest_path.parent))
                    else:
                        resolved.append(item)
                doc[key] = resolved
        for key in ("sources", "constraints"):
            items = doc.get(key)
            if isinstance(items, list):
                resolved = []
                for item in items:
                    if isinstance(item, str) and ".." in Path(item).parts:
                        target_abs = (orig_parent / item).resolve()
                        staged_idx += 1
                        local_copy = manifest_path.parent / f"_staged_{staged_idx}_{target_abs.name}"
                        shutil.copy2(target_abs, local_copy)
                        resolved.append(local_copy.name)
                    else:
                        resolved.append(item)
                doc[key] = resolved
        if isinstance(doc.get("vendor_pin_tables"), list):
            for entry in doc["vendor_pin_tables"]:
                p = entry.get("path")
                if isinstance(p, str) and ".." in Path(p).parts:
                    target_abs = (orig_parent / p).resolve()
                    staged_idx += 1
                    local_copy = manifest_path.parent / f"_staged_{staged_idx}_{target_abs.name}"
                    shutil.copy2(target_abs, local_copy)
                    entry["path"] = local_copy.name
        manifest_path.write_text(json.dumps(doc, indent=2) + "\n")
    return dest / manifest_rel


def analyze_metrics(stdout: str) -> dict[str, Any]:
    """Parse key metrics from `computwin analyze` text output."""
    out: dict[str, Any] = {}
    m = re.search(r"Required in-domain pairs reachable:\s*(\d+)\s+of\s+(\d+)", stdout)
    if m:
        out["pairs_reachable"] = int(m.group(1))
        out["pairs_total"] = int(m.group(2))
    m = re.search(r"Compute vertices analyzed:\s*(\d+)", stdout)
    if m:
        out["compute_vertices"] = int(m.group(1))
    m = re.search(r"Fully reachable within domain:\s*(\d+)", stdout)
    if m:
        out["fully_reachable"] = int(m.group(1))
    m = re.search(r"Longest required in-domain shortest path:\s*(\d+)\s+graph-edge hops", stdout)
    if m:
        out["longest_hops"] = int(m.group(1))
    m = re.search(r"GraphIR articulation vertices:\s*(\d+)", stdout)
    if m:
        out["articulation_points"] = int(m.group(1))
    m = re.search(
        r"Cable bridges:\s*(\d+)\s*\(fabric:\s*(\d+),\s*endpoint attachment:\s*(\d+)\)",
        stdout,
    )
    if m:
        out["bridges_total"] = int(m.group(1))
        out["bridges_fabric"] = int(m.group(2))
        out["bridges_attachment"] = int(m.group(3))
    m = re.search(r"(\d+)\s+physical segment(?:\(s\)|s?)\s+carry several routes", stdout)
    if m:
        out["shared_segments"] = int(m.group(1))
    m = re.search(r"Cable-disjoint paths between .+:\s*(\d+)", stdout)
    if m:
        out["edge_connectivity"] = int(m.group(1))
    return out


def strip_analyze_times(stdout: str) -> str:
    return "\n".join(
        line for line in stdout.splitlines() if not line.strip().startswith("Time:")
    )


def run_target_session(
    graph_or_db: Path,
    calls: list[tuple[str, dict[str, Any]]],
    *,
    frozen: bool = False,
    source_compile: bool = False,
) -> tuple[dict[str, Any], list[dict[str, Any]]]:
    """Run one-or-more `target session` protocol v1 calls over stdin/stdout."""
    args = ["target", "session", str(graph_or_db)]
    if frozen:
        args.append("--frozen")
    lines = []
    for idx, (op, arguments) in enumerate(calls, start=1):
        lines.append(
            json.dumps(
                {
                    "protocol_version": 1,
                    "id": idx,
                    "operation": op,
                    "arguments": arguments,
                }
            )
        )
    lines.append(
        json.dumps(
            {
                "protocol_version": 1,
                "id": len(calls) + 1,
                "operation": "close",
                "arguments": {},
            }
        )
    )
    res = assert_ok(
        run_cli(args, source_compile=source_compile, stdin_text="\n".join(lines) + "\n"),
        "target session",
    )
    out_lines = [json.loads(ln) for ln in res.stdout.strip().splitlines() if ln.strip()]
    check(len(out_lines) >= 1 and out_lines[0].get("status") == "ready", f"missing ready line: {out_lines}")
    ready = out_lines[0]
    replies = out_lines[1 : 1 + len(calls)]
    check(len(replies) == len(calls), f"expected {len(calls)} replies, got {len(replies)}")
    return ready, replies


def target_session_list_all(
    graph_or_db: Path,
    *,
    kinds: list[str],
    page_size: int = 1000,
    source_compile: bool = False,
) -> list[dict[str, Any]]:
    """Page through all items of `kinds` in one `target session` process."""
    bin_path = resolve_computwin_bin()
    env = _configure_env(source_compile=source_compile, stage_timing=False)
    proc = subprocess.Popen(
        [str(bin_path), "target", "session", str(graph_or_db)],
        cwd=str(REPO_ROOT),
        env=env,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    assert proc.stdin is not None and proc.stdout is not None
    items: list[dict[str, Any]] = []
    stderr_text = ""
    try:
        ready_line = proc.stdout.readline()
        ready = json.loads(ready_line)
        check(ready.get("status") == "ready", f"unexpected ready line: {ready}")
        cursor: Optional[str] = None
        seq = 0
        while True:
            seq += 1
            args: dict[str, Any] = {"kinds": kinds, "page_size": page_size}
            if cursor is not None:
                args["cursor"] = cursor
            req = {
                "protocol_version": 1,
                "id": seq,
                "operation": "list",
                "arguments": args,
            }
            proc.stdin.write(json.dumps(req) + "\n")
            proc.stdin.flush()
            rep = json.loads(proc.stdout.readline())
            check(rep.get("status") == "ok", f"target session list failed: {rep}")
            res = rep.get("result", {})
            items.extend(res.get("items", []))
            cursor = res.get("next_cursor")
            if not cursor:
                break
        seq += 1
        proc.stdin.write(
            json.dumps({"protocol_version": 1, "id": seq, "operation": "close", "arguments": {}})
            + "\n"
        )
        proc.stdin.flush()
        proc.stdout.readline()
    finally:
        proc.stdin.close()
        if proc.stderr is not None:
            stderr_text = proc.stderr.read()
        rc = proc.wait(timeout=15)
    res_obj = CliResult(["target", "session", str(graph_or_db)], rc, "", stderr_text, 0.0)
    assert_no_panic(res_obj, "target_session_list_all")
    check(rc == 0, f"target session exited {rc}: {stderr_text[:500]}")
    return items


def make_mode(
    mode_id: str = "eth100",
    protocol: str = "ethernet",
    rate_bps: int = 100_000_000_000,
    lanes: int = 1,
    **extra: Any,
) -> dict[str, Any]:
    m: dict[str, Any] = {
        "id": mode_id,
        "protocol": protocol,
        "lanes": {"literal": lanes},
        "rate_bps": {"literal": rate_bps},
    }
    m.update(extra)
    return m


def make_server_spec(
    spec_id: str = "test.server.v1",
    *,
    num_ports: int = 1,
    modes: Optional[list[str]] = None,
    mode_defs: Optional[list[dict[str, Any]]] = None,
    connector: str = "LcDuplex",
    rack_units: int = 2,
    required: bool = True,
    power_mw: Optional[int] = None,
    power_basis: str = "configured",
    width_mm: Optional[int] = None,
    height_mm: Optional[int] = None,
    depth_mm: Optional[int] = None,
    extra_facts: Optional[dict[str, Any]] = None,
) -> dict[str, Any]:
    modes = modes or ["eth100"]
    mode_defs = mode_defs or [make_mode("eth100")]
    if num_ports == 1:
        interfaces = {
            "uplink": {
                "direction": "inout",
                "granularity": "link",
                "binding": {"kind": "fixed", "terminals": ["nic0"]},
                "required": required,
            }
        }
        terminals = [
            {
                "id": "nic0",
                "logical_index": 0,
                "modes": modes,
                "connector": connector,
                "topology_direction": "up",
            }
        ]
    else:
        tids = [f"nic{i}" for i in range(num_ports)]
        interfaces = {
            "uplink": {
                "direction": "inout",
                "granularity": "link",
                "binding": {"kind": "fixed", "terminals": tids},
                "required": required,
            }
        }
        terminals = [
            {
                "id": tid,
                "logical_index": i,
                "modes": modes,
                "connector": connector,
                "topology_direction": "up",
            }
            for i, tid in enumerate(tids)
        ]
    facts: dict[str, Any] = {
        "rack_units": {"value": {"literal": rack_units}, "unit": "rack_units"}
    }
    if power_mw is not None:
        facts["power"] = {"value": {"literal": power_mw}, "unit": "milliwatts"}
        facts["power_basis"] = power_basis
    if width_mm is not None:
        facts["width"] = {"value": {"literal": width_mm}, "unit": "millimeters"}
    if height_mm is not None:
        facts["height"] = {"value": {"literal": height_mm}, "unit": "millimeters"}
    if depth_mm is not None:
        facts["depth"] = {"value": {"literal": depth_mm}, "unit": "millimeters"}
    if extra_facts:
        facts.update(extra_facts)
    return {
        "id": spec_id,
        "revision": "1",
        "kind": "computer",
        "source": CONFIGURED_SOURCE,
        "interfaces": interfaces,
        "terminals": terminals,
        "modes": mode_defs,
        "facts": facts,
    }


def make_switch_spec(
    spec_id: str = "test.leaf.v1",
    *,
    num_ports: int = 8,
    switch_tier: str = "leaf",
    modes: Optional[list[str]] = None,
    mode_defs: Optional[list[dict[str, Any]]] = None,
    connector: str = "LcDuplex",
    rack_units: int = 1,
    power_mw: Optional[int] = None,
    forwarding_latency_ps: Optional[int] = None,
    pool_port_iface: Optional[str] = None,
) -> dict[str, Any]:
    modes = modes or ["eth100"]
    mode_defs = mode_defs or [make_mode("eth100")]
    tids = [f"p{i}" for i in range(num_ports)]
    if pool_port_iface:
        interfaces = {
            pool_port_iface: {
                "direction": "inout",
                "granularity": "link",
                "binding": {"kind": "pool", "allowed": tids, "width": 1},
            }
        }
    else:
        interfaces = {
            "p": {
                "direction": "inout",
                "granularity": "link",
                "binding": {"kind": "fixed", "terminals": tids},
            }
        }
    terminals = [
        {"id": tid, "logical_index": i, "modes": modes, "connector": connector}
        for i, tid in enumerate(tids)
    ]
    facts: dict[str, Any] = {
        "rack_units": {"value": {"literal": rack_units}, "unit": "rack_units"}
    }
    if power_mw is not None:
        facts["power"] = {"value": {"literal": power_mw}, "unit": "milliwatts"}
        facts["power_basis"] = "configured"
    if forwarding_latency_ps is not None:
        facts["forwarding_latency"] = {
            "value": {"literal": forwarding_latency_ps},
            "unit": "picoseconds",
        }
    return {
        "id": spec_id,
        "revision": "1",
        "kind": "switch",
        "switch_tier": switch_tier,
        "source": CONFIGURED_SOURCE,
        "interfaces": interfaces,
        "terminals": terminals,
        "modes": mode_defs,
        "facts": facts,
    }


def make_cable_spec(
    spec_id: str = "test.fiber.v1",
    *,
    length_mm: Optional[int] = 2000,
    parameter_length: Optional[str] = None,
    medium: str = "fiber",
    connector: str = "LcDuplex",
    modes: Optional[list[str]] = None,
    mode_defs: Optional[list[dict[str, Any]]] = None,
    extra_facts: Optional[dict[str, Any]] = None,
    extra_cable: Optional[dict[str, Any]] = None,
) -> dict[str, Any]:
    modes = modes or ["eth100"]
    mode_defs = mode_defs or [make_mode("eth100")]
    facts: dict[str, Any] = {}
    if parameter_length is not None:
        facts["length"] = {"value": {"parameter": parameter_length}, "unit": "millimeters"}
    elif length_mm is not None:
        facts["length"] = {"value": {"literal": length_mm}, "unit": "millimeters"}
    if extra_facts:
        facts.update(extra_facts)
    cable_obj: dict[str, Any] = {"medium": medium, "positions": {"literal": 2}}
    if medium == "fiber":
        cable_obj["fiber_strands"] = {"literal": 2}
    if extra_cable:
        cable_obj.update(extra_cable)
    return {
        "id": spec_id,
        "revision": "1",
        "kind": "cable",
        "source": CONFIGURED_SOURCE,
        "interfaces": {
            "a": {
                "direction": "inout",
                "granularity": "link",
                "binding": {"kind": "fixed", "terminals": ["a"]},
                "required": True,
            },
            "b": {
                "direction": "inout",
                "granularity": "link",
                "binding": {"kind": "fixed", "terminals": ["b"]},
                "required": True,
            },
        },
        "terminals": [
            {"id": "a", "modes": modes, "connector": connector},
            {"id": "b", "modes": modes, "connector": connector},
        ],
        "modes": mode_defs,
        "cable": cable_obj,
        "facts": facts,
    }


def make_rack_spec(
    spec_id: str = "test.rack.v1",
    *,
    rack_units: int = 42,
    width_mm: Optional[int] = None,
    height_mm: Optional[int] = None,
    depth_mm: Optional[int] = None,
    modes: Optional[list[dict[str, Any]]] = None,
    extra_facts: Optional[dict[str, Any]] = None,
) -> dict[str, Any]:
    facts: dict[str, Any] = {
        "rack_units": {"value": {"literal": rack_units}, "unit": "rack_units"}
    }
    if width_mm is not None:
        facts["width"] = {"value": {"literal": width_mm}, "unit": "millimeters"}
    if height_mm is not None:
        facts["height"] = {"value": {"literal": height_mm}, "unit": "millimeters"}
    if depth_mm is not None:
        facts["depth"] = {"value": {"literal": depth_mm}, "unit": "millimeters"}
    if extra_facts:
        facts.update(extra_facts)
    spec: dict[str, Any] = {
        "id": spec_id,
        "revision": "1",
        "kind": "rack",
        "source": CONFIGURED_SOURCE,
        "facts": facts,
    }
    if modes is not None:
        spec["modes"] = modes
    return spec
