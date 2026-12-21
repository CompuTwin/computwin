#!/usr/bin/env python3
"""Run and check versioned CompuTwin scale profiles (RT-ARCH-051).

A profile (``computwin.scale-profile/v1``, docs/performance/profile.schema.json)
names one release-built cargo test, its pinned inputs, the hardware class its
threshold was calibrated on, a resource ceiling, warm-up and measured
repetitions, the statistic per metric and a threshold derived from a retained
calibration result by the profile's declared rule. A result
(``computwin.scale-result/v1``, docs/performance/result.schema.json) retains
every raw sample plus machine, toolchain, source, input and executable
provenance.

Everything fails closed: a missing, skipped, failed, timed-out, killed,
incomparable (different hardware class or profile digest) or over-threshold
result is an error, and so is a calibrating profile without a threshold.

Usage:
  scale_profile.py --run PROFILE [--executable EXE] [--out RESULT] [--check]
  scale_profile.py --check --profile PROFILE --result RESULT
  scale_profile.py --calibrate --profile PROFILE --result RESULT [--write]
  scale_profile.py --validate PROFILE...
  scale_profile.py --gate [--claims CLAIMS] [--results-dir DIR]
  scale_profile.py --record-harness NAME --out RESULT --input PATH... --executable EXE
                   --sample LABEL:MILLISECONDS[:HTTP_STATUS:BYTES] ...
  scale_profile.py --check-harness RESULT
"""

from __future__ import annotations

import argparse
import datetime as _dt
import hashlib
import json
import math
import os
import platform
import re
import signal as _signal
import socket
import statistics
import subprocess
import sys
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PROFILE_SCHEMA = "computwin.scale-profile/v1"
RESULT_SCHEMA = "computwin.scale-result/v1"
CLAIMS_SCHEMA = "computwin.scale-claims/v1"
PERFORMANCE = ROOT / "docs/performance"
PROFILE_SCHEMA_PATH = PERFORMANCE / "profile.schema.json"
RESULT_SCHEMA_PATH = PERFORMANCE / "result.schema.json"
CLAIMS_PATH = PERFORMANCE / "claims.json"
PROFILES_DIR = PERFORMANCE / "profiles"
SOURCE_ROOTS = ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "crates")
# Fields that calibration binds together (the calibration machine becomes the
# hardware class); everything else defines the profile identity.
HARDWARE_KEYS = ("cpu_model", "logical_cpus", "cpu_quota", "memory_limit_bytes")
UNBOUND_PROFILE_FIELDS = ("status", "threshold", "hardware_class")


class ScaleError(Exception):
    pass


# --------------------------------------------------------------------------- schema
def schema_errors(value, schema: dict, where: str = "$") -> list[str]:
    """Validate the JSON Schema subset used by docs/performance/*.schema.json."""
    errors: list[str] = []
    if "oneOf" in schema:
        matches = [s for s in schema["oneOf"] if not schema_errors(value, s, where)]
        if len(matches) != 1:
            errors.append(f"{where}: matches {len(matches)} oneOf branches (need exactly 1)")
        return errors
    if "const" in schema and value != schema["const"]:
        return [f"{where}: must equal {schema['const']!r}"]
    if "enum" in schema and value not in schema["enum"]:
        return [f"{where}: {value!r} not in {schema['enum']!r}"]
    if "type" in schema:
        types = schema["type"] if isinstance(schema["type"], list) else [schema["type"]]
        checks = {
            "object": lambda v: isinstance(v, dict),
            "array": lambda v: isinstance(v, list),
            "string": lambda v: isinstance(v, str),
            "integer": lambda v: isinstance(v, int) and not isinstance(v, bool),
            "number": lambda v: isinstance(v, (int, float)) and not isinstance(v, bool),
            "boolean": lambda v: isinstance(v, bool),
            "null": lambda v: v is None,
        }
        if not any(checks[t](value) for t in types):
            return [f"{where}: expected {'/'.join(types)}, got {type(value).__name__}"]
    if isinstance(value, dict):
        for key in schema.get("required", []):
            if key not in value:
                errors.append(f"{where}: missing required {key!r}")
        props = schema.get("properties", {})
        for key, item in value.items():
            if key in props:
                errors += schema_errors(item, props[key], f"{where}.{key}")
            elif schema.get("additionalProperties") is False:
                errors.append(f"{where}: unexpected property {key!r}")
    if isinstance(value, list):
        if len(value) < schema.get("minItems", 0):
            errors.append(f"{where}: needs at least {schema['minItems']} items")
        if "items" in schema:
            for index, item in enumerate(value):
                errors += schema_errors(item, schema["items"], f"{where}[{index}]")
    if isinstance(value, str):
        if len(value) < schema.get("minLength", 0):
            errors.append(f"{where}: shorter than {schema['minLength']}")
        if "pattern" in schema and not re.search(schema["pattern"], value):
            errors.append(f"{where}: does not match {schema['pattern']!r}")
    if isinstance(value, (int, float)) and not isinstance(value, bool):
        if "minimum" in schema and value < schema["minimum"]:
            errors.append(f"{where}: below minimum {schema['minimum']}")
        if "exclusiveMinimum" in schema and value <= schema["exclusiveMinimum"]:
            errors.append(f"{where}: must exceed {schema['exclusiveMinimum']}")
    return errors


