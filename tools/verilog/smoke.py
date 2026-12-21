#!/usr/bin/env python3
"""Exercise a relocated installed HDL product with no checkout or developer PATH."""
import argparse
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile


def verify(bundle):
    manifest=bundle/"SHA256SUMS"
    expected={}
    for line in manifest.read_text().splitlines():
        digest,relative=line.split("  ",1)
        path=bundle/relative
        if not path.resolve().is_relative_to(bundle.resolve()) or not path.is_file():
            raise RuntimeError(f"unsafe or missing installed file {relative}")
        expected[relative]=digest
    actual={p.relative_to(bundle).as_posix() for p in bundle.rglob("*") if p.is_file() and p!=manifest}
    if actual!=set(expected):
        raise RuntimeError("installed product inventory changed")
    for relative,digest in expected.items():
        if hashlib.sha256((bundle/relative).read_bytes()).hexdigest()!=digest:
            raise RuntimeError(f"installed product bytes changed: {relative}")


def model_identity(summary):
    """What two sealed term models of one design share: the tables' counts and the term structure.
    The seal, the evidence level and the tool version are not part of the model."""
    return {key: summary.get(key) for key in ("format", "instances", "terms", "inventory", "inventory_not_counted")}


def check_model(project, model, graph, run):
    """Independent installed-reader inventory, not the complete topology oracle. `model` is the
    `inspect` summary of the sealed term project, which counts every table without a flat view."""
    if model.get("format") != "computwin.model.v1":
        raise RuntimeError(f"{project}: unsupported model format: found {model.get('format')}, accepted computwin.model.v1")
    counts = model.get("inventory", {})
    inventory = {key: counts.get(key) for key in ("computes", "switches", "connections")}
    expected = {"computes": 8, "switches": 3, "connections": 16} if project == "minimal-leaf-spine" else {
        "computes": 8, "switches": 4, "connections": 24}
    if inventory != expected:
        raise RuntimeError(f"{project}: installed inventory {inventory} differs from {expected}")
    if project == "rack-to-chip":
        inventory.update(check_chip_inventory(project, chip_components(project, graph, run)))
    return inventory


def target_list(project, graph, run, **arguments):
    result = json.loads(run("target", "query", graph, "--operation", "list",
                            "--arguments", json.dumps(arguments), "--json"))
    items = result.get("items")
    if (result.get("status") != "ok" or not isinstance(items, list)
            or "next_cursor" not in result or result["next_cursor"] is not None
            or result.get("returned_count") != len(items)
            or result.get("total_count", len(items)) != len(items)):
        raise RuntimeError(f"{project}: incomplete installed target list for {arguments}")
    return items


def chip_components(project, graph, run):
    """Read scoped hardware properties through the installed sealed-model reader."""
    devices = target_list(project, graph, run, kinds=["device"], page_size=100)
    owners = [item["entity"]["path"] for item in devices]
    if len(owners) != 12 or len(set(owners)) != len(owners):
        raise RuntimeError(f"{project}: installed target did not list the 12 distinct devices")
    properties = ["component_kind", "capacity_bytes", "configured_numa_domain_id",
                  "configured_numa_socket_id"]
    for owner in owners:
        rows = target_list(project, graph, run, kinds=["internal_component"],
                           owner_path=owner, page_size=1000,
                           include_properties=True, properties=properties)
        ids = set()
        for row in rows:
            entity = row["entity"]
            if (entity["kind"] != "internal_component" or entity["owner_path"] != owner
                    or entity["component_id"] in ids):
                raise RuntimeError(f"{project}: unexpected or duplicate installed component {entity}")
            ids.add(entity["component_id"])
            yield owner, row["properties"]


