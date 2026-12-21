"""Run Unreal automation tests and optionally exercise a live CLI and renderer."""

import argparse
import gzip
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import time

sys.dont_write_bytecode = True
APP = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(APP / "tools"))
from build import ROOT, cli, prepare  # noqa: E402

VIEW = APP / "view"


def run(*args, fail=False, expect=(), timeout=100):
    # Engine helpers can outlive the editor and hold a pipe open after it exits.
    with tempfile.TemporaryFile(dir="/tmp") as output:
        result = subprocess.run(args, cwd=ROOT, stdout=output, stderr=subprocess.STDOUT, timeout=timeout)
        output.seek(0)
        log = output.read().decode(errors="replace")
    missing = [item for item in expect if item not in log]
    if (result.returncode != 0) != fail or missing:
        for line in log.splitlines():
            if "LogAutomationController: Error:" in line:
                print(line, file=sys.stderr)
        print(log[-5000:], file=sys.stderr)
        raise RuntimeError(f"{args[0]} exited {result.returncode}, missing {missing}")
    return log


def automation():
    for url in ("http://127.0.0.1:0", "http://127.0.0.1:65536", "http://example.org:4000"):
        run(VIEW, "--api", url, fail=True, expect=["expected http://127.0.0.1:PORT"])
    editor, project = prepare()
    log = run(editor, project, "-game", "-nullrhi", "-unattended", "-NoShaderCompile",
              "-nosplash", "-nosound", "-nop4", "-NoAnalytics", "-NoCrashDialog", "-NoTrace",
              "-stdout", "-FullStdOutLogOutput", "-ExecCmds=Automation RunTests CompuTwin.Viewer;Quit",
              "-TestExit=Automation Test Queue Empty", "-seconds=45",
              expect=["TEST COMPLETE. EXIT CODE: 0"])
    passed = set(re.findall(r"Test Completed\. Result=\{Success\}.*Path=\{CompuTwin\.Viewer\.(\w+)\}", log))
    required = {"ScopedLayout", "PickingAndGeometry", "PathAndBoundary", "Interior"}
    if not required <= passed:
        raise RuntimeError(f"Unreal tests missing or failed: {required - passed}")
    print(f"Passed {len(passed)} Unreal automation tests and launcher input checks.")


def replay(recordings, frames=None):
    cases = [json.loads(path.read_text()) for path in recordings.glob("*.json")]
    if not cases or any(c["status"] not in ("pass", "expected rejection") for c in cases):
        raise RuntimeError(f"Missing or failed corpus results in {recordings}")
    passed = [c for c in cases if c["status"] == "pass"]
    if not passed:
        raise RuntimeError("No loadable designs in recording")
    editor, project = prepare()
    if frames:
        from frames import verify
        frames = frames.resolve()
        frames.mkdir(parents=True, exist_ok=False)
        # The editor holds a scene per window until the capture queue starts.
        # Balance whole designs across bounded batches, including shape overhead.
        count = (sum(c["windows"] + 8 for c in passed) + 919) // 920
        batches = [[] for _ in range(count)]
        weights = [0] * count
        for case in sorted(passed, key=lambda c: (-c["windows"], c["design"])):
            i = weights.index(min(weights))
            batches[i].append(case)
            weights[i] += case["windows"] + 8
    else:
        batches = [passed]
    for i, batch in enumerate(batches):
        output = frames / f"render{i}" if frames else None
        with tempfile.TemporaryDirectory(prefix="computwin-corpus-", dir="/tmp") as tmp:
            replay_batch(editor, project, Path(tmp), recordings, batch, output)
        if output:
            verify(output, batch)


def replay_batch(editor, project, directory, recordings, passed, frames):
    windows = sum(c["windows"] for c in passed)
    transitions = sum(c["scopes"] - 1 for c in passed)
    for case in passed:
        name = case["design"].replace("/", "--") + ".jsonl"
        with gzip.open(recordings / (name + ".gz")) as source, (directory / name).open("wb") as dest:
            shutil.copyfileobj(source, dest)
    summary = f"Replayed {len(passed)} designs, {windows} windows, {transitions} transitions"
    flags = ["-nullrhi", "-NoShaderCompile"]
    commands = ""
    if frames:
        frames.mkdir()
        flags = ["-windowed", "-RenderOffScreen", "-ForceRes", "-ResX=480", "-ResY=300",
                 "-NoVSync", f"-CTFrames={frames}"]
        if sys.platform == "darwin":
            flags.append("-sm5")
        commands = "r.AntiAliasingMethod 0,r.MotionBlurQuality 0,r.ScreenPercentage 100,"
    run(editor, project, "/Engine/Maps/Entry", "-game", *flags, "-unattended",
        "-nosplash", "-nosound", "-nop4", "-NoAnalytics", "-NoCrashDialog", "-NoTrace",
        "-stdout", "-FullStdOutLogOutput", f"-CTCorpus={directory}",
        f"-ExecCmds={commands}Automation RunTests CompuTwin.Live.Corpus;Quit",
        "-TestExit=Automation Test Queue Empty", "-seconds=150", timeout=175,
        expect=["TEST COMPLETE. EXIT CODE: 0", "Result={Success} Name={Corpus}", summary])
    print(summary)


