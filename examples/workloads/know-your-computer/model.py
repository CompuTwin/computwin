"""Describe an Apple silicon Mac using a small allowlist of local observations."""
import argparse
import json
import platform
import re
import subprocess
from datetime import datetime, timezone
from pathlib import Path


def observe():
    if platform.system() != "Darwin" or platform.machine() != "arm64":
        raise ValueError("live capture requires a native Apple silicon process")

    def sysctl(key):
        return subprocess.check_output(["/usr/sbin/sysctl", "-n", key], text=True).strip()

    def number(key):
        return int(sysctl(key))

    props = ("physicalcpu", "logicalcpu", "l1icachesize", "l1dcachesize", "l2cachesize", "cpusperl2")
    levels = []
    for i in range(number("hw.nperflevels")):
        prefix = f"hw.perflevel{i}."
        levels.append({"name": sysctl(prefix + "name"), **{k: number(prefix + k) for k in props}})
    chip = sysctl("machdep.cpu.brand_string")
    display = json.loads(subprocess.check_output(
        ["/usr/sbin/system_profiler", "SPDisplaysDataType", "-json"]
    ))
    counts = [int(gpu["sppci_cores"]) for gpu in display["SPDisplaysDataType"]
              if gpu.get("sppci_model") == chip and str(gpu.get("sppci_cores", "")).isdecimal()]
    return {
        "observed": datetime.now(timezone.utc).isoformat(timespec="seconds"),
        "os": platform.mac_ver()[0],
        "build": sysctl("kern.osversion"),
        "model": sysctl("hw.model"),
        "chip": chip,
        "gpu_cores": counts[0] if len(counts) == 1 else None,
        "physicalcpu": number("hw.physicalcpu"),
        "logicalcpu": number("hw.logicalcpu"),
        "memsize": number("hw.memsize"),
        "pagesize": number("hw.pagesize"),
        "cachelinesize": number("hw.cachelinesize"),
        "perflevels": levels,
    }


def emit(host, out):
    """Model a logical unified-memory group without assuming OS CPU, NUMA node or die IDs."""
    def positive(n):
        return type(n) is int and n > 0

    levels = host["perflevels"]
    if not levels or any(not positive(host[key]) for key in
                         ("cachelinesize", "memsize", "logicalcpu", "physicalcpu", "pagesize")):
        raise ValueError("incomplete CPU, memory or cache observation")
    if (host["cachelinesize"] & (host["cachelinesize"] - 1)
            or any(not positive(level[key]) for level in levels for key in (
                "physicalcpu", "logicalcpu", "cpusperl2", "l1icachesize", "l1dcachesize",
                "l2cachesize"))
            or any(sum(group[key] for group in levels) != host[key]
                   for key in ("physicalcpu", "logicalcpu"))):
        raise ValueError("inconsistent CPU or cache observation")
    if any(level["physicalcpu"] != level["logicalcpu"]
           or level["physicalcpu"] % level["cpusperl2"] for level in levels):
        raise ValueError("cannot assign the reported CPUs to complete L2 groups")
    labels = [level["name"].lower() for level in levels]
    if len(set(labels)) != len(labels) or any(not re.fullmatch("[a-z]+", k) for k in labels):
        raise ValueError("expected distinct CPU class names")
    chip = re.sub("[^a-z0-9]+", ".", host["chip"].lower()).strip(".")
    if not chip.startswith("apple.m"):
        raise ValueError("expected an Apple silicon chip name")
    source = {"title": f'{host["chip"]} · macOS {host["os"]} ({host["build"]}) · sysctl and System Information',
              "revision": host["observed"], "reference": "host.json"}
    specs, declarations, body, caches = [], [], [], []

    def part(name, kind, instance=None, **fields):
        spec = f"observed.{chip}.{name}"
        specs.append({"id": spec, "revision": "1", "kind": kind, "source": source, **fields})
        if instance is None:
            return spec
        declarations.append(f'(* blackbox, rt_spec="{spec}" *) module observed_{name}; endmodule')
        names = [instance] if isinstance(instance, str) else instance
        for label in names:
            body.append(f"observed_{name} {label}();")

    for label, level in zip(labels, levels):
        slots = [f"{label}_{i}" for i in range(level["physicalcpu"])]
        part(label, "core", slots)
        for slot in slots:
            caches.append({"id": slot + ".l1d", "level": 1, "kind": "data", "cpu": [[slot]],
                           "capacity_bytes": level["l1dcachesize"], "line_bytes": host["cachelinesize"]})
            caches.append({"id": slot + ".l1i", "level": 1, "kind": "instruction", "cpu": [[slot]],
                           "capacity_bytes": level["l1icachesize"]})
        width = level["cpusperl2"]
        for i in range(0, len(slots), width):
            caches.append({"id": f"{label}.l2.{i // width}", "level": 2, "kind": "unified",
                           "cpu": [[slot] for slot in slots[i:i + width]],
                           "capacity_bytes": level["l2cachesize"]})
    part("memory", "memory", "unified_memory",
         facts={"capacity": {"value": {"literal": host["memsize"]}, "unit": "bytes"}})
    if positive(host.get("gpu_cores")):
        # An integrated graphics block shares the unified memory budget.
        part("gpu", "component", "graphics", facts={
            "core_count": {"value": {"literal": host["gpu_cores"]}, "unit": "count"},
        })
    cpus = [{"path": item["cpu"][0]} for item in caches if item["kind"] == "data"]
    computer = part("host", "computer", numa={
        "sockets": [{"id": "soc"}],
        "domains": [{"id": "unified", "socket_id": "soc", "cpu": cpus,
                     "memory": [{"path": ["unified_memory"]}]}],
        "caches": caches,
    })
    design = declarations + [f'(* rt_spec="{computer}" *) module development_mac;']
    design += ["    " + line for line in body]
    design += ["endmodule", "module design; development_mac host(); endmodule"]
    out.mkdir(parents=True)
    (out / "design.v").write_text("\n".join(design) + "\n", encoding="utf-8")
    for name, value in (
        ("host", host),
        ("design", {"format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
                    "specifications": ["specifications.json"]}),
        ("specifications", {"format": "computwin.specifications.v1", "components": specs}),
    ):
        (out / f"{name}.json").write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="new design directory")
    parser.add_argument("--capture", type=Path, help="replay a saved host.json instead of observing")
    args = parser.parse_args()
    emit(json.loads(args.capture.read_text()) if args.capture else observe(), args.output)
