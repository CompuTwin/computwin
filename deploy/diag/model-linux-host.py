#!/usr/bin/env python3
"""Capture a Linux host and emit a diagnostic CompuTwin design and MemDev workspace."""

import argparse
from collections import Counter
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import re
import sys


CAPTURE_FORMAT = "computwin.linux-host-capture.v1"
ENGINE_SOURCE = "crates/fabric-engine/src/build/paths.rs"
SYS = Path("/sys/devices/system")
PROC = Path("/proc")


def read(path):
    try:
        return path.read_text().strip()
    except OSError:
        return None


def numbered(path, prefix):
    entries = (item for item in path.glob(f"{prefix}[0-9]*") if item.name[len(prefix):].isdigit())
    return sorted(entries, key=lambda item: int(item.name[len(prefix):]))


def identity(value):
    if value is not None and re.fullmatch(r"[0-9]+", str(value)):
        return int(value)
    return None


def mem_total(path):
    match = re.search(r"\bMemTotal:\s+([0-9]+)\s+kB\b", read(path) or "")
    return int(match[1]) * 1024 if match else None


def ranges(value):
    if value is None:
        return None
    bounds = []
    for token in value.split(",") if value else ():
        match = re.fullmatch(r"([0-9]+)(?:-([0-9]+))?", token)
        if not match:
            raise ValueError(f"invalid Linux CPU/node list {value!r}")
        lo, hi = int(match[1]), int(match[2] or match[1])
        if lo > hi or (bounds and bounds[-1][1] >= lo):
            raise ValueError(f"invalid Linux CPU/node list {value!r}")
        bounds.append((lo, hi))
    return bounds


def members(bounds, identifiers):
    return {item for item in identifiers if any(lo <= item <= hi for lo, hi in bounds)}


def eligible_members(identifiers, process_mask, effective_mask):
    """The process mask supplies placement evidence; the cgroup can narrow it."""
    allowed = members(ranges(process_mask) or (), identifiers)
    if effective_mask is not None:
        allowed = members(ranges(effective_mask), allowed)
    return allowed


def allocation():
    status = dict(
        tuple(line.split(":", 1)) for line in (read(PROC / "self/status") or "").splitlines()
        if ":" in line
    )
    result = {
        "cpus_allowed": status.get("Cpus_allowed_list", "").strip() or None,
        "mems_allowed": status.get("Mems_allowed_list", "").strip() or None,
        "cgroup_v2": {},
    }
    for line in (read(PROC / "self/cgroup") or "").splitlines():
        if not line.startswith("0::"):
            continue
        group = Path(line[3:])
        for mount in (read(PROC / "self/mountinfo") or "").splitlines():
            head, _, tail = mount.partition(" - ")
            if not tail.startswith("cgroup2 "):
                continue
            _, _, _, root, target, *_ = head.split()
            try:
                directory = Path(target) / group.relative_to(root)
            except ValueError:
                continue
            result["cgroup_v2"] = {
                key: read(directory / key)
                for key in ("cpu.max", "cpuset.cpus.effective", "cpuset.mems.effective", "memory.max")
            }
            break
    return result


def observe():
    if sys.platform != "linux":
        raise ValueError("live observation requires Linux; use --capture to replay a saved capture")
    cpu_root = SYS / "cpu"
    cpus = numbered(cpu_root, "cpu")
    online = read(cpu_root / "online")
    if online is not None:
        active = members(ranges(online), [int(cpu.name[3:]) for cpu in cpus])
        cpus = [cpu for cpu in cpus if int(cpu.name[3:]) in active]
    host = os.uname()
    return {
        "format": CAPTURE_FORMAT,
        "time": datetime.now(timezone.utc).isoformat(),
        "hostname": host.nodename,
        "kernel": host.release,
        "architecture": host.machine,
        "cpu_models": sorted(set(re.findall(
            r"^(?:model name|Processor)\s*:\s*(.+)$", read(PROC / "cpuinfo") or "", re.M
        ))),
        "online": online,
        "cpus": [
            {
                "cpu": int(cpu.name[3:]),
                "socket": identity(read(cpu / "topology/physical_package_id")),
                "core": identity(read(cpu / "topology/core_id")),
                "siblings": read(cpu / "topology/thread_siblings_list"),
                "caches": [
                    {field: read(cache / field) for field in (
                        "id", "level", "type", "size", "shared_cpu_list", "coherency_line_size",
                        "number_of_sets", "ways_of_associativity"
                    )}
                    for cache in numbered(cpu / "cache", "index")
                ],
            }
            for cpu in cpus
        ],
        "nodes": [
            {
                "id": int(node.name[4:]),
                "cpus": read(node / "cpulist"),
                "distance": read(node / "distance"),
                "memory_bytes": mem_total(node / "meminfo"),
            }
            for node in numbered(SYS / "node", "node")
        ],
        "memory_bytes": mem_total(PROC / "meminfo"),
        "allocation": allocation(),
    }


