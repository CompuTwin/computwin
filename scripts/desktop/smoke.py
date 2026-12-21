#!/usr/bin/env python3
"""Run an assembled native app outside the checkout without developer tools."""

import argparse
from collections import Counter
import json
import os
from pathlib import Path
import re
import signal
import shutil
import subprocess
import tempfile
import time
import urllib.request
import urllib.error

from assemble import audit_runtime, release, verify_app_checksums
from check import check_owner_termination


def stop_owned(process):
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()


def stop_group(pid):
    try:
        os.killpg(pid, signal.SIGTERM)
    except ProcessLookupError:
        pass


def run_native(launcher, arguments, home, environment, log_path):
    process = subprocess.Popen(
        [str(launcher), "--headless", "--", *arguments, "--smoke-test"],
        cwd=home, env=environment, text=True, stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT, start_new_session=True,
    )
    try:
        log, _ = process.communicate(timeout=120)
    except BaseException:
        stop_group(process.pid)
        stop_owned(process)
        raise
    log_path.write_text(log)
    if (process.returncode or "SCRIPT ERROR:" in log or "ERROR:" in log
            or "COMPUTWIN_DESKTOP_SMOKE_PASS" not in log):
        stop_group(process.pid)
        raise RuntimeError(f"native packaged app failed; see {log_path}")
    return process.pid, log


def assert_owned_backend_stopped(log):
    prefix = "COMPUTWIN_DESKTOP_SMOKE_RECEIPT "
    receipts = [json.loads(line[len(prefix):]) for line in log.splitlines()
                if line.startswith(prefix)]
    if len(receipts) != 1:
        raise RuntimeError("owned native smoke did not emit exactly one lifecycle receipt")
    receipt = receipts[0]
    backend_pid = receipt.get("owned_backend_pid")
    if not isinstance(backend_pid, int) or backend_pid <= 0:
        raise RuntimeError("standalone application did not start an owned engine")
    deadline = time.monotonic() + 5
    while True:
        try:
            os.kill(backend_pid, 0)
        except ProcessLookupError:
            break
        if time.monotonic() >= deadline:
            raise RuntimeError("owned backend survived native app shutdown")
        time.sleep(0.1)
    try:
        with urllib.request.urlopen(receipt["api_url"] + "/readyz", timeout=1):
            raise RuntimeError("owned backend API remains reachable after app shutdown")
    except (urllib.error.URLError, TimeoutError):
        pass
    return receipt


def check_native_inventory(log, project):
    prefix = "COMPUTWIN_DESKTOP_SMOKE_PASS "
    records = [json.loads(line[len(prefix):]) for line in log.splitlines() if line.startswith(prefix)]
    racks, devices, cables = {"minimal-leaf-spine": (0, 11, 16), "rack-to-chip": (1, 12, 24)}[project]
    if (len(records) != 1 or records[0].get("racks") != racks
            or records[0].get("entities") != devices + racks or records[0].get("cables") != cables
            or records[0].get("cable_geometry") != "unavailable; exact membership retained"):
        raise RuntimeError(f"native app lost {project} inventory or invented cable geometry")
    return records[0]


def check_fixture_layout(layout, model):
    fabric = model["fabric"]
    devices = fabric["computes"] + fabric["switches"]
    counts = {key: len(layout[key]) for key in ("racks", "devices", "panels", "unplaced_devices")}
    # The shipped minimal fixture declares connectivity, with no physical rack
    # coordinates or device positions. Display placement cannot become fact.
    if (len(fabric["computes"]) != 8 or len(fabric["switches"]) != 3
            or len(fabric["connections"]) != 16 or fabric["racks"]
            or counts != {"racks": 0, "devices": 0, "panels": 0, "unplaced_devices": 11}
            or Counter(row["path"] for row in layout["unplaced_devices"])
                != Counter(row["path"] for row in devices)
            or any(row.get("position_3d") is not None for row in devices)):
        raise RuntimeError(f"packaged fixture lost native inventory or invented physical placement: {counts}")
    return counts


def fetch_fixture_layout(api_url):
    with urllib.request.urlopen(api_url + "/api/layout", timeout=10) as response:
        layout = json.load(response)
    with urllib.request.urlopen(api_url + "/api/system-model", timeout=10) as response:
        model = json.load(response)["system_model"]
    return check_fixture_layout(layout, model)