def walk(directory, design, test, leaf):
    editor, project = prepare()
    session = directory / (test + ".json")
    with subprocess.Popen([cli(), "view", design, "--port", "0", "--no-open",
                           "--exit-on-stdin-close", "--session-file", session],
                          cwd=ROOT, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL) as backend:
        try:
            for _ in range(300):
                if session.exists() or backend.poll() is not None:
                    break
                time.sleep(.1)
            if not session.exists():
                raise RuntimeError(f"Could not start the {design} navigation session")
            api = json.loads(session.read_text())["api_url"]
            flags = ["-sm5"] if sys.platform == "darwin" else []
            log = run(editor, project, "/Engine/Maps/Entry", "-game", "-windowed", "-RenderOffScreen",
                      "-ForceRes", "-ResX=1440", "-ResY=900", *flags, "-unattended", "-NoTrace",
                      "-nosplash", "-nosound", "-nop4", "-NoAnalytics", "-NoCrashDialog",
                      "-stdout", "-FullStdOutLogOutput", f"-CTApi={api}", "-seconds=65",
                      f"-ExecCmds=Automation RunTests CompuTwin.Live.{test};Quit",
                      "-TestExit=Automation Test Queue Empty",
                      expect=["TEST COMPLETE. EXIT CODE: 0", "Result={Success} Name={" + test + "}"])
            if leaf + "': 1 parts" not in log:
                raise RuntimeError(f"{test} failed to reach {leaf}")
        finally:
            backend.stdin.close()
            try:
                backend.wait(timeout=5)
            except subprocess.TimeoutExpired:
                backend.terminate()
    print(f"Passed {test} through {leaf}.")


def render(directory):
    rack = "examples/designs/rack-to-chip/design.v"
    walk(directory, rack, "RackWalk", "cores[3]/core")
    walk(directory, "examples/designs/riscv-hall/design.v", "MeshWalk",
         "rows[7]/columns[15]/ordinary/core")
    run(VIEW, "examples/designs/minimal-leaf-spine/design.v", "--select", "hosts[0]/server",
        "--capture", directory / "inventory.png",
        expect=["loaded scope '': 11 parts", "hosts[0]/server, 1 ports"])
    frame = directory / "rack view.png"
    log = run(VIEW, rack, "--select", "rack/servers[3]/host",
              "--from-port", "rack/servers[3]/host/nic0", "--to-port", "rack/servers[4]/host/nic0",
              "--play", "--capture", frame,
              expect=["loaded scope '': 13 parts", "rack/servers[3]/host, 2 ports, 4 hops"])
    image = frame.read_bytes()
    if not image.startswith(b"\x89PNG\r\n\x1a\n") or not re.search(r"active hop [1-4]", log):
        raise RuntimeError("Expected a PNG with active logical path playback")
    run(VIEW, rack, "--select", "missing-host", "--capture", frame, fail=True,
        expect=["Cannot capture selection 'missing-host'"])
    if frame.read_bytes() != image:
        raise RuntimeError("A failed capture replaced the previous image")
    scope = "DC/HALL/ROW_0/RACK_0"
    run(VIEW, "examples/designs/nvl72-two-racks/design.v", "--scope", scope,
        "--select", scope + "/gb200_tray_s0_0", "--capture", directory / "dense.png",
        expect=[f"loaded scope '{scope}': 28 parts, 27 children", "gb200_tray_s0_0, 8 ports"])
    site = "examples/designs/site-to-die/design.v"
    scope = "SITE/hall/row/racks[0]/rack"
    run(VIEW, site, "--scope", scope, "--select", scope, "--capture", directory / "rack.png",
        expect=[f"loaded scope '{scope}': 4 parts, 4 children"])
    board = scope + "/nodes[0]/node/board"
    run(VIEW, site, "--scope", board, "--select", board + "/pkg", "--capture", directory / "board.png",
        expect=[f"loaded scope '{board}': 5 parts, 5 children, 11 links, 6 levels"])
    print("Passed path playback, invalid capture, NVL72, generated rack and site-to-die board checks.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--render", action="store_true", help="Also run live GPU and CLI checks")
    parser.add_argument("--corpus", type=Path, help="Replay a directory recorded by corpus.py")
    parser.add_argument("--frames", type=Path, help="Render and verify corpus images in a new directory")
    options = parser.parse_args()
    if options.frames and not options.corpus:
        parser.error("--frames needs --corpus")
    automation()
    if options.corpus:
        replay(options.corpus, options.frames)
    if options.render:
        with tempfile.TemporaryDirectory(prefix="computwin-viewer-test-", dir="/tmp") as tmp:
            render(Path(tmp))