def l3_groups(cpus, node_cpus):
    # Use a logical sharing group only when every member reports the same complete mask.
    # Keep conflicting masks and cache facts in the capture.
    reports = {cpu: [] for cpu in cpus}
    for cpu, record in cpus.items():
        for cache in record["caches"]:
            if cache["level"] != "3" or cache["type"] != "Unified":
                continue
            mask = ranges(cache["shared_cpu_list"])
            if mask is None:
                continue
            group = frozenset(members(mask, cpus))
            complete = len(group) == sum(hi - lo + 1 for lo, hi in mask)
            reports[cpu].append((group, complete, identity(cache["id"])))
    groups = {}
    for cpu, report in reports.items():
        if len(report) != 1:
            continue
        group, complete, cache_id = report[0]
        if not complete or cpu not in group or cpu != min(group):
            continue
        if any(reports[other] != report for other in group):
            continue
        if any(m and m & group for other, entries in reports.items() if other not in group
               for m, _, _ in entries):
            continue
        sockets = {cpus[other]["socket"] for other in group}
        if len(sockets) != 1 or None in sockets:
            continue
        if node_cpus and sum(group <= node for node in node_cpus.values()) != 1:
            continue
        if any(group & node and not group <= node for node in node_cpus.values()):
            continue
        groups[group] = cache_id
    id_counts = Counter(groups.values())
    return {
        (f"l3_{cache_id}" if cache_id is not None and id_counts[cache_id] == 1
         else f"l3_cpus_{min(group)}"): sorted(group)
        for group, cache_id in groups.items()
    }


def cache_instances(cpus, cpu_paths, active):
    """A cache is one complete, reciprocal sysfs sharing mask at a level and type."""
    # Linux ABI testing/sysfs-devices-system-cpu, cpuX/cache/indexY.
    reports = {}
    for cpu, record in cpus.items():
        for cache in record["caches"]:
            level = identity(cache.get("level"))
            kind = cache.get("type")
            if not level or level > 255 or kind not in ("Instruction", "Data", "Unified"):
                continue
            bounds = ranges(cache.get("shared_cpu_list")) or ()
            group = frozenset(members(bounds, cpus))
            complete = len(group) == sum(hi - lo + 1 for lo, hi in bounds)
            by_cpu = reports.setdefault((level, kind.lower()), {})
            by_cpu.setdefault(cpu, []).append((group, complete, identity(cache.get("id")), cache))

    def geometry(report):
        # Linux sysfs reports integral KiB as e.g. "32768K". A zero value or
        # an unrecognized unit does not supply a usable cache dimension.
        size = re.fullmatch(r"([0-9]+)K", report.get("size") or "")
        return {
            "capacity_bytes": int(size[1]) * 1024 if size else None,
            "line_bytes": identity(report.get("coherency_line_size")),
            "sets": identity(report.get("number_of_sets")),
            "ways": identity(report.get("ways_of_associativity")),
        }

    caches = []
    for (level, kind), by_cpu in sorted(reports.items()):
        # Each participant must name this exact group. Reject an overlapping
        # claim even if the extra reporter did not include itself in its mask.
        claims = Counter(member for entries in by_cpu.values()
                         for group, *_ in entries for member in group)
        for cpu, entries in sorted(by_cpu.items()):
            if len(entries) != 1:
                continue
            group, complete, cache_id, _ = entries[0]
            if not complete or cpu not in group or cpu != min(group) or not group <= active:
                continue
            if any(claims[c] != len(group) or len(by_cpu.get(c, [])) != 1
                   or by_cpu[c][0][:3] != (group, True, cache_id) for c in group):
                continue
            dimensions = [geometry(by_cpu[c][0][3]) for c in group]
            item = {"id": f"l{level}_{kind}_cpu_{cpu}", "level": level, "kind": kind,
                    "cpu": [cpu_paths[c] for c in sorted(group)]}
            for key, value in dimensions[0].items():
                if value and value < 2**64 and all(d[key] == value for d in dimensions):
                    item[key] = value
            caches.append(item)
    return caches


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")


