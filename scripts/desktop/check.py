#!/usr/bin/env python3
"""Check actual Godot imports, model behavior, and an app-owned CompuTwin session."""

import argparse
import json
import os
from pathlib import Path
import shlex
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
from urllib.parse import urlsplit
import urllib.request


ROOT = Path(__file__).resolve().parents[2]


def require_script_uids(project):
    """Keep Godot imports from creating missing source-owned UID sidecars."""
    missing = sorted(str(script.relative_to(project)) + ".uid"
                     for script in project.rglob("*.gd")
                     if ".godot" not in script.relative_to(project).parts
                     and not script.with_suffix(".gd.uid").is_file())
    if missing:
        raise RuntimeError("missing source-owned Godot script UIDs: " + ", ".join(missing))


def owned_receipt(log):
    prefix = "COMPUTWIN_DESKTOP_SMOKE_RECEIPT "
    receipts = [json.loads(line.removeprefix(prefix)) for line in log.splitlines()
                if line.startswith(prefix)]
    if len(receipts) != 1 or receipts[0]["owned_backend_pid"] <= 0:
        raise RuntimeError("smoke did not exercise an app-owned engine")
    return receipts[0]


def assert_backend_closed(log):
    receipt = owned_receipt(log)
    deadline = time.monotonic() + 5
    while True:
        try:
            os.kill(receipt["owned_backend_pid"], 0)
        except ProcessLookupError:
            break
        if time.monotonic() >= deadline:
            raise RuntimeError("app left its backend process running")
        time.sleep(0.05)
    address = urlsplit(receipt["api_url"])
    if address.hostname != "127.0.0.1" or not address.port:
        raise RuntimeError("backend did not use its assigned loopback address")
    try:
        with socket.create_connection((address.hostname, address.port), timeout=2):
            raise RuntimeError("app left its backend listener running")
    except (ConnectionRefusedError, ConnectionResetError):
        pass


def capture_engine_layout(binary, source, destination):
    """Save the exact `/api/fabric/base` and `/api/layout` the desktop ingests for
    `source`, served by the real engine, so a Godot suite can load them offline."""
    destination.mkdir()
    session = destination / "session.json"
    with (destination / "view.log").open("w") as log:
        process = subprocess.Popen([str(binary), "view", str(source), "--no-open", "--port", "0",
                                    "--session-file", str(session)],
                                   cwd=ROOT, stdout=log, stderr=subprocess.STDOUT)
        try:
            deadline = time.monotonic() + 180
            while not session.exists():
                if process.poll() is not None:
                    raise RuntimeError(f"viewer API for {source} exited with {process.returncode}")
                if time.monotonic() > deadline:
                    raise RuntimeError(f"viewer API for {source} did not become ready")
                time.sleep(0.2)
            origin = json.loads(session.read_text())["api_url"]
            for name, path in (("base.json", "/api/fabric/base"), ("layout.json", "/api/layout")):
                with urllib.request.urlopen(origin + path, timeout=60) as response:
                    (destination / name).write_bytes(response.read())
        finally:
            process.terminate()
            process.wait(timeout=30)
    return destination / "base.json", destination / "layout.json"


