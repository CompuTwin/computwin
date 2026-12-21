#!/usr/bin/env python3
"""Fail unless PATH selects an installed pinned HDL toolchain matching this checkout.

CI and the HDL lane use this before running conformance suites so that a
developer, pip or system elaborator cannot silently stand in for the product
runtime installed by tools/verilog/install.py.
"""
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys

YOSYS_VERSION = "Yosys 0.70 (git sha1 28ba3cb92,"


def host_key():
    return f"{platform.system()}-{platform.machine()}"


def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def check(source, env=None):
    env = dict(os.environ if env is None else env)
    source = Path(source)
    search = env.get("PATH", "")
    yosys = shutil.which("yosys", path=search)
    if yosys is None:
        raise ValueError("yosys is not on PATH; install with tools/verilog/install.py")
    root = Path(yosys).resolve().parent.parent
    metadata_path = root / "toolchain.json"
    if not metadata_path.is_file():
        raise ValueError(f"{yosys} is not an installed pinned toolchain (no toolchain.json)")
    metadata = json.loads(metadata_path.read_text())
    if metadata.get("format") != "computwin.installed-verilog.v1":
        raise ValueError(f"unsupported installed toolchain format: found {metadata.get('format')}, accepted computwin.installed-verilog.v1")
    key = host_key()
    if metadata.get("platform") != key:
        raise ValueError(f"toolchain platform {metadata.get('platform')} does not match host {key}")
    lock = json.loads((source / "tools/verilog/python-runtime.json").read_text())
    if lock.get("format") != "computwin.verilog-runtime.v1":
        raise ValueError(f"unsupported Verilog runtime lock format: found {lock.get('format')}, accepted computwin.verilog-runtime.v1")
    if metadata.get("python_archive_sha256") != lock["platforms"][key]["sha256"]:
        raise ValueError("installed runtime archive differs from tools/verilog/python-runtime.json")
    if metadata.get("yosys_source_sha256") != sha256(source / "tools/verilog/yosys-source.json"):
        raise ValueError("installed dependency lock differs from tools/verilog/yosys-source.json; reinstall")
    tclsh = shutil.which("tclsh", path=search)
    if tclsh is None or Path(tclsh).resolve() != (root / "bin/tclsh").resolve():
        raise ValueError(f"tclsh on PATH ({tclsh}) is not the pinned toolchain's {root / 'bin/tclsh'}")
    version = subprocess.check_output([yosys, "-V"], text=True, env=env).strip()
    if (not version.startswith(YOSYS_VERSION)
            or any(token in version.lower() for token in ("yowasp", "wasm", "wasi"))):
        raise ValueError(f"pinned elaborator mismatch: {version}")
    if version != metadata.get("yosys"):
        raise ValueError("installed executable identity differs from toolchain.json; reinstall")
    return {"root": str(root), "yosys": version, "platform": key,
            "yosys_source_sha256": metadata["yosys_source_sha256"]}


def main():
    try:
        report = check(Path(__file__).resolve().parents[2])
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as error:
        print(f"HDL toolchain check failed: {error}", file=sys.stderr)
        return 1
    print(json.dumps(report, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main())
