"""Common local C toolchain execution and content-addressed evidence helpers."""
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import subprocess
import time

ROOT = Path(__file__).resolve().parents[1]
FLAGS = ("-std=c11", "-Wall", "-Wextra", "-Werror", "-pedantic-errors", "-O2")
MAX_OUTPUT = 8 * 1024 * 1024


def require(ok, message):
    if not ok:
        raise ValueError(message)


def digest(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


def file_digest(path):
    value = hashlib.sha256()
    with path.open("rb") as stream:
        while chunk := stream.read(65536):
            value.update(chunk)
    return "sha256:" + value.hexdigest()


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


def read_json(data):
    def unique(pairs):
        value = {}
        for key, child in pairs:
            require(key not in value, f"duplicate JSON member: {key}")
            value[key] = child
        return value
    return json.loads(data, object_pairs_hook=unique,
                      parse_constant=lambda value: (_ for _ in ()).throw(ValueError(f"invalid JSON constant: {value}")))


class Commands:
    def __init__(self, output):
        self.output = output
        self.records = []

    def run(self, label, command, expected=0, timeout=30, env=None):
        stdout = self.output / (label + ".stdout")
        stderr = self.output / (label + ".stderr")
        start = time.monotonic()
        stamp = datetime.now(timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z")
        with stdout.open("wb") as out, stderr.open("wb") as err:
            child = subprocess.Popen([str(arg) for arg in command], cwd=self.output, stdout=out, stderr=err, shell=False,
                                     env=None if env is None else {**os.environ, **env})
            try:
                code = child.wait(timeout=timeout)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait()
                self.record(label, command, child, "timeout", start, stamp, stdout, stderr, env)
                raise ValueError(f"{label} exceeded {timeout} seconds; child was reaped")
        self.record(label, command, child, code, start, stamp, stdout, stderr, env)
        require(stdout.stat().st_size <= MAX_OUTPUT and stderr.stat().st_size <= MAX_OUTPUT, f"{label} output exceeds the checker limit")
        require(code == expected if expected is not None else code != 0,
                f"{label} returned {code}; inspect {stderr}")
        return stdout.read_text(encoding="utf-8"), stderr.read_text(encoding="utf-8"), self.records[-1]

    def record(self, label, command, child, code, start, stamp, stdout, stderr, env):
        self.records.append({
            "label": label, "argv": [str(arg) for arg in command], "cwd": str(self.output),
            "pid": child.pid, "exit_code": code, "started_at": stamp,
            "seconds": round(time.monotonic() - start, 6), "reaped": child.returncode is not None,
            "stdout": stdout.name, "stdout_sha256": file_digest(stdout),
            "stderr": stderr.name, "stderr_sha256": file_digest(stderr),
            "environment_overrides": env or {},
        })
        write_json(self.output / "commands.json", self.records)