def emit(capture, output, sources):
    if capture.get("format") != CAPTURE_FORMAT:
        raise ValueError(f"expected a {CAPTURE_FORMAT} capture")
    cpus = {cpu["cpu"]: cpu for cpu in capture["cpus"]}
    nodes = {node["id"]: node for node in capture["nodes"]}
    if not cpus or len(cpus) != len(capture["cpus"]) or len(nodes) != len(capture["nodes"]):
        raise ValueError("the capture requires distinct CPU/node identities and at least one CPU")
    if any(type(item) is not int or item < 0 for item in (*cpus, *nodes)):
        raise ValueError("CPU and node identities must be nonnegative integers")
    cpus = dict(sorted(cpus.items()))
    nodes = dict(sorted(nodes.items()))
    node_masks = {
        node: ranges(record["cpus"])
        for node, record in nodes.items() if record["cpus"] is not None
    }
    node_cpus = {node: members(mask, cpus) for node, mask in node_masks.items()}
    evidence = {
        "title": "Linux CPU, cache, NUMA and memory observation",
        "reference": "host.json",
        "revision": capture["time"],
    }
    parts = []
    lines = []
    body = []

    def part(name, kind, **facts):
        part_id = f"observed.linux.{name}.v1"
        parts.append({"id": part_id, "revision": "1", "kind": kind, "source": evidence, **facts})
        return f'rt_spec="{part_id}"'

    lines.append(f'(* blackbox, {part("thread", "cpu")} *) module os_thread; endmodule')
    cpu_paths = {cpu: [f"cpu_{cpu}"] for cpu in cpus}
    for name, group in l3_groups(cpus, node_cpus).items():
        lines.append(f"module group_{name};")
        for cpu in group:
            lines.append(f"  os_thread cpu_{cpu}();")
            cpu_paths[cpu].insert(0, name)
        lines.append("endmodule")
        body.append(f"group_{name} {name}();")
    body.extend(f"os_thread cpu_{cpu}();" for cpu, path in cpu_paths.items() if len(path) == 1)

    memory = {
        node: record["memory_bytes"] for node, record in nodes.items() if record["memory_bytes"]
    }
    if not memory:
        memory = {None: capture["memory_bytes"]}
    memory_names = {}
    for node, size in memory.items():
        name = "memory" if node is None else f"memory_{node}"
        memory_names[node] = name
        value = {"literal": size} if size else {"unknown": "Linux MemTotal was unavailable"}
        attr = part(name, "memory", facts={"capacity": {"value": value, "unit": "bytes"}})
        lines.append(f"(* blackbox, {attr} *) module os_{name}; endmodule")
        body.append(f"os_{name} {name}();")

    domains = []
    active = set()
    assignment = Counter(cpu for group in node_cpus.values() for cpu in group)
    for node, group in node_cpus.items():
        packages = {cpus[cpu]["socket"] for cpu in group}
        complete = len(group) == sum(hi - lo + 1 for lo, hi in node_masks[node])
        if (not complete or len(packages) != 1 or None in packages
                or any(assignment[cpu] != 1 for cpu in group)):
            continue
        socket = f"package_{next(iter(packages))}"
        active.update(group)
        domains.append({
            "id": f"node_{node}",
            "socket_id": socket,
            "cpu": [{"path": cpu_paths[cpu]} for cpu in sorted(group)],
            "memory": [{"path": [memory_names[node]]}] if node in memory_names else [],
        })
    numa = {"numa": {
        "sockets": [{"id": socket} for socket in sorted({d["socket_id"] for d in domains})],
        "domains": domains,
    }} if domains else {}
    if domains:
        caches = cache_instances(cpus, cpu_paths, active)
        if caches:
            numa["numa"]["caches"] = caches
    lines.extend([f'(* {part("host", "computer", **numa)} *) module observed_host;'])
    lines.extend(f"  {statement}" for statement in body)
    lines += ["endmodule", "module design; observed_host host(); endmodule"]

    def component(path):
        return {"kind": "internal_component", "owner_path": "host", "component_id": path}

    observed = capture["allocation"]
    cgroup = observed.get("cgroup_v2") or {}
    local_nodes = eligible_members(nodes, observed.get("mems_allowed"), cgroup.get("cpuset.mems.effective"))
    default_memory = next((name for node, name in memory_names.items() if node in local_nodes), None)
    host_role = {"kind": "device", "path": "host"}

    def profile(worker, memory_name):
        roles = {"worker": worker}
        if memory_name is not None:
            roles["memory"] = component(memory_name)
        return {"machine": "host.graph/model.sqlite", "roles": roles}

    profiles = {"host": profile(host_role, default_memory)}
    profiles.update({f"node_{node}": profile(host_role, name)
                     for node, name in memory_names.items() if node is not None})
    local_memory = {memory_names[node] for node in local_nodes if node in memory_names}
    cpu_memory = {
        tuple(member["path"]): memory_member["path"][0]
        for domain in domains for memory_member in domain["memory"]
        if memory_member["path"][0] in local_memory
        for member in domain["cpu"]
    }
    eligible = eligible_members(cpus, observed.get("cpus_allowed"), cgroup.get("cpuset.cpus.effective"))
    for cpu in sorted(eligible):
        path = cpu_paths[cpu]
        profiles[f"cpu_{cpu}"] = profile(
            component("/".join(path)), cpu_memory.get(tuple(path))
        )

    output.mkdir(parents=True, exist_ok=True)
    design = output / "design"
    design.mkdir()
    write_json(design / "host.json", capture)
    (design / "design.v").write_text("\n".join(lines) + "\n", encoding="utf-8")
    write_json(design / "design.json", {
        "format": "computwin.design.v1", "top": "design",
        "sources": ["design.v"], "specifications": ["specifications.json"],
    })
    write_json(design / "specifications.json", {
        "format": "computwin.specifications.v1", "components": parts,
    })
    bindings = []
    for source, source_bytes in sources.items():
        source_copy = output / source
        source_copy.parent.mkdir(parents=True, exist_ok=True)
        source_copy.write_bytes(source_bytes)
        bindings.append({
            "id": "engine-source" if len(sources) == 1 else f"engine:{source.as_posix()}",
            "source": {"file": source.as_posix()},
            "intent": {"target_role": "worker", "memory_role": "memory", "objective": "latency"},
        })
    write_json(output / "memdev.json", {
        "version": 1, "default_profile": "host", "profiles": profiles,
        "bindings": bindings,
    })


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True, help="new workspace directory")
    parser.add_argument("--capture", type=Path, help="replay a previously emitted design/host.json")
    parser.add_argument("--source", type=Path, action="append",
                        help=f"checkout-relative Rust source under crates/<crate>/src; repeat for multiple files (default: {ENGINE_SOURCE})")
    args = parser.parse_args()
    repository = Path(__file__).resolve().parents[2]
    crates = repository / "crates"
    try:
        sources = {}
        for path in args.source or [Path(ENGINE_SOURCE)]:
            source = (repository / path).resolve()
            parts = source.relative_to(crates).parts if source.is_relative_to(crates) else ()
            if (path.is_absolute() or len(parts) < 3 or parts[1] != "src"
                    or source.suffix != ".rs" or not (crates / parts[0] / "Cargo.toml").is_file()):
                raise ValueError("--source must name a checkout-relative Rust file under crates/<crate>/src")
            sources[source.relative_to(repository)] = source.read_bytes()
        if args.output.exists() and any(args.output.iterdir()):
            raise ValueError("--output must be a new or empty directory")
        capture = json.loads(args.capture.read_text()) if args.capture else observe()
        emit(capture, args.output, sources)
    except (OSError, ValueError, KeyError, TypeError) as error:
        parser.error(str(error))
    print(args.output)


if __name__ == "__main__":
    main()