def check_chip_inventory(project, components):
    counts = Counter()
    configured_memory_bytes = 0
    domains = {}
    for owner, properties in components:
        kind = properties["component_kind"]
        if kind["state"] != "known":
            raise RuntimeError(f"{project}: installed component of {owner} has unknown kind")
        kind = kind["value"]
        counts[kind] += 1
        capacity = properties["capacity_bytes"]
        if kind == "memory_module":
            if (capacity["state"] != "known" or capacity.get("unit") != "bytes"
                    or capacity.get("value") != str(8 * 1024**3)):
                raise RuntimeError(f"{project}: authored DIMM capacity was lost or changed")
            configured_memory_bytes += int(capacity["value"])
        if kind in ("memory_chip", "gpu_package") and capacity["state"] != "unknown":
            raise RuntimeError(f"{project}: unknown chip capacity became a fabricated value")
        domain = properties["configured_numa_domain_id"]
        socket = properties["configured_numa_socket_id"]
        if domain["state"] != socket["state"]:
            raise RuntimeError(f"{project}: incomplete configured NUMA membership in {owner}")
        if domain["state"] == "known":
            key = (owner, domain["value"])
            if domains.setdefault(key, socket["value"]) != socket["value"]:
                raise RuntimeError(f"{project}: configured NUMA domain {key} spans two sockets")
    expected_chips = {"cpu_package": 16, "die": 16, "core": 128, "memory_module": 64,
                      "memory_chip": 512, "gpu_package": 8, "pcie_switch": 16,
                      "nic_controller": 16, "storage_device": 16,
                      "storage_controller": 16, "network_asic": 4}
    for kind, count in expected_chips.items():
        if counts[kind] != count:
            raise RuntimeError(f"{project}: installed {kind} count {counts[kind]} differs from {count}")
    if len(domains) != 16:
        raise RuntimeError(f"{project}: installed NUMA domain count {len(domains)} differs from 16")
    return {"chips": dict(sorted(counts.items())), "numa_domains": len(domains),
            "configured_memory_bytes": configured_memory_bytes}


def authoring_journeys(installed, output, run):
    """Run both canonical installed entrypoints through a caller's evidence recorder."""
    journeys = {}
    for project in ("minimal-leaf-spine", "rack-to-chip"):
        source = installed / "share/computwin/examples/designs" / project / "design.v"
        if not source.is_file():
            raise RuntimeError(f"missing installed native project: {project}")
        graph = output / f"{project}.graph"
        validation = json.loads(run("validate", source, "--format", "json"))
        if not validation.get("passed"):
            raise RuntimeError(f"{project}: installed native validation did not pass")
        run("build", source, "-o", graph)
        model = json.loads(run("inspect", graph))
        journeys[project] = {"model": model, "graph": graph, "source": source,
                             "validation": validation, "inventory": check_model(project, model, graph, run)}
    return journeys


def inspect_without_authoring(installed, journeys, run):
    """Temporarily remove all authored inputs and tools, restoring even on failure."""
    with tempfile.TemporaryDirectory(prefix="computwin-unavailable-authoring-", dir=installed.parent) as temporary:
        hidden = Path(temporary)
        moved = []
        try:
            for relative, name in (("runtime/verilog", "tools"), ("share/computwin", "inputs")):
                original, destination = installed / relative, hidden / name
                shutil.move(original, destination)
                moved.append((destination, original))
            for project, journey in journeys.items():
                model = json.loads(run("inspect", journey["graph"]))
                if model != journey["model"]:
                    raise RuntimeError(f"{project}: inspection changed without authoring inputs/tools")
                if check_model(project, model, journey["graph"], run) != journey["inventory"]:
                    raise RuntimeError(f"{project}: hardware inventory changed without authoring inputs/tools")
        finally:
            for destination, original in reversed(moved):
                shutil.move(destination, original)


def smoke(bundle):
    with tempfile.TemporaryDirectory(prefix="computwin-verilog-installed-") as temporary:
        root=Path(temporary)
        installed=root/"relocated product"
        shutil.copytree(bundle,installed,symlinks=True)
        verify(installed)
        home=root/"home";home.mkdir()
        output=root/"output";output.mkdir()
        env={"PATH":"/usr/bin:/bin","HOME":str(home),"TMPDIR":str(root),"LANG":"en_US.UTF-8"}
        cli=installed/"bin/computwin"
        records=[]
        def run(*args):
            result=subprocess.run([str(cli),*map(str,args)],cwd=output,env=env,text=True,capture_output=True,timeout=120)
            records.append({"arguments":list(map(str,args)),"status":result.returncode,
                            "stdout_sha256":hashlib.sha256(result.stdout.encode()).hexdigest(),
                            "stderr":result.stderr})
            if result.returncode:
                raise RuntimeError(f"{args}: {result.stderr}\n{result.stdout}")
            return result.stdout
        journeys=authoring_journeys(installed,output,run)
        verify(installed)
        inspect_without_authoring(installed,journeys,run)
        verify(installed)
        return {"format":"computwin.installed-verilog-smoke.v1","relocated":True,
                "developer_environment":"cleared","native_connections":16,
                "projects":{name:{"inventory":journey["inventory"],"validation":journey["validation"]}
                            for name,journey in journeys.items()},
                "source_free_inspection":True,"checks":records}


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bundle",type=Path,required=True)
    args=parser.parse_args()
    print(json.dumps(smoke(args.bundle.resolve()),indent=2))
