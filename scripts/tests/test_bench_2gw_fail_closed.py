"""RT-ARCH-051: the 2GW viewer harness must fail closed.

Each case runs scripts/bench-2gw.sh against a stub `racktwin` executable that
serves (or fails to serve) the viewer endpoints, so the harness's exit status
is checked without building the real product.
"""

from __future__ import annotations

import hashlib
import json
import os
import socket
import stat
import subprocess
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = Path(os.environ.get("BENCH_2GW_SCRIPT", ROOT / "scripts" / "bench-2gw.sh"))

STUB = textwrap.dedent(
    """\
    #!{python}
    import http.server, os, sys, time
    mode = os.environ["STUB_MODE"]
    port = int(sys.argv[sys.argv.index("--port") + 1])
    if mode == "exit":
        sys.exit(3)
    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass
        def do_GET(self):
            if self.path == "/healthz":
                if mode == "never_ready":
                    self.send_response(503); self.end_headers(); return
                self.send_response(200); self.end_headers(); self.wfile.write(b"ok"); return
            if mode == "http_500" and self.path == "/api/fabric/base":
                self.send_response(500); self.end_headers(); return
            if mode == "http_404" and self.path == "/api/fabric/cables":
                self.send_response(404); self.end_headers(); return
            if mode == "slow" and self.path == "/api/layout":
                time.sleep(5)
            if mode == "reset" and self.path == "/api/fabric/cables":
                self.connection.close(); return
            body = b"{{}}"
            self.send_response(200)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
    http.server.HTTPServer(("127.0.0.1", port), Handler).serve_forever()
    """
)


def free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