def load_json(path: Path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def unsupported_format(what: str, found: object, accepted: str) -> str:
    """The one message every reader gives for a format it does not accept (RT-ARCH-810)."""
    return f"unsupported {what} format: found {found}, accepted {accepted}"


def validate_profile(profile: dict) -> list[str]:
    if profile.get("schema") != PROFILE_SCHEMA:
        return [unsupported_format("scale profile", profile.get("schema"), PROFILE_SCHEMA)]
    errors = schema_errors(profile, load_json(PROFILE_SCHEMA_PATH))
    if errors:
        return errors
    if profile["status"] == "active" and profile["threshold"] is None:
        errors.append("$.threshold: an active profile needs a calibrated threshold")
    if profile["status"] == "calibrating" and profile["threshold"] is not None:
        errors.append("$.threshold: a calibrating profile cannot carry a threshold")
    if profile["status"] == "active" and profile["hardware_class"] is None:
        errors.append("$.hardware_class: an active profile needs its calibration hardware class")
    marker, names = profile["phases"]["marker"], profile["phases"]["names"]
    if bool(marker) != bool(names):
        errors.append("$.phases: marker and names must be declared together")
    if len(set(names)) != len(names):
        errors.append("$.phases.names: duplicate phase")
    return errors


def validate_result(result: dict) -> list[str]:
    if result.get("schema") != RESULT_SCHEMA:
        return [unsupported_format("scale result", result.get("schema"), RESULT_SCHEMA)]
    return schema_errors(result, load_json(RESULT_SCHEMA_PATH))


# --------------------------------------------------------------------------- provenance
def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def profile_sha256(profile: dict) -> str:
    bound = {k: v for k, v in profile.items() if k not in UNBOUND_PROFILE_FIELDS}
    return sha256_bytes(json.dumps(bound, sort_keys=True, separators=(",", ":")).encode())


def _read(path: str) -> str | None:
    try:
        return Path(path).read_text().strip()
    except OSError:
        return None


def _sysctl(name: str) -> str | None:
    try:
        return subprocess.check_output(["sysctl", "-n", name], text=True, timeout=10).strip()
    except (OSError, subprocess.SubprocessError):
        return None


def machine_identity() -> dict:
    cpu_model = None
    cpuinfo = _read("/proc/cpuinfo")
    if cpuinfo:
        match = re.search(r"^model name\s*:\s*(.+)$", cpuinfo, re.M)
        cpu_model = match.group(1).strip() if match else None
    cpu_model = cpu_model or _sysctl("machdep.cpu.brand_string")
    memory = None
    limit = _read("/sys/fs/cgroup/memory.max")
    if limit and limit.isdigit():
        memory = int(limit)
    if memory is None and cpuinfo is not None:
        meminfo = _read("/proc/meminfo") or ""
        match = re.search(r"^MemTotal:\s*(\d+) kB", meminfo, re.M)
        memory = int(match.group(1)) * 1024 if match else None
    if memory is None:
        value = _sysctl("hw.memsize")
        memory = int(value) if value and value.isdigit() else None
    quota = _read("/sys/fs/cgroup/cpu.max")
    if not cpu_model or not memory:
        raise ScaleError("cannot identify this machine's CPU model and memory limit")
    return {
        "hostname": socket.gethostname(),
        "cpu_model": cpu_model,
        "logical_cpus": os.cpu_count() or 0,
        "cpu_quota": quota,
        "memory_limit_bytes": memory,
        "os": f"{platform.system()} {platform.release()}",
        "arch": platform.machine(),
    }


def toolchain_identity() -> dict:
    try:
        rustc = subprocess.check_output(["rustc", "-V"], text=True, timeout=60).strip()
        cargo = subprocess.check_output(["cargo", "-V"], text=True, timeout=60).strip()
    except (OSError, subprocess.SubprocessError) as exc:
        raise ScaleError(f"toolchain identity unavailable: {exc}") from exc
    return {"rustc": rustc, "cargo": cargo, "python": sys.version.split()[0]}


def _git(*args: str) -> bytes | None:
    try:
        return subprocess.check_output(["git", *args], cwd=ROOT, stderr=subprocess.DEVNULL,
                                       timeout=120)
    except (OSError, subprocess.SubprocessError):
        return None


def source_files() -> list[str]:
    listed = _git("ls-files", "-co", "--exclude-standard", "-z", "--", *SOURCE_ROOTS)
    if listed is not None and _git("rev-parse", "--show-toplevel") is not None:
        names = [p.decode() for p in listed.split(b"\0") if p]
        return sorted(n for n in names if (ROOT / n).is_file())
    names = []
    for root in SOURCE_ROOTS:
        path = ROOT / root
        if path.is_file():
            names.append(root)
        elif path.is_dir():
            for item in path.rglob("*"):
                if item.is_file() and "__pycache__" not in item.parts \
                        and item.name != ".DS_Store" and "target" not in item.parts:
                    names.append(str(item.relative_to(ROOT)))
    return sorted(names)


def source_identity() -> dict:
    digest = hashlib.sha256()
    for name in source_files():
        digest.update(name.encode() + b"\0" + sha256_file(ROOT / name).encode() + b"\n")
    commit = (_git("rev-parse", "HEAD") or b"").decode().strip()
    diff = _git("diff", "HEAD", "--binary")
    worktree = sha256_bytes(diff) if diff is not None and commit else None
    commit = commit or os.environ.get("COMPUTWIN_CANDIDATE_COMMIT", "")
    worktree = worktree or os.environ.get("COMPUTWIN_CANDIDATE_WORKTREE_DIFF_SHA256", "")
    if not re.fullmatch(r"[0-9a-f]{40}", commit) or not re.fullmatch(r"[0-9a-f]{64}", worktree):
        raise ScaleError("source commit/worktree identity unavailable: run inside the Git "
                         "worktree or set COMPUTWIN_CANDIDATE_COMMIT and "
                         "COMPUTWIN_CANDIDATE_WORKTREE_DIFF_SHA256")
    return {"commit": commit, "worktree_diff_sha256": worktree,
            "source_sha256": digest.hexdigest()}


def now() -> str:
    return _dt.datetime.now(_dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


# --------------------------------------------------------------------------- run
def build_test_executable(profile: dict) -> Path:
    gen = profile["generator"]
    cmd = ["cargo", "test", "--locked", "--release", "-p", gen["package"],
           "--test", gen["test_target"], "--no-run", "--message-format=json"]
    proc = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True)
    if proc.returncode != 0:
        for line in proc.stdout.splitlines():
            try:
                msg = json.loads(line)
            except json.JSONDecodeError:
                continue
            if msg.get("reason") == "compiler-message" \
                    and msg.get("message", {}).get("level") == "error":
                sys.stderr.write(msg["message"].get("rendered") or "")
        sys.stderr.write(proc.stderr[-4000:])
        raise ScaleError(f"build failed: {' '.join(cmd)} exited {proc.returncode}")
    found = []
    for line in proc.stdout.splitlines():
        try:
            msg = json.loads(line)
        except json.JSONDecodeError:
            continue
        target = msg.get("target", {})
        if msg.get("reason") == "compiler-artifact" and msg.get("executable") \
                and target.get("name") == gen["test_target"] and "test" in target.get("kind", []):
            found.append(msg["executable"])
    if len(set(found)) != 1:
        raise ScaleError(f"expected one test executable for {gen['test_target']}, got {found}")
    return Path(found[0])


def _maxrss_kib(rusage) -> int:
    return int(rusage.ru_maxrss // 1024) if sys.platform == "darwin" else int(rusage.ru_maxrss)


def run_sample(profile: dict, executable: Path, label: str, warmup: bool) -> dict:
    gen = profile["generator"]
    argv = [str(executable), "--exact", gen["test_name"], "--test-threads", "1", "--nocapture"]
    if gen["ignored"]:
        argv.insert(1, "--include-ignored")
    package_dir = ROOT / gen["package_dir"]
    env = {**os.environ, "CARGO_MANIFEST_DIR": str(package_dir)}
    timeout = profile["resource_ceiling"]["timeout_seconds"]
    start = time.monotonic()
    proc = subprocess.Popen(argv, cwd=package_dir, env=env, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, start_new_session=True)
    chunks: list[bytes] = []
    reader = threading.Thread(target=lambda: chunks.extend(iter(proc.stdout.readline, b"")))
    reader.start()
    timed_out = threading.Event()

    def expire() -> None:
        timed_out.set()
        try:
            os.killpg(proc.pid, _signal.SIGKILL)
        except ProcessLookupError:
            pass

    timer = threading.Timer(timeout, expire)
    timer.start()
    _, status, rusage = os.wait4(proc.pid, 0)
    wall = time.monotonic() - start
    timer.cancel()
    proc.returncode = os.waitstatus_to_exitcode(status)
    reader.join()
    output = b"".join(chunks)
    text = output.decode("utf-8", "replace")
    phases: dict[str, int] = {}
    marker = profile["phases"]["marker"]
    if marker:
        for match in re.finditer(re.escape(marker) + r" phase=(\S+) elapsed_ms=(\d+)", text):
            phases.setdefault(match.group(1), int(match.group(2)))
    passed = re.findall(r"test result: ok\. (\d+) passed; (\d+) failed", text)
    sample = {
        "label": label,
        "warmup": warmup,
        "exit_code": os.WEXITSTATUS(status) if os.WIFEXITED(status) else None,
        "signal": os.WTERMSIG(status) if os.WIFSIGNALED(status) else None,
        "wall_seconds": round(wall, 6),
        "peak_rss_kib": _maxrss_kib(rusage),
        "phases": phases,
        "output_sha256": sha256_bytes(output),
    }
    if timed_out.is_set():
        sample["_status"] = "timeout"
    elif sample["signal"] is not None:
        sample["_status"] = "killed"
    elif sample["exit_code"] != 0 or passed != [("1", "0")]:
        sample["_status"] = "failed"
        sample["_why"] = f"exit {sample['exit_code']}, libtest summary {passed!r} (need 1 passed)"
    elif list(phases) != profile["phases"]["names"]:
        sample["_status"] = "failed"
        sample["_why"] = f"phases {list(phases)} != declared {profile['phases']['names']}"
    else:
        sample["_status"] = "complete"
    sys.stderr.write(f"[scale_profile] {label}: {sample['_status']} wall={wall:.3f}s "
                     f"peak_rss_kib={sample['peak_rss_kib']}\n")
    return sample


def run_profile(profile: dict, executable: Path | None) -> dict:
    errors = validate_profile(profile)
    if errors:
        raise ScaleError("invalid profile: " + "; ".join(errors))
    started = now()
    inputs = []
    for item in profile["inputs"]:
        actual = sha256_file(ROOT / item["path"])
        if actual != item["sha256"]:
            raise ScaleError(f"input {item['path']} sha256 {actual} != pinned {item['sha256']}")
        inputs.append({"path": item["path"], "sha256": actual})
    exe = executable or build_test_executable(profile)
    result = {
        "schema": RESULT_SCHEMA,
        "subject": {"profile_id": profile["profile_id"], "profile_version": profile["version"],
                    "profile_sha256": profile_sha256(profile)},
        "status": "complete",
        "machine": machine_identity(),
        "toolchain": toolchain_identity(),
        "source": source_identity(),
        "inputs": inputs,
        "executable": {"path": str(exe), "sha256": sha256_file(exe)},
        "samples": [],
        "started_at": started,
        "finished_at": started,
    }
    plan = [(f"warmup-{i + 1}", True) for i in range(profile["state"]["warmup_repetitions"])]
    plan += [(f"rep-{i + 1}", False) for i in range(profile["repetitions"])]
    for label, warmup in plan:
        sample = run_sample(profile, exe, label, warmup)
        status, why = sample.pop("_status"), sample.pop("_why", None)
        result["samples"].append(sample)
        if status != "complete":
            result["status"] = status
            result["failure"] = f"{label}: {why or status}"
            break
    if sha256_file(exe) != result["executable"]["sha256"]:
        result["status"] = "failed"
        result["failure"] = "test executable changed during measurement"
    result["finished_at"] = now()
    return result


# --------------------------------------------------------------------------- check
def measured(result: dict) -> list[dict]:
    return [s for s in result["samples"] if not s["warmup"]]


def check(profile: dict, result: dict) -> list[str]:
    errors = [f"profile {e}" for e in validate_profile(profile)]
    errors += [f"result {e}" for e in validate_result(result)]
    if errors:
        return errors
    subject = result["subject"]
    if "profile_id" not in subject:
        return ["result is a harness record, not a profile result"]
    if subject["profile_id"] != profile["profile_id"] \
            or subject["profile_version"] != profile["version"]:
        errors.append("incomparable: result belongs to another profile/version")
    if subject["profile_sha256"] != profile_sha256(profile):
        errors.append("incomparable: profile_sha256 differs from the profile definition")
    if result["status"] != "complete":
        errors.append(f"result status is {result['status']}: {result.get('failure', '')}")
    hardware, machine = profile["hardware_class"], result["machine"]
    for key in () if hardware is None else HARDWARE_KEYS:
        if hardware[key] != machine[key]:
            errors.append(f"incomparable: hardware {key} {machine[key]!r} != "
                          f"class {hardware['id']} {hardware[key]!r}")
    pinned = {(i["path"], i["sha256"]) for i in profile["inputs"]}
    if {(i["path"], i["sha256"]) for i in result["inputs"]} != pinned:
        errors.append("incomparable: result inputs differ from the pinned profile inputs")
    reps = measured(result)
    warmups = len(result["samples"]) - len(reps)
    expected_warmups = profile["state"]["warmup_repetitions"]
    if warmups != expected_warmups:
        errors.append(f"result has {warmups} warmup samples, profile needs {expected_warmups}")
    if len(reps) != profile["repetitions"]:
        errors.append(f"result has {len(reps)} measured samples, profile needs {profile['repetitions']}")
    for sample in result["samples"]:
        if sample["exit_code"] != 0 or sample["signal"] is not None:
            errors.append(f"sample {sample['label']} did not exit cleanly")
        if list(sample["phases"]) != profile["phases"]["names"]:
            errors.append(f"sample {sample['label']} phases differ from the declared phases")
        if sample["wall_seconds"] > profile["resource_ceiling"]["timeout_seconds"]:
            errors.append(f"sample {sample['label']} exceeded the timeout ceiling")
        if sample["peak_rss_kib"] is None \
                or sample["peak_rss_kib"] * 1024 > profile["resource_ceiling"]["memory_bytes"]:
            errors.append(f"sample {sample['label']} exceeded the resource ceiling")
    threshold = profile["threshold"]
    if profile["status"] != "active" or threshold is None:
        errors.append("profile is calibrating: no threshold, so no result can pass")
    # Check every sample and the calibration requirement before returning.
    # Invalid or absent measurements must never reach the aggregate statistics.
    if errors:
        return errors
    wall = statistics.median(s["wall_seconds"] for s in reps)
    peak = max(s["peak_rss_kib"] for s in reps)
    if wall > threshold["wall_seconds"]:
        errors.append(f"wall_seconds median {wall:.3f} > threshold {threshold['wall_seconds']}")
    if peak > threshold["peak_rss_kib"]:
        errors.append(f"peak_rss_kib max {peak} > threshold {threshold['peak_rss_kib']}")
    return errors


def derive_threshold(profile: dict, result: dict, result_bytes: bytes) -> dict:
    calibrating = dict(profile, status="calibrating", threshold=None)
    errors = [e for e in check(calibrating, result) if "calibrating" not in e]
    if errors:
        raise ScaleError("calibration result is not usable: " + "; ".join(errors))
    hardware = profile["hardware_class"]
    if hardware is not None and any(hardware[k] != result["machine"][k] for k in HARDWARE_KEYS):
        raise ScaleError("calibration result was measured outside the declared hardware class")
    rule, reps = profile["threshold_rule"], measured(result)
    wall = max(s["wall_seconds"] for s in reps) * rule["wall_seconds_factor"]
    peak = max(s["peak_rss_kib"] for s in reps)
    factor = round(rule["peak_rss_kib_factor"] * 100)
    return {
        "wall_seconds": math.ceil(wall * 10) / 10,
        "peak_rss_kib": -(-peak * factor // 100),
        "calibration_result_sha256": sha256_bytes(result_bytes),
    }


# --------------------------------------------------------------------------- gate
def required_profiles(claims: dict, profiles_dir: Path = PROFILES_DIR) -> list[str]:
    required = {row.get("profile_id") or "<contractual claim without profile_id>"
                for row in claims.get("claims", [])
                if row.get("classification") == "contractual"}
    for path in sorted(profiles_dir.glob("*.json")):
        if load_json(path).get("release_required") is True:
            required.add(path.stem)
    return sorted(required)


def gate(claims_path: Path, results_dir: Path | None, run: bool,
         profiles_dir: Path = PROFILES_DIR) -> list[str]:
    """Fail unless every contractual (or release_required) profile has a complete,
    comparable, passing result: missing, skipped, failed, timed-out, killed (OOM),
    incomparable and over-threshold results all block the release."""
    claims = load_json(claims_path)
    if claims.get("schema") != CLAIMS_SCHEMA:
        return [f"{claims_path}: "
                + unsupported_format("scale claims", claims.get("schema"), CLAIMS_SCHEMA)]
    errors: list[str] = []
    required = required_profiles(claims, profiles_dir)
    for profile_id in required:
        path = profiles_dir / f"{profile_id}.json"
        if not path.is_file():
            errors.append(f"{profile_id}: contractual profile file is missing")
            continue
        profile = load_json(path)
        result = None
        if run:
            try:
                result = run_profile(profile, None)
            except ScaleError as exc:
                errors.append(f"{profile_id}: run failed: {exc}")
                continue
            if results_dir is not None:
                results_dir.mkdir(parents=True, exist_ok=True)
                (results_dir / f"{profile_id}.result.json").write_text(json.dumps(result,
                                                                                  indent=2))
        else:
            found = results_dir / f"{profile_id}.result.json" if results_dir else None
            if found is None or not found.is_file():
                errors.append(f"{profile_id}: result is missing (skipped profiles cannot pass)")
                continue
            try:
                result = load_json(found)
            except (OSError, json.JSONDecodeError) as exc:
                errors.append(f"{profile_id}: unreadable result: {exc}")
                continue
        errors += [f"{profile_id}: {e}" for e in check(profile, result)]
    print(json.dumps({"scale_profiles_required": required, "errors": errors}))
    return errors


# --------------------------------------------------------------------------- harness
def record_harness(name: str, inputs: list[Path], executable: Path, samples: list[str],
                   status: str, failure: str | None, started: str | None = None) -> dict:
    """Bind one ad hoc harness run's raw samples to its full provenance.

    Each sample is ``LABEL:MILLISECONDS`` or ``LABEL:MILLISECONDS:HTTP_STATUS:BYTES``.
    """
    parsed = []
    for raw in samples:
        fields = raw.split(":")
        if len(fields) not in (2, 4) or not all(f.isdigit() for f in fields[1:]):
            raise ScaleError(f"malformed sample {raw!r}")
        sample = {"label": fields[0], "warmup": False, "exit_code": None, "signal": None,
                  "wall_seconds": int(fields[1]) / 1000, "peak_rss_kib": None, "phases": {},
                  "output_sha256": None}
        if len(fields) == 4:
            sample["http_status"], sample["bytes"] = int(fields[2]), int(fields[3])
        parsed.append(sample)
    result = {
        "schema": RESULT_SCHEMA,
        "subject": {"harness": name},
        "status": status,
        "machine": machine_identity(),
        "toolchain": toolchain_identity(),
        "source": source_identity(),
        "inputs": [{"path": str(p), "sha256": sha256_file(p)} for p in inputs],
        "executable": {"path": str(executable), "sha256": sha256_file(executable)},
        "samples": parsed,
        "started_at": started or now(),
        "finished_at": now(),
    }
    if failure:
        result["failure"] = failure
    errors = validate_result(result)
    if errors:
        raise ScaleError("harness result invalid: " + "; ".join(errors))
    return result


def check_harness(result: dict) -> list[str]:
    errors = validate_result(result)
    if errors:
        return errors
    if "harness" not in result["subject"]:
        return ["not a harness record"]
    if result["status"] != "complete":
        errors.append(f"harness status is {result['status']}")
    for sample in result["samples"]:
        if "http_status" in sample and not 200 <= sample["http_status"] < 300:
            errors.append(f"sample {sample['label']} has non-2xx status")
    return errors


# --------------------------------------------------------------------------- main
def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--run", type=Path, metavar="PROFILE")
    parser.add_argument("--profile", type=Path)
    parser.add_argument("--result", type=Path)
    parser.add_argument("--out", type=Path)
    parser.add_argument("--executable", type=Path)
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--check-harness", type=Path, metavar="RESULT")
    parser.add_argument("--calibrate", action="store_true")
    parser.add_argument("--write", action="store_true")
    parser.add_argument("--hardware-class-id")
    parser.add_argument("--validate", nargs="+", type=Path, metavar="PROFILE")
    parser.add_argument("--gate", action="store_true")
    parser.add_argument("--gate-run", action="store_true",
                        help="with --gate, run each required profile here instead of reading "
                             "--results-dir")
    parser.add_argument("--claims", type=Path, default=CLAIMS_PATH)
    parser.add_argument("--results-dir", type=Path)
    parser.add_argument("--record-harness", choices=["bench-2gw", "benchmark_scale"])
    parser.add_argument("--input", type=Path, action="append", default=[])
    parser.add_argument("--started-at")
    parser.add_argument("--sample", action="append", default=[])
    parser.add_argument("--status", default="complete",
                        choices=["complete", "failed", "timeout", "killed"])
    parser.add_argument("--failure")
    args = parser.parse_args(argv)
    try:
        if args.validate:
            failed = 0
            for path in args.validate:
                for error in validate_profile(load_json(path)):
                    print(f"{path}: {error}", file=sys.stderr)
                    failed = 1
            return failed
        if args.gate:
            return 1 if gate(args.claims, args.results_dir, args.gate_run) else 0
        if args.record_harness:
            if not (args.out and args.input and args.executable):
                raise ScaleError("--record-harness needs --out, --input and --executable")
            result = record_harness(args.record_harness, args.input, args.executable,
                                    args.sample, args.status, args.failure, args.started_at)
            args.out.write_text(json.dumps(result, indent=2) + "\n")
            return 0
        if args.check_harness:
            errors = check_harness(load_json(args.check_harness))
            for error in errors:
                print(error, file=sys.stderr)
            return 1 if errors else 0
        if args.run:
            profile = load_json(args.run)
            result = run_profile(profile, args.executable)
            out = args.out or Path(f"{profile['profile_id']}.result.json")
            out.write_text(json.dumps(result, indent=2) + "\n")
            print(f"[scale_profile] wrote {out} status={result['status']}", file=sys.stderr)
            if result["status"] != "complete":
                return 1
            if not args.check:
                return 0
            errors = check(profile, result)
        elif args.calibrate:
            if not (args.profile and args.result):
                raise ScaleError("--calibrate needs --profile and --result")
            profile = load_json(args.profile)
            threshold = derive_threshold(profile, load_json(args.result),
                                         args.result.read_bytes())
            result = load_json(args.result)
            hardware = {"id": args.hardware_class_id or "", **{
                k: result["machine"][k] for k in HARDWARE_KEYS}}
            print(json.dumps({"threshold": threshold, "hardware_class": hardware}, indent=2))
            if args.write:
                if profile["hardware_class"] is None and not args.hardware_class_id:
                    raise ScaleError("--write needs --hardware-class-id to bind a new class")
                if profile["hardware_class"] is not None:
                    hardware = profile["hardware_class"]
                profile["threshold"], profile["status"] = threshold, "active"
                profile["hardware_class"] = hardware
                args.profile.write_text(json.dumps(profile, indent=2) + "\n")
            return 0
        elif args.check:
            if not (args.profile and args.result):
                raise ScaleError("--check needs --profile and --result (or --run)")
            errors = check(load_json(args.profile), load_json(args.result))
        else:
            parser.error("choose one of --run, --check, --calibrate, --validate, --gate, "
                         "--record-harness, --check-harness")
            return 2
    except (ScaleError, OSError, json.JSONDecodeError, KeyError, ValueError) as exc:
        print(f"scale_profile: FAIL: {exc}", file=sys.stderr)
        return 1
    for error in errors:
        print(f"scale_profile: FAIL: {error}", file=sys.stderr)
    if not errors:
        print("scale_profile: PASS")
    return 1 if errors else 0


if __name__ == "__main__":
    raise SystemExit(main())