def run_checked(arguments, output, name, marker=None, expected_success=True,
                verify_owned_exit=False, environment=None):
    # The group contains only this invocation and its owned backend. Clean up
    # the whole group on timeout as well as a failed app lifecycle assertion.
    with subprocess.Popen(arguments, cwd=ROOT, text=True, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, start_new_session=True,
                          env=environment) as process:
        try:
            log, _ = process.communicate(timeout=180)
            (output / f"{name}.log").write_text(log)
            if verify_owned_exit:
                # Assert before our backstop cleanup: the application itself
                # must stop its backend for this check to count as evidence.
                assert_backend_closed(log)
        except subprocess.TimeoutExpired:
            os.killpg(process.pid, signal.SIGTERM)
            try:
                log, _ = process.communicate(timeout=10)
            except subprocess.TimeoutExpired:
                os.killpg(process.pid, signal.SIGKILL)
                log, _ = process.communicate()
            (output / f"{name}.log").write_text(log)
            raise RuntimeError(f"{name} timed out; see {output}")
        finally:
            # Successful app exit must already have closed its backend. This
            # is also a backstop for failed checks and orphaned test children.
            try:
                os.killpg(process.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
    (output / f"{name}.log").write_text(log)
    if expected_success:
        if process.returncode or "SCRIPT ERROR:" in log or "ERROR:" in log:
            raise RuntimeError(f"{name} failed; see {output / (name + '.log')}")
        if marker and marker not in log:
            raise RuntimeError(f"{name} returned without its completion receipt")
    elif process.returncode == 0 or "COMPUTWIN_DESKTOP_SMOKE_PASS" in log:
        raise RuntimeError(f"{name} falsely succeeded for invalid input")
    return log


MINIMAL_CABLE = "fabric/valid/leaves[0]/spines[0]/links[0]/cable"


def cut_cable(api_url, cable_id=MINIMAL_CABLE):
    """Simulate a cable cut, so the backend holds a temporary graph."""
    request = urllib.request.Request(
        api_url + "/api/simulate/cable-cut", method="POST",
        data=json.dumps({"cable_id": cable_id}).encode(),
        headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(request, timeout=60) as response:
        if response.status != 200:
            raise RuntimeError(f"cable cut failed with HTTP {response.status}")


def assert_no_view_leftovers(tmpdir, mode):
    leftovers = sorted(path.name for path in Path(tmpdir).iterdir()
                       if path.name.startswith("computwin-view-"))
    if leftovers:
        raise RuntimeError(f"{mode} owner exit left {leftovers} in TMPDIR")


def check_owner_termination(common, script, fixture, binary, output, environment=None):
    """Terminate the actual Godot owner, preserving external API independence.

    Each run uses a private TMPDIR and cuts a cable first, so the backend holds
    a temporary graph that it must remove however its owner exits."""
    records = []
    for mode in ("normal", "SIGTERM", "SIGKILL"):
        receipt_file = output / f"owner-{mode}.json"
        log_path = output / f"owner-{mode}.log"
        close_file = output / f"owner-{mode}.close"
        tmpdir = Path(tempfile.mkdtemp(prefix=f"owner-{mode}-", dir=output))
        env = dict(os.environ if environment is None else environment,
                   COMPUTWIN_OWNER_RECEIPT=str(receipt_file), COMPUTWIN_OWNER_EXIT=mode,
                   COMPUTWIN_OWNER_CLOSE_FILE=str(close_file), TMPDIR=str(tmpdir))
        with log_path.open("w") as log:
            process = subprocess.Popen([*common, "--script", str(script), "--", "--input", str(fixture),
                                        "--backend", str(binary)], env=env, stdout=log,
                                       stderr=subprocess.STDOUT, start_new_session=True)
            receipt = None
            try:
                deadline = time.monotonic() + 90
                while not receipt_file.is_file():
                    if process.poll() is not None or time.monotonic() >= deadline:
                        raise RuntimeError(f"owned app did not become ready; see {log_path}")
                    time.sleep(0.05)
                receipt = json.loads(receipt_file.read_text())
                cut_cable(receipt["api_url"])
                if mode == "normal":
                    close_file.touch()
                else:
                    process.send_signal(getattr(signal, mode))
                status = process.wait(timeout=10)
                if mode == "normal" and status != 0:
                    raise RuntimeError(f"normal app close failed; see {log_path}")
                assert_backend_closed("COMPUTWIN_DESKTOP_SMOKE_RECEIPT " + json.dumps(receipt))
                assert_no_view_leftovers(tmpdir, mode)
                records.append({"mode": mode, "app_exit": status, **receipt})
            finally:
                if receipt:
                    backend = receipt["owned_backend_pid"]
                    try:
                        if os.getpgid(backend) == backend: os.killpg(backend, signal.SIGKILL)
                    except ProcessLookupError: pass
                try:
                    os.killpg(process.pid, signal.SIGTERM)
                except ProcessLookupError:
                    pass
                if process.poll() is None:
                    process.kill()
                    process.wait(timeout=10)
    (output / "owner-termination.json").write_text(json.dumps(records, indent=2) + "\n")
    return records


def check_owner_startup(common, script, fixture, binary, output):
    """Hold real Yosys/Tcl children during preparation, then close/kill Godot."""
    records = []
    for tool in ("yosys", "tclsh"):
        real = shutil.which(tool)
        if not real:
            raise RuntimeError(f"startup ownership check needs pinned {tool} on PATH")
        for mode in ("normal", "SIGTERM", "SIGKILL"):
            directory = output / f"startup-{tool}-{mode}"
            directory.mkdir()
            marker, receipt_file, close_file = (directory / name for name in ("tool.json", "owner.json", "close"))
            wrapper = directory / tool
            wrapper.write_text("#!" + sys.executable + "\n" +
                "import json,os,subprocess,sys\n" +
                f"real={real!r}\n" +
                "if '-V' in sys.argv: os.execv(real,[real,*sys.argv[1:]])\n" +
                "child=subprocess.Popen([real],stdin=subprocess.PIPE,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)\n" +
                f"open({str(marker)!r},'w').write(json.dumps({{'wrapper':os.getpid(),'native':child.pid}}))\n" +
                "child.wait()\n")
            wrapper.chmod(0o755)
            env = dict(os.environ, COMPUTWIN_OWNER_RECEIPT=str(receipt_file), COMPUTWIN_OWNER_EXIT=mode,
                       COMPUTWIN_OWNER_STARTUP=tool, COMPUTWIN_OWNER_CLOSE_FILE=str(close_file))
            env.pop("COMPUTWIN_FRONTEND", None)  # the Tcl leg runs under the default (native) front end
            # The native front end never runs Yosys, so the Yosys leg forces it.
            if tool == "yosys": env.update(COMPUTWIN_YOSYS=str(wrapper), COMPUTWIN_FRONTEND="yosys")
            else:
                # Select the external evaluator so this leg owns the tclsh child it observes.
                env["COMPUTWIN_EXTERNAL_TCL"] = "1"
                env["PATH"] = str(directory) + os.pathsep + env["PATH"]
            with (directory / "app.log").open("w") as log:
                process = subprocess.Popen([*common, "--script", str(script), "--", "--input", str(fixture),
                                            "--backend", str(binary)], env=env, stdout=log,
                                           stderr=subprocess.STDOUT, start_new_session=True)
                receipt, children = None, {}
                try:
                    deadline = time.monotonic() + 90
                    while not marker.is_file() or not receipt_file.is_file():
                        if process.poll() is not None or time.monotonic() >= deadline:
                            raise RuntimeError(f"native startup did not reach {tool}; see {directory}")
                        time.sleep(0.05)
                    receipt, children = json.loads(receipt_file.read_text()), json.loads(marker.read_text())
                    if mode == "normal": close_file.touch()
                    else: process.send_signal(getattr(signal, mode))
                    status = process.wait(timeout=10)
                    if mode == "normal" and status != 0:
                        raise RuntimeError(f"normal startup close failed; see {directory}")
                    deadline = time.monotonic() + 5
                    pids = [receipt["owned_backend_pid"], *children.values()]
                    while True:
                        alive = []
                        for pid in pids:
                            try: os.kill(pid, 0); alive.append(pid)
                            except ProcessLookupError: pass
                        if not alive: break
                        if time.monotonic() >= deadline:
                            raise RuntimeError(f"{tool} preparation outlived {mode}: {alive}")
                        time.sleep(0.05)
                    records.append({"tool": tool, "mode": mode, "app_exit": status,
                                    "owned_backend_pid": receipt["owned_backend_pid"], **children})
                finally:
                    if receipt:
                        backend = receipt["owned_backend_pid"]
                        for member in [backend, *children.values()]:
                            try:
                                if os.getpgid(member) == backend: os.killpg(backend, signal.SIGKILL)
                            except ProcessLookupError: pass
                    try: os.killpg(process.pid, signal.SIGKILL)
                    except ProcessLookupError: pass
                    if process.poll() is None: process.wait(timeout=10)
    (output / "owner-startup.json").write_text(json.dumps(records, indent=2) + "\n")
    return records


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--godot", required=True)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    if args.output:
        output = args.output.resolve()
        output.mkdir(parents=True, exist_ok=False)
    else:
        output = Path(tempfile.mkdtemp(prefix="computwin-desktop-check-")).resolve()
    project = ROOT / "apps/desktop"
    binary = args.binary.resolve()
    if not binary.is_file():
        parser.error(f"CompuTwin CLI is missing: {binary}")
    require_script_uids(project)
    common = [args.godot, "--headless", "--path", str(project)]
    run_checked([*common, "--editor", "--quit"], output, "imports")
    check_owner_startup(common, project / "tests/test_owner_lifetime.gd",
                        ROOT / "examples/designs/minimal-leaf-spine/design.v", binary, output)
    check_owner_termination(common, project / "tests/test_owner_lifetime.gd",
                            ROOT / "examples/designs/minimal-leaf-spine/design.v", binary, output)
    run_checked([*common, "--script", "res://tests/test_desktop.gd"], output,
                "model-tests", "COMPUTWIN_DESKTOP_TEST_PASS")
    run_checked([*common, "--script", "res://tests/test_unplaced.gd"], output,
                "unplaced-tests", "PASS explicit unplaced device inventory and display-only layout")
    base, layout = capture_engine_layout(binary, ROOT / "examples/designs/numa/design.v", output / "numa-layout")
    run_checked([*common, "--script", "res://tests/test_numa_unplaced.gd"], output,
                "numa-unplaced-tests", "COMPUTWIN_NUMA_UNPLACED_TEST_PASS",
                environment=dict(os.environ, COMPUTWIN_NUMA_BASE=str(base), COMPUTWIN_NUMA_LAYOUT=str(layout)))
    run_checked([*common, "--script", "res://tests/test_engine_geometry.gd"], output,
                "engine-geometry-tests", "COMPUTWIN_ENGINE_GEOMETRY_TEST_PASS")
    run_checked([*common, "--script", "res://tests/test_rack_equipment.gd"], output,
                "rack-equipment-tests", "COMPUTWIN_PASSIVE_EQUIPMENT_TEST_PASS")
    run_checked([*common, "--script", "res://tests/test_workspace.gd"], output,
                "workspace-tests", "COMPUTWIN_DESKTOP_WORKSPACE_TEST_PASS")
    run_checked([*common, "--script", "res://tests/test_rack_inspection.gd"], output,
                "rack-inspection-tests", "RACK_INSPECTION_PASS")
    run_checked([*common, "--script", "res://tests/test_rack_labels.gd"], output,
                "rack-label-tests", "RACK_LABELS_PASS")
    run_checked([*common, "--script", "res://tests/test_hierarchy_explorer.gd"], output,
                "hierarchy-explorer-tests", "HIERARCHY_EXPLORER_PASS")
    run_checked([*common, "--script", "res://tests/test_hardware_profiles.gd"], output,
                "hardware-profile-tests", "COMPUTWIN_HARDWARE_PROFILES_TEST_PASS")
    run_checked([*common, "--script", "res://tests/test_navigation.gd"], output,
                "navigation-tests", "COMPUTWIN_DESKTOP_NAVIGATION_TEST_PASS")
    run_checked([*common, "--script", "res://tests/test_cable_routes.gd"], output,
                "cable-route-tests", "COMPUTWIN_DESKTOP_CABLE_ROUTES_TEST_PASS")
    run_checked([*common, "--script", "res://tests/test_async.gd"], output,
                "async-tests", "COMPUTWIN_DESKTOP_ASYNC_TEST_PASS")
    run_checked([*common, "--script", "res://tests/test_faceplate.gd"], output,
                "faceplate-tests", "COMPUTWIN_DESKTOP_FACEPLATE_TEST_PASS")
    run_checked([*common, "--script", "res://tests/test_cable_breakdown.gd"], output,
                "cable-breakdown-tests", "COMPUTWIN_CABLE_BREAKDOWN_TEST_PASS")
    run_checked([*common, "--script", "res://tests/test_path.gd"], output,
                "path-tests", "COMPUTWIN_PATH_TEST_PASS")
    environment = dict(os.environ, COMPUTWIN_BIN=str(binary),
                       COMPUTWIN_EDITOR_TEST_DIR=str(output / "editor-workspace"))
    editor_log = run_checked(
        [*common, "--script", "res://tests/test_editor_session.gd"], output,
        "editor-session", "COMPUTWIN_EDITOR_SESSION_PASS", environment=environment)
    prefix = "COMPUTWIN_EDITOR_STOPPED_PIDS "
    stopped = [json.loads(line.removeprefix(prefix)) for line in editor_log.splitlines()
               if line.startswith(prefix)]
    if len(stopped) != 1 or len(stopped[0]) != 3:
        raise RuntimeError("editor regression did not report its replaced/closed backends")
    for pid in stopped[0]:
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            continue
        raise RuntimeError(f"editor session left backend {pid} running")
    for name, source, expected_devices, expected_cables in (
        ("native-unplaced", "tests/fixtures/verilog/direct/design.v", 2, 1),
        ("native-rack-to-chip", "examples/designs/rack-to-chip/design.v", 12, 24),
        ("native-manifest", "examples/designs/minimal-leaf-spine/design.json", 11, 16),
    ):
        native_log = run_checked(
            [*common, "--", "--input", str(ROOT / source), "--backend", str(binary), "--smoke-test"],
            output, name, "COMPUTWIN_DESKTOP_SMOKE_PASS", verify_owned_exit=True)
        marker = "COMPUTWIN_DESKTOP_SMOKE_PASS "
        native = [json.loads(line.removeprefix(marker)) for line in native_log.splitlines() if line.startswith(marker)]
        if len(native) != 1 or native[0]["cables"] != expected_cables or native[0]["entities"] - native[0]["racks"] != expected_devices:
            raise RuntimeError(f"{name} lost native device or cable inventory")
        if native[0]["cable_geometry"] != "unavailable; exact membership retained":
            raise RuntimeError(f"{name} invented physical cable geometry")
    fixture = ROOT / "examples/designs/rack-to-chip/design.v"
    log = run_checked([*common, "--", "--input", str(fixture), "--backend", str(binary),
                       "--smoke-test"], output, "owned-session", "COMPUTWIN_DESKTOP_SMOKE_PASS",
                      verify_owned_exit=True)
    receipt = owned_receipt(log)
    with tempfile.TemporaryDirectory(prefix="computwin-invalid-design-") as temporary:
        invalid = Path(temporary) / "design.v"
        (Path(temporary) / "design.json").write_text(json.dumps({
            "format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
            "library_dirs": [], "specifications": [], "constraints": [],
            "parameters": {}, "parameter_domains": {}, "objectives": []}))
        invalid.write_text("module design; this is not valid verilog(\n")
        invalid_log = run_checked(
            [*common, "--", "--input", str(invalid), "--backend", str(binary), "--smoke-test"],
            output, "invalid-input", expected_success=False)
        if ("SCRIPT ERROR:" in invalid_log or "could not open this design" not in invalid_log
                or "syntax error" not in invalid_log):
            raise RuntimeError("invalid design did not surface its actual engine error")
    with tempfile.TemporaryDirectory(prefix="computwin-fresh-desktop-") as temporary:
        temporary = Path(temporary)
        fresh = temporary / "fresh project with spaces"
        shutil.copytree(project, fresh, ignore=shutil.ignore_patterns(".godot"))
        runtime = shutil.which(args.godot)
        if runtime is None:
            raise RuntimeError(f"Godot executable was not found: {args.godot}")
        wrapper = temporary / "Godot smoke runtime"
        wrapper.write_text(
            '#!/bin/sh\nif [ "$1" = "--headless" ]; then\n'
            f'  exec {shlex.quote(runtime)} "$@"\nfi\n'
            f'exec {shlex.quote(runtime)} --headless "$@" --smoke-test\n')
        wrapper.chmod(0o755)
        environment = dict(os.environ)
        environment.pop("COMPUTWIN_DESKTOP_BIN", None)
        environment["COMPUTWIN_GODOT"] = str(wrapper)
        environment["COMPUTWIN_DESKTOP_PROJECT"] = str(fresh)
        run_checked([str(binary), "view", str(fixture)], output, "fresh-cli-launch",
                    "COMPUTWIN_DESKTOP_SMOKE_PASS", environment=environment)
    (output / "receipt.json").write_text(json.dumps({
        "status": "passed", "session": receipt,
        "checks": ["actual asset import", "Godot model assertions", "window resizing and camera input",
                   "collapsible workspace", "NVIDIA hardware profiles and reference population isolation",
                   "delayed-response UI tests",
                   "catalog faceplate controls", "cable breakdowns", "engine cable polylines", "real engine API",
                   "owned backend lifecycle", "invalid input fails",
                   "native Verilog unplaced and rack-to-chip inventory without fabricated cable geometry",
                   "editor save/reload, invalid-edit recovery, stale state and backend closure",
                   "fresh checkout CLI imports before launching real Godot"],
        "limits": "Headless checks; visual review and packaged relocation are separate.",
    }, indent=2) + "\n")
    print(f"PASS native desktop checks: {output / 'receipt.json'}")


if __name__ == "__main__":
    main()