class Bench2gwFailClosedTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        tmp = Path(self.tmp.name)
        self.stub = tmp / "racktwin"
        self.stub.write_text(STUB.format(python=sys.executable))
        self.stub.chmod(self.stub.stat().st_mode | stat.S_IEXEC)
        self.input = tmp / "design.v"
        self.input.write_text("module design(); endmodule\n")
        self.outdir = tmp / "out"
        self.log = tmp / "viewer.log"

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def run_harness(self, mode: str, **extra: str) -> subprocess.CompletedProcess[str]:
        env = dict(os.environ)
        env.update(
            STUB_MODE=mode,
            COMPUTWIN_BIN=str(self.stub),
            INPUT=str(self.input),
            OUTDIR=str(self.outdir),
            LOG=str(self.log),
            PORT=str(free_port()),
            READY_TIMEOUT_S="5",
            REQUEST_TIMEOUT_S="2",
        )
        env.update(extra)
        return subprocess.run(
            ["bash", str(SCRIPT)],
            cwd=ROOT,
            env=env,
            capture_output=True,
            text=True,
            timeout=60,
        )

    def assert_fails(self, mode: str, reason: str) -> None:
        result = self.run_harness(mode)
        self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn(reason, result.stderr)
        self.assertNotIn("bench-2gw: PASS", result.stdout)

    def test_success_prints_provenance_and_passes(self) -> None:
        result = self.run_harness("ok")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("bench-2gw: PASS", result.stdout)
        self.assertIn("input_sha256:", result.stdout)
        self.assertIn("executable_sha256:", result.stdout)

    def test_result_file_binds_machine_toolchain_commit_input_and_binary(self) -> None:
        result_file = Path(self.tmp.name) / "bench-2gw.result.json"
        run = self.run_harness("ok", RESULT_FILE=str(result_file))
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
        result = assert_bound_result(self, result_file, "bench-2gw", self.stub)
        self.assertEqual([s["label"] for s in result["samples"]], ["Layout", "Base", "Cables"])
        self.assertTrue(all(s["http_status"] == 200 for s in result["samples"]))
        # A failed run never leaves a complete result behind, not even a stale one.
        failed = self.run_harness("http_500", RESULT_FILE=str(result_file))
        self.assertNotEqual(failed.returncode, 0)
        self.assertFalse(result_file.exists())
        scale = BenchmarkScaleFailClosedTests("test_success_exits_zero")
        scale.setUp()
        try:
            scale_file = Path(scale.tmp.name) / "benchmark_scale.result.json"
            ran = scale.run_scale("ok", RESULT_FILE=str(scale_file))
            self.assertEqual(ran.returncode, 0, ran.stdout + ran.stderr)
            scale_result = assert_bound_result(self, scale_file, "benchmark_scale", scale.stub)
            self.assertEqual([s["label"] for s in scale_result["samples"]],
                             ["1hall/build", "1hall/viewer"])
            self.assertEqual(scale_result["samples"][1]["bytes"], 2)
            failed = scale.run_scale("viewer_crash", RESULT_FILE=str(scale_file))
            self.assertNotEqual(failed.returncode, 0)
            self.assertFalse(scale_file.exists())
        finally:
            scale.tearDown()

    def test_server_exit_before_readiness_fails(self) -> None:
        self.assert_fails("exit", "server exited before readiness")

    def test_readiness_timeout_fails(self) -> None:
        self.assert_fails("never_ready", "did not become ready")

    def test_non_2xx_status_fails(self) -> None:
        self.assert_fails("http_500", "Base returned HTTP 500")
        self.assert_fails("http_404", "Cables returned HTTP 404")

    def test_request_timeout_fails(self) -> None:
        self.assert_fails("slow", "Layout request failed")

    def test_transport_error_fails(self) -> None:
        self.assert_fails("reset", "Cables request failed")

    def test_missing_input_fails(self) -> None:
        result = self.run_harness("ok", INPUT=str(self.input) + ".missing")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("does not exist", result.stderr)

    def test_build_failure_fails(self) -> None:
        tmp = Path(self.tmp.name)
        fake_bin = tmp / "bin"
        fake_bin.mkdir()
        cargo = fake_bin / "cargo"
        cargo.write_text("#!/bin/sh\nexit 101\n")
        cargo.chmod(0o755)
        env = dict(os.environ)
        env.pop("COMPUTWIN_BIN", None)
        env.update(
            PATH=f"{fake_bin}:{env['PATH']}",
            INPUT=str(self.input),
            OUTDIR=str(self.outdir),
            LOG=str(self.log),
        )
        result = subprocess.run(
            ["bash", str(SCRIPT), "--build"],
            cwd=ROOT,
            env=env,
            capture_output=True,
            text=True,
            timeout=60,
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("release build failed", result.stderr)



SCALE_SCRIPT = ROOT / "scripts" / "benchmark_scale.sh"
SCALE_PROFILE = ROOT / "scripts" / "scale_profile.py"


def assert_bound_result(case: unittest.TestCase, path: Path, harness: str,
                        executable: Path) -> dict:
    """The retained result validates and binds machine, toolchain, source, input, binary."""
    case.assertTrue(path.is_file(), f"missing result file {path}")
    result = json.loads(path.read_text())
    check = subprocess.run([sys.executable, str(SCALE_PROFILE), "--check-harness", str(path)],
                           cwd=ROOT, capture_output=True, text=True)
    case.assertEqual(check.returncode, 0, check.stderr)
    case.assertEqual(result["schema"], "computwin.scale-result/v1")
    case.assertEqual(result["subject"], {"harness": harness})
    case.assertEqual(result["status"], "complete")
    for key in ("hostname", "cpu_model", "logical_cpus", "memory_limit_bytes"):
        case.assertTrue(result["machine"][key], key)
    case.assertTrue(result["toolchain"]["rustc"].startswith("rustc "))
    case.assertTrue(result["toolchain"]["cargo"].startswith("cargo "))
    case.assertRegex(result["source"]["commit"], r"^[0-9a-f]{40}$")
    case.assertRegex(result["source"]["worktree_diff_sha256"], r"^[0-9a-f]{64}$")
    case.assertRegex(result["source"]["source_sha256"], r"^[0-9a-f]{64}$")
    case.assertEqual(result["executable"]["sha256"],
                     hashlib.sha256(executable.read_bytes()).hexdigest())
    for item in result["inputs"]:
        case.assertEqual(item["sha256"], hashlib.sha256(Path(item["path"]).read_bytes()).hexdigest())
    case.assertTrue(result["inputs"])
    case.assertTrue(result["samples"])
    # Negative control: a result without its executable digest is rejected.
    broken = dict(result, executable={"path": result["executable"]["path"]})
    bad = path.with_suffix(".broken.json")
    bad.write_text(json.dumps(broken))
    rejected = subprocess.run([sys.executable, str(SCALE_PROFILE), "--check-harness", str(bad)],
                              cwd=ROOT, capture_output=True, text=True)
    case.assertNotEqual(rejected.returncode, 0)
    case.assertIn("sha256", rejected.stderr)
    # Negative control: a non-2xx sample is never a complete harness record.
    if any("http_status" in s for s in result["samples"]):
        failed = json.loads(json.dumps(result))
        next(s for s in failed["samples"] if "http_status" in s)["http_status"] = 500
        bad.write_text(json.dumps(failed))
        rejected = subprocess.run([sys.executable, str(SCALE_PROFILE), "--check-harness",
                                   str(bad)], cwd=ROOT, capture_output=True, text=True)
        case.assertNotEqual(rejected.returncode, 0)
    return result

SCALE_STUB = textwrap.dedent(
    """\
    #!{python}
    import http.server, json, os, sys
    from pathlib import Path
    mode = os.environ["STUB_MODE"]
    if sys.argv[1] == "build":
        if mode == "build_fail":
            print("build failed", file=sys.stderr); sys.exit(2)
        manifest = json.loads(Path(sys.argv[2]).read_text())
        assert manifest["format"] == "computwin.design.v1"
        assert manifest["parameters"]["HALLS"] == 1
        out = Path(sys.argv[sys.argv.index("-o") + 1])
        (out / "trust").mkdir(parents=True)
        (out / "model.sqlite").write_bytes(b"model")
        (out / "trust/model.sqlite.json").write_text("{{}}")
        sys.exit(0)
    assert sys.argv[1] == "view" and Path(sys.argv[2]).name == "model.sqlite"
    if mode == "viewer_crash":
        sys.exit(4)
    port = int(sys.argv[sys.argv.index("--port") + 1])
    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass
        def do_GET(self):
            code = 503 if mode == "never_ready" else (
                200 if self.path == "/api/fabric/base?limit=1" else 404)
            self.send_response(code)
            self.send_header("Content-Length", "2"); self.end_headers()
            self.wfile.write(b"{{}}")
    http.server.HTTPServer(("127.0.0.1", port), Handler).serve_forever()
    """
)


class BenchmarkScaleFailClosedTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.stub = Path(self.tmp.name) / "racktwin"
        self.stub.write_text(SCALE_STUB.format(python=sys.executable))
        self.stub.chmod(self.stub.stat().st_mode | stat.S_IEXEC)

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def run_scale(self, mode: str, **extra: str) -> subprocess.CompletedProcess[str]:
        env = dict(os.environ)
        env.update(
            STUB_MODE=mode,
            COMPUTWIN_BIN=str(self.stub),
            HALL_SCALES="1",
            VIEWER_READY_POLLS="4",
            REQUEST_TIMEOUT_S="2",
        )
        env.update(extra)
        return subprocess.run(
            ["bash", str(SCALE_SCRIPT)],
            cwd=ROOT,
            env=env,
            capture_output=True,
            text=True,
            timeout=60,
        )

    def test_success_exits_zero(self) -> None:
        result = self.run_scale("ok")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("Done.", result.stdout)

    def test_build_failure_exits_nonzero(self) -> None:
        result = self.run_scale("build_fail")
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn("FAIL", result.stdout)

    def test_viewer_crash_exits_nonzero(self) -> None:
        result = self.run_scale("viewer_crash")
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn("CRASH", result.stdout)

    def test_viewer_readiness_timeout_exits_nonzero(self) -> None:
        result = self.run_scale("never_ready")
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn("TIMEOUT", result.stdout)


if __name__ == "__main__":
    unittest.main()
