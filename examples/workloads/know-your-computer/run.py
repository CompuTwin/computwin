"""Select counter spacing from a sealed CompuTwin target and time both layouts."""
import argparse
import csv
import hashlib
import json
import math
import re
import statistics
import subprocess
import tempfile
from pathlib import Path


def layout(records):
    """Require one known L1 data width on every CPU member of this single computer."""
    cores, widths = set(), set()
    for detail in records:
        entity = detail["entity"]
        props = detail["properties"]

        def known(key):
            fact = props.get(key, {})
            if fact.get("state") != "known":
                raise ValueError(f"{entity['component_id']} needs known {key}")
            return fact["value"]

        if entity["owner_path"] != "host":
            raise ValueError("expected one computer named host")
        if known("component_kind") not in ("core", "cpu"):
            continue
        if entity["component_id"] in cores:
            raise ValueError("duplicate core")
        cores.add(entity["component_id"])
        count = known("configured_cache_count")
        if type(count) not in (int, float) or count != int(count) or not 0 < count <= len(props):
            raise ValueError("invalid cache count")
        lines = []
        for i in range(int(count)):
            prefix = f"configured_cache_{i}_"
            if known(prefix + "level") == 1 and known(prefix + "kind") == "data":
                key = prefix + "line_bytes"
                size = known(key)
                if props[key].get("unit") != "bytes" or not re.fullmatch(r"[1-9][0-9]*", str(size)):
                    raise ValueError("expected an exact line width in bytes")
                lines.append(int(size))
        if len(lines) != 1:
            raise ValueError("expected one L1 data cache per core")
        widths.add(lines[0])
    if len(widths) != 1:
        raise ValueError("no common L1 data line width across the modeled cores")
    width = widths.pop()
    if width < 64 or width > 4096 or width & (width - 1):
        raise ValueError("this eight-counter experiment requires a power of two from 64 to 4096")
    return {"cpu_components": len(cores), "line_bytes": width}


def read_target(cli, target, output):
    receipt = json.loads(subprocess.check_output([
        cli, "target", "export", target, "--kind", "internal_component", "--output", output,
    ]))
    if (receipt.get("format") != "computwin.target-export-jsonl.v1"
            or receipt.get("kinds") != ["internal_component"]
            or receipt.get("complete") is not True):
        raise ValueError("target export was incomplete")
    rows = output.read_bytes()
    if receipt["bytes"] != len(rows) or receipt["sha256"] != hashlib.sha256(rows).hexdigest():
        raise ValueError("export did not match the target receipt")
    records = rows.splitlines()
    if len(records) != receipt["records"]:
        raise ValueError("inconsistent record count")
    facts = layout(json.loads(line) for line in records)
    return {**facts, "target_sha256": receipt["evidence"]["sha256"]}


def benchmark(line, out, cxx):
    source = Path(__file__).with_name("counters.cc")
    program = out / "counters"
    subprocess.run([cxx, "-std=c++20", "-O3", "-pthread", "-Wall", "-Wextra",
                    f"-DTARGET_LINE_BYTES={line}", source, "-o", program], check=True)
    raw = subprocess.check_output([program], text=True)
    (out / "runs.csv").write_text(raw)
    rows = list(csv.DictReader(raw.splitlines()))
    if len(rows) != 12 or any(
        int(row["round"]) != i or row["first"] != ("separate" if i % 2 else "packed")
        or int(row["updates"]) != 8_000_000 or int(row["packed_bytes"]) != 64
        or int(row["separate_bytes"]) != 8 * line for i, row in enumerate(rows)
    ):
        raise ValueError("incomplete or inconsistent trials")

    def median(key):
        samples = [float(row[key]) for row in rows]
        if not all(math.isfinite(t) and t > 0 for t in samples):
            raise ValueError("invalid timing")
        return statistics.median(samples)

    packed, separate = median("packed_ms"), median("separate_ms")
    return {"paired_rounds": len(rows), "updates_per_run": 8_000_000,
            "packed_bytes": 64, "separate_bytes": 8 * line, "packed_median_ms": packed,
            "separate_median_ms": separate, "median_ratio": packed / separate}


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("target", type=Path)
    p.add_argument("--cli", default="computwin")
    p.add_argument("--cxx", default="c++")
    p.add_argument("--measure", action="store_true", help="run locally on the matching machine")
    p.add_argument("--output", type=Path, help="new directory for the export and optional measurements")
    args = p.parse_args()
    if args.output:
        output = args.output
        output.mkdir(parents=True)
    else:
        output = Path(tempfile.mkdtemp(prefix="computwin-counters-"))
    result = read_target(args.cli, args.target, output / "components.jsonl")
    if args.measure:
        result["local_measurement"] = benchmark(result["line_bytes"], output, args.cxx)
    (output / "result.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result, indent=2))
    print("Results in", output)
