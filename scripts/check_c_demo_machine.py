#!/usr/bin/env python3
"""Verify the C example's authored target with an explicit local CompuTwin CLI."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from c_toolchain import Commands, ROOT, file_digest, require, write_json


def stage_source(destination, source):
    shutil.copytree(source.parent, destination)
    library = destination / "lib"
    library.mkdir()
    shutil.copy2(ROOT / "libraries/devices/service_machines.v", library)
    manifest = destination / "design.json"
    design = json.loads(manifest.read_text())
    design["library_dirs"] = ["lib"]
    write_json(manifest, design)
    return destination / "design.v"


def model_facts(items, expected):
    devices, ports, components, component_ports, service = {}, {}, {}, {}, {}
    cables = 0
    for record in items:
        entity = record["entity"]
        kind = entity["kind"]
        properties = record["properties"]
        if kind == "device":
            path = entity["path"]
            require(path not in devices, f"duplicate device: {path}")
            node = properties["node_kind"]
            require(node["state"] == "known", f"unknown device kind: {path}")
            devices[path] = node["value"]
        elif kind == "fabric_port":
            require(entity["bank"] == "ports", "unexpected fabric port bank")
            ports.setdefault(entity["device_path"], []).append(entity["path"])
        elif kind == "internal_component":
            key = entity["owner_path"], entity["component_id"]
            require(key not in components, f"duplicate internal component: {key}")
            part = properties["component_kind"]
            require(part["state"] == "known", f"unknown internal component kind: {key}")
            components[key] = part["value"]
        elif kind == "internal_port":
            key = entity["owner_path"], entity["component_id"]
            component_ports.setdefault(key, []).append(entity["port"])
        elif kind == "service_resource":
            scope = entity["scope"]
            if scope["kind"] == "internal":
                key = scope["owner_path"], entity["id"]
                require(key not in service, f"duplicate service resource: {key}")
                rate = properties["capacity_bytes_per_second"]
                if rate["state"] == "known":
                    require(rate["unit"] == "bytes_per_second", f"unexpected service capacity unit: {key}")
                    service[key] = int(rate["value"])
                else:
                    require(rate["state"] == "unknown" and "value" not in rate,
                            f"unexpected service capacity state: {key}")
                    service[key] = None
            else:
                require(scope == {"kind": "fabric"}, "unexpected service resource scope")
        elif kind == "cable":
            cables += 1
        else:
            raise ValueError(f"unexpected target entity kind: {kind}")

    found = [{"path": path, "kind": kind, "ports": sorted(ports.get(path, []))}
             for path, kind in sorted(devices.items())]
    require(found == expected["devices"] and ports.keys() <= devices.keys(),
            "native device identities or ports differ from authored expectations")
    require(cables == expected["cable_count"], "native cable count differs")
    require(sorted({owner for owner, _ in components}) == expected["owners"],
            "native topology ownership differs")
    found = {(owner, part["id"]): (part["kind"], sorted(part["ports"]))
             for owner in expected["owners"] for part in expected["components"]}
    require({key: (kind, sorted(component_ports.get(key, [])))
             for key, kind in components.items()} == found and component_ports.keys() <= components.keys(),
            "native components or internal terminal identities differ")
    require(service == {(owner, id): capacity for owner in expected["owners"]
                        for id, capacity in (
                            ("memory_service", expected["memory_service_bytes_per_second"]),
                            ("nic_service", None),
                        )},
            "authored memory-service capacity or unknown NIC-service capacity differs")


def run(binary, output):
    example = ROOT / "examples/workloads/c-layout"
    source = ROOT / "examples/designs/c-layout-machine/design.v"
    expectations = json.loads((example / "machine.expectations.json").read_text())
    for name, expected_digest in expectations["source_sha256"].items():
        require(file_digest(ROOT / name) == expected_digest, f"authored machine fixture changed: {name}")
    expected = expectations["expected"]
    output.mkdir(parents=True, exist_ok=False)
    commands = Commands(output)
    scratch = Path(tempfile.mkdtemp(prefix="memdev-c-machine-", dir="/tmp")).resolve()
    staged = stage_source(scratch / "source", source)
    materialized = scratch / "machine.graph" / "model.sqlite"
    commands.run("build", [binary, "build", staged, "-o", materialized.parent])
    raw, _, _ = commands.run("validate-source", [binary, "validate", staged, "--format", "json"])
    source_validation = json.loads(raw)
    shutil.rmtree(staged.parent)

    offline = {"COMPUTWIN_YOSYS": "/bin/false"}
    raw, _, _ = commands.run("validate", [binary, "validate", materialized, "--format", "json"], env=offline)
    validation = json.loads(raw)
    require(validation.get("format") == "computwin.validate-json/v1",
            "native validate output is not computwin.validate-json/v1")
    require(validation["checks"] == source_validation["checks"], "saved validation differs from source")
    checks = validation["checks"]
    bridges = [check for check in checks if check["check_name"] == "graph.no_bridges"]
    require(len(bridges) == 1 and bridges[0]["severity"] == "info" and not bridges[0]["passed"]
            and bridges[0]["details"]["endpoint_attachment_cable_bridges"] == expected["cable_count"]
            and bridges[0]["details"]["fabric_cable_bridges"] == 0
            and bridges[0]["details"]["fabric_cable_bridges_losing_required_pairs"] == 0,
            "native single-homed attachment facts changed")
    require(all(check["passed"] for check in checks
                if check["severity"] not in ("warning", "warn") and check not in bridges),
            "native model checks did not all pass")
    warnings = [check for check in checks if check["severity"] in ("warning", "warn")]
    require(len(warnings) == 1 and warnings[0]["check_name"] == "verify.CableLengthFeasibility"
            and warnings[0]["details"]["assessed_cable_count"] == 0
            and warnings[0]["details"]["unassessed_cable_count"] == expected["cable_count"]
            and warnings[0]["details"]["unknown_geometry_cable_count"] == expected["cable_count"]
            and warnings[0]["details"]["under_reach_cable_count"] == 0,
            "native physical unknown diagnostics changed")
    require(validation["passed"] and not validation["finding_groups"]
            and validation["omitted_findings"] == 0, "native report failed or has grouped or omitted findings")
    authority = {"policy": "diagnostic_review", "evidence_level": "diagnostic_only", "policy_satisfied": True}
    require(validation["authority"] == source_validation["authority"] == authority,
            "unexpected native authority")

    raw, _, _ = commands.run("inspect", [binary, "inspect", materialized], env=offline)
    inspection = json.loads(raw)
    inventory = inspection["inventory"]
    require(inspection["format"] == "computwin.model.v1"
            and inspection["evidence_level"] == authority["evidence_level"]
            and inventory["computes"] == sum(item["kind"] == "compute" for item in expected["devices"])
            and inventory["switches"] == sum(item["kind"] == "switch" for item in expected["devices"])
            and inventory["cables"] == expected["cable_count"]
            and inventory["internal_topology.instances"] == len(expected["owners"]),
            "sealed model inventory differs")
    require(inspection["checks"] == checks, "inspect and validate disagree on saved checks")
    arguments = {"kinds": ["device", "fabric_port", "cable", "internal_component", "internal_port", "service_resource"],
                 "include_properties": True, "properties": ["node_kind", "component_kind", "capacity_bytes_per_second"]}
    raw, _, _ = commands.run("target", [binary, "target", "query", materialized, "--json",
                                      "--operation", "list", "--arguments", json.dumps(arguments)], env=offline)
    target = json.loads(raw)
    require(target["contract_version"] == 1 and target["status"] == "ok"
            and target["next_cursor"] is None and target["returned_count"] == target["total_count"] == len(target["items"])
            and target["authority"] == authority and target["source"]["kind"] == "system_model"
            and target["source"]["sha256"] == file_digest(materialized),
            "target did not return a complete view of the sealed model")
    model_facts(target["items"], expected)
    manifest = json.loads((example / "memdev.json").read_text())
    profile = manifest["profiles"][manifest["default_profile"]]
    roles = profile["roles"]
    require(profile["machine"] == "machine.graph/model.sqlite", "declared workload machine differs")
    require(roles["worker"] == expected["worker"] and roles["memory"] == expected["memory"], "declared roles differ")

    invalid = stage_source(scratch / "invalid", source)
    text = invalid.read_text()
    anchor = "rt_service_c_datacenter Lab();"
    require(text.count(anchor) == 1, "invalid-variant anchor changed")
    invalid.write_text(text.replace(anchor, anchor + " " + anchor))
    bad_out, bad_err, _ = commands.run("reject-duplicate-component",
        [binary, "build", invalid, "-o", scratch / "invalid.graph"], expected=None,
        env={"COMPUTWIN_FRONTEND": "native"})
    require("a cell with the same name was already created" in (bad_out + bad_err).lower(), "native invalid-input rejection differs")
    require(not (scratch / "invalid.graph").exists(), "duplicate authored cell published a model")
    for name, expected_digest in expectations["source_sha256"].items():
        require(file_digest(ROOT / name) == expected_digest, f"original machine changed during check: {name}")
    report = {
        "version": 1, "status": "passed", "source": {"uri": source.as_uri(), "sha256": file_digest(source)},
        "expectations_sha256": file_digest(example / "machine.expectations.json"),
        "manifest_sha256": file_digest(example / "memdev.json"), "binary": {"path": str(binary), "sha256": file_digest(binary)},
        "scratch": str(scratch), "materialized_sha256": file_digest(materialized),
        "seal_sha256": file_digest(materialized.parent / "trust/model.sqlite.json"),
        "model_id": inspection["model_id"], "roles": roles,
        "authority": validation["authority"], "checks": len(validation["checks"]), "warnings": warnings,
        "scope": "Native Verilog build and diagnostic validation of this synthetic target and declared entity identities. No MCP snapshot or measured placement.",
    }
    write_json(output / "report.json", report)
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--computwin", required=True, help="Explicit CompuTwin executable")
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    try:
        binary = shutil.which(args.computwin)
        require(binary is not None, "CompuTwin CLI unavailable; native model gate incomplete")
        if args.output is None:
            parent = Path("/tmp/computwin-c-demo-machine")
            parent.mkdir(parents=True, exist_ok=True)
            output = Path(tempfile.mkdtemp(prefix="check-", dir=parent)) / "run"
        else:
            output = args.output.absolute()
        report = run(Path(binary).resolve(), output)
        print(f"PASS: 3 devices, 2 cables, two owned CPU/memory/NIC topologies, declared worker/memory identities; {report['checks']} native checks, one explicit unknown-reach warning")
        print(f"Authority: diagnostic_only. Evidence: {output}; sealed model: {report['scratch']}")
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
        print(f"FAIL: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