def check_rendered_cli_launch(cli, launcher, fixture, home, environment, log_path):
    """Opt-in GUI check of automatic bundle discovery and CLI-owned lifecycle."""
    native_pid = None
    api_url = None
    with log_path.open("w") as log:
        engine = subprocess.Popen([str(cli), "view", str(fixture), "--port", "0"],
                                  cwd=home, env=environment, stdout=log,
                                  stderr=subprocess.STDOUT, start_new_session=True)
        try:
            deadline = time.monotonic() + 90
            while native_pid is None or api_url is None:
                if engine.poll() is not None:
                    raise RuntimeError(f"packaged CLI failed to launch its native app; see {log_path}")
                match = re.search(r"Listening on (http://127\.0\.0\.1:[1-9][0-9]*)", log_path.read_text())
                if match:
                    api_url = match.group(1)
                processes = subprocess.check_output(["/bin/ps", "-axo", "pid=,ppid=,command="], text=True)
                for line in processes.splitlines():
                    fields = line.strip().split(None, 2)
                    if (len(fields) == 3 and int(fields[1]) == engine.pid
                            and str(launcher.with_name("CompuTwinRuntime").resolve()) in fields[2]):
                        native_pid = int(fields[0])
                if time.monotonic() >= deadline:
                    raise RuntimeError("packaged CLI did not discover/start its bundled native runtime")
                time.sleep(0.1)
            fetch_fixture_layout(api_url)
            # Exercise the supervisor's app-exit path. This is a process-level
            # lifecycle check; human close-button interaction is separate.
            os.kill(native_pid, signal.SIGTERM)
            engine.wait(timeout=15)
            try:
                with urllib.request.urlopen(api_url + "/readyz", timeout=1):
                    raise RuntimeError("CLI-owned API remained open after the native app exited")
            except (urllib.error.URLError, TimeoutError):
                pass
            return {"native_pid": native_pid, "api_url": api_url,
                    "engine_exit_code": engine.returncode, "app_exit_trigger": "SIGTERM"}
        finally:
            stop_group(engine.pid)
            stop_owned(engine)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bundle", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--rendered-cli-launch", action="store_true",
                        help="also open a native window through bundled CLI discovery, then stop it")
    args = parser.parse_args()
    app = args.bundle.resolve()
    manifest = app.with_name(app.name + ".SHA256SUMS")
    verify_app_checksums(app, manifest)
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory(prefix="computwin-native-relocation-") as temporary:
        temporary = Path(temporary)
        installed = temporary / "relocated apps with spaces" / "CompuTwin.app"
        shutil.copytree(app, installed, symlinks=True)
        home = temporary / "empty home"
        home.mkdir()
        environment = {
            "PATH": "/usr/bin:/bin", "HOME": str(home), "TMPDIR": str(temporary),
            "LANG": "en_US.UTF-8",
        }
        resources = installed / "Contents/Resources"
        cli = resources / "bin/computwin"
        launcher = installed / "Contents/MacOS/CompuTwin"
        metadata = json.loads((resources / "desktop-package.json").read_text())
        version = subprocess.check_output([str(cli), "--version"], cwd=home,
                                          env=environment, text=True).strip()
        if version != metadata["cli_version"]:
            raise RuntimeError("relocated engine version differs from assembled engine")
        cli_images = release.audit_macho_dependencies(resources)
        audit_runtime(installed / "Contents/MacOS/CompuTwinRuntime")
        subprocess.run(["/usr/bin/codesign", "--verify", "--deep", "--strict", str(installed)], check=True)
        fixture = resources / "share/computwin/examples/designs/minimal-leaf-spine/design.v"
        session_file = home / "viewer session.json"
        with (output / "backend.log").open("w") as backend_log:
            backend = subprocess.Popen([
                str(cli), "view", str(fixture), "--no-open", "--port", "0",
                "--session-file", str(session_file),
            ], cwd=home, env=environment, stdout=backend_log, stderr=subprocess.STDOUT)
            try:
                deadline = time.monotonic() + 90
                while not session_file.is_file():
                    if backend.poll() is not None:
                        raise RuntimeError(f"bundled engine exited before readiness; see {output / 'backend.log'}")
                    if time.monotonic() >= deadline:
                        raise RuntimeError("bundled engine did not publish a session file")
                    time.sleep(0.1)
                session = json.loads(session_file.read_text())
                if session.get("version") != 1 or not session.get("input"):
                    raise RuntimeError(f"invalid native engine session: {session}")
                api_url = session["api_url"]
                if not api_url.startswith("http://127.0.0.1:") or api_url.endswith(":0"):
                    raise RuntimeError(f"engine did not bind an assigned loopback port: {api_url}")
                counts = fetch_fixture_layout(api_url)
                native_pid, _ = run_native(launcher, ["--api", api_url], home,
                                           environment, output / "native-external.log")
                stop_group(native_pid)
                # This is an externally supplied API; closing the app must not
                # terminate that engine process.
                if backend.poll() is not None:
                    raise RuntimeError("native client terminated an externally owned backend")
                with urllib.request.urlopen(api_url + "/readyz", timeout=5) as response:
                    if response.status != 200:
                        raise RuntimeError("external backend no longer ready after native exit")
            finally:
                stop_owned(backend)
        native_journeys = {}
        for project in ("minimal-leaf-spine", "rack-to-chip"):
            source = resources / "share/computwin/examples/designs" / project / "design.v"
            native_pid, native_log = run_native(launcher, ["--input", str(source)], home,
                                                environment, output / f"native-owned-{project}.log")
            try:
                native_journeys[project] = {
                    "inventory": check_native_inventory(native_log, project),
                    "owned_backend": assert_owned_backend_stopped(native_log),
                }
            finally:
                stop_group(native_pid)
        # Prove saved-model viewing does not consult bundled authoring inputs or
        # HDL tools. Restore the signed bundle before its final integrity check.
        saved_graph = home / "source-free.graph"
        subprocess.run([str(cli), "build", str(fixture), "-o", str(saved_graph)],
                       cwd=home, env=environment, check=True, capture_output=True, text=True)
        moved = []
        try:
            for relative, name in (("share/computwin", "hidden-inputs"),
                                   ("runtime/verilog", "hidden-verilog")):
                original = resources / relative
                hidden = temporary / name
                shutil.move(original, hidden)
                moved.append((original, hidden))
            native_pid, native_log = run_native(launcher, ["--input", str(saved_graph)], home,
                                                environment, output / "native-source-free.log")
            try:
                source_free = {"inventory": check_native_inventory(native_log, "minimal-leaf-spine"),
                               "owned_backend": assert_owned_backend_stopped(native_log)}
            finally:
                stop_group(native_pid)
        finally:
            for original, hidden in reversed(moved):
                shutil.move(hidden, original)
        owned_receipt = native_journeys["minimal-leaf-spine"]["owned_backend"]
        owner_script = output / "test_owner_lifetime.gd"
        shutil.copy2(Path(__file__).resolve().parents[2] / "apps/desktop/tests/test_owner_lifetime.gd", owner_script)
        owner_termination = check_owner_termination(
            [str(launcher), "--headless"], owner_script, fixture, cli, output, environment)
        cli_receipt = None
        if args.rendered_cli_launch:
            cli_receipt = check_rendered_cli_launch(cli, launcher, fixture, home, environment,
                                                     output / "native-cli-launch.log")
        verify_app_checksums(installed, manifest)
        subprocess.run(["/usr/bin/codesign", "--verify", "--deep", "--strict", str(installed)], check=True)
    receipt = {
        "status": "passed", "package": metadata, "layout_counts": counts,
        "native_cli_images_audited": cli_images,
        "owned_backend_receipt": owned_receipt,
        "native_journeys": native_journeys,
        "source_free_saved_graph": source_free,
        "owner_termination": owner_termination,
        "rendered_cli_launch": cli_receipt,
        "environment": {"PATH": "/usr/bin:/bin", "HOME": "empty temporary home", "relocated": True},
        "checks": ["bundle checksums", "Mach-O dependency closure", "ad-hoc signature",
                   "bundled engine discovery", "real session readiness", "real fixture layout",
                   "native PCK loads actual API", "source-free saved graph viewer", "external engine survives app close",
                   "standalone app discovers bundled engine", "owned engine stops with app",
                   "owned API stops after normal close, SIGTERM and SIGKILL",
                   "unchanged application after execution"],
        "limitations": "Headless data/lifecycle smoke plus optional CLI process launch; visual quality, fresh pilot host, release signing and notarization remain separate.",
    }
    (output / "receipt.json").write_text(json.dumps(receipt, indent=2, sort_keys=True) + "\n")
    print(json.dumps({"status": "passed", "receipt": str(output / "receipt.json")}))


if __name__ == "__main__":
    main()
