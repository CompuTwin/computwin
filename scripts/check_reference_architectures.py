#!/usr/bin/env python3
"""Audit current native reference models against independent configured populations."""
import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import sys

# These are configured example populations, not measured hardware facts. Historical
# project-plan JSON remains evidence and is deliberately not live configuration.
SCENARIOS = {
    "dual-epyc-9654-nps4": {"design": "numa", "compute_nodes": 1},
    "gb200-nvl72-single-rack": {"design": "nvl72-one-rack", "compute_nodes": 18,
        "compute_racks": 1, "gpus_per_node": 4, "nvswitch_trays": 9, "nic_groups": 4,
        "nic_capacity_bps": 800_000_000_000, "faces": 2},
    "datacenter-200mw": {"design": "datacenter", "compute_nodes": 1448,
        "compute_racks": 181, "gpus_per_node": 8, "nvswitch_trays": 181, "nic_groups": 2,
        "nic_capacity_bps": 400_000_000_000, "faces": 1},
}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def source_inputs(native, scenario):
    directory = native / "examples/designs" / SCENARIOS[scenario]["design"]
    manifest = json.loads((directory / "design.json").read_text())
    require(manifest["format"] == "computwin.design.v1", "unsupported native design manifest")
    paths = [directory / "design.json"]
    for key in ("sources", "specifications", "constraints"):
        paths.extend((directory / name).resolve() for name in manifest.get(key, []))
    # Library includes can be transitive; bind all shipped authoring dependencies.
    for home in (native / "libraries", native / "specifications"):
        paths.extend(path for path in home.rglob("*") if path.is_file() and "__pycache__" not in path.parts)
    return {str(path.resolve().relative_to(native.resolve())): digest(path) for path in sorted(set(paths))}


DATACENTER_BUDGET_SCOPE = "DC/HALL/compute_budget"
DATACENTER_RACK_POWER_MILLIWATTS = 1_100_000_000
DATACENTER_BUDGET_CAP_MILLIWATTS = 200_000_000_000


def datacenter_rack_paths(rack_count=181, row_width=24):
    return {f"{DATACENTER_BUDGET_SCOPE}/rows[{rack // row_width}]/row/computes[{rack % row_width}]/unit"
            for rack in range(rack_count)}


def audit_endpoint_power(budget, racks, *, scope, rate, cap, used):
    require(budget["scope"] == scope and budget["basis"] == "configured",
            "endpoint power scope or basis differs")
    members = budget["members"]
    require(len(members) == len(racks) and {member["cell"] for member in members} == set(racks)
            and all(member.get("count", 1) == 1 for member in members),
            "endpoint power membership differs from compute racks")
    require(all(member["power_milliwatts"] == rate for member in members),
            "authored rack power differs")
    total = sum(member["power_milliwatts"] for member in members)
    require(budget["effective_cap_milliwatts"] == cap, "authored endpoint power cap differs")
    require(budget["used_milliwatts"] == total == used <= cap, "endpoint power usage differs")
    return {"configured_endpoint_power_kw": total // 1_000_000,
            "configured_endpoint_power_limit_kw": cap // 1_000_000}


def audit_datacenter_power(model, racks):
    assessments = model["power_budgets"]["assessments"]
    require(len(assessments) == 1, "endpoint power assessment missing or duplicated")
    return audit_endpoint_power(
        assessments[0], racks, scope=DATACENTER_BUDGET_SCOPE,
        rate=DATACENTER_RACK_POWER_MILLIWATTS, cap=DATACENTER_BUDGET_CAP_MILLIWATTS,
        used=199_100_000_000,
    )


def audit_saved_datacenter_power(budget):
    # The independent authored population is seven rows of 24 and a final row of 13.
    require(all(member.get("count") == 1 for member in budget["members"]),
            "endpoint power membership requires individual rack rows")
    return audit_datacenter_power({"power_budgets": {"assessments": [budget]}}, datacenter_rack_paths())


def target_items(page):
    items = page["items"]
    require(page["status"] == "ok" and page["next_cursor"] is None
            and page.get("total_count", len(items)) == page["returned_count"] == len(items),
            "incomplete target response")
    return items


def modeled(properties):
    return {key: field["value"] for key, field in properties.items() if field["state"] == "known"}


def audit_numa_target(population, connections):
    """Check the configured NUMA membership through the saved-model target surface."""
    rows = target_items(population)
    relations = target_items(connections)
    require(all(page["coverage"]["internal_topology"] == "modeled" for page in (population, connections)),
            "NUMA topology coverage differs")

    host = {"kind": "device", "path": "host"}
    fabric = {"kind": "fabric_port", "device_path": "host", "bank": "ports", "path": "host/nic0"}
    internal = {"kind": "internal_port", "owner_path": "host", "component_id": "hardware/nic", "port": "fabric"}
    components = [row for row in rows if row["entity"]["kind"] == "internal_component"]
    others = [row for row in rows if row["entity"]["kind"] != "internal_component"]
    require(len(others) == 3 and all(sum(row["entity"] == entity for row in others) == 1
                                    for entity in (host, fabric, internal)), "NUMA owner, ports or services differ")

    expected = {f"hardware/{kind}_{suffix}": (kind, "domain_" + suffix, "socket_a" if suffix in "abcd" else "socket_b")
                for kind in ("cpu", "memory") for suffix in "abcdefgh"}
    expected["hardware/nic"] = ("nic", None, None)
    observed = {}
    for row in components:
        entity = row["entity"]
        require(entity["owner_path"] == "host", "NUMA owner differs")
        facts = modeled(row["properties"])
        membership = tuple(facts.pop(field, None) for field in
                           ("component_kind", "configured_numa_domain_id", "configured_numa_socket_id"))
        require(set(facts) <= {"specification_id", "specification_sha256"}
                and all(row["properties"][field]["state"] == "unknown"
                        for field in ("capacity_bytes", "capacity_bytes_per_second", "core_count")),
                "NUMA capacity or service facts differ")
        observed[entity["component_id"]] = membership
    require(len(components) == len(expected) and observed == expected, "NUMA CPU/memory/NIC membership differs")
    for row in others:
        props = row["properties"]
        if row["entity"] == host:
            require(modeled(props).get("node_kind") == "compute", "NUMA host is not a compute device")
        else:
            require(all(props[name]["state"] == "unknown" for name in ("capacity_bytes_per_second", "connector", "modes")),
                    "NUMA ports gained unknown link facts")
    require(connections["entity"] == host and len(relations) == 1, "NUMA relations differ")
    relation, = relations
    require(relation["kind"] == "fabric_binding" and relation["owner_path"] == "host"
            and relation["fabric_port"] == fabric and relation["internal"] == internal and not relation["resources"],
            "NUMA fabric binding differs")
    return {"sockets": 2, "domains": 8, "cpu_groups": 8, "memory_groups": 8, "unassigned_nics": 1}


def audit_nvl72_target(query):
    expected = SCENARIOS["gb200-nvl72-single-rack"]

    def list_kind(kind, **arguments):
        return target_items(query("list", {"kinds": [kind], "page_size": 300,
                                           "include_properties": True, **arguments}))

    def inspect(entity):
        response = query("inspect", {"entity": entity})
        require(response["status"] == "ok" and response["detail"]["entity"] == entity, "target entity differs")
        return response["detail"]

    devices = [(row["entity"], modeled(row["properties"])) for row in list_kind("device")]
    computes = [(entity, facts) for entity, facts in devices if facts["node_kind"] == "compute"]
    switches = [(entity, facts) for entity, facts in devices if facts["node_kind"] == "nv_switch"]
    require(len(computes) == len({entity["path"] for entity, _ in computes}) == expected["compute_nodes"],
            "compute population differs")
    racks = Counter(facts["rack_id"] for _, facts in computes)
    require(len(racks) == expected["compute_racks"]
            and set(racks.values()) == {expected["compute_nodes"] // expected["compute_racks"]},
            "compute rack population or membership differs")
    switch_paths = {entity["path"] for entity, _ in switches}
    require(len(switches) == len(switch_paths) == expected["nvswitch_trays"], "NVSwitch tray population differs")
    require(Counter(facts["rack_id"] for _, facts in switches)
            == Counter({rack: expected["nvswitch_trays"] // expected["compute_racks"] for rack in racks}),
            "NVSwitch rack ownership differs")
    require(set(racks) <= {row["entity"]["path"] for row in list_kind("rack")},
            "compute rack missing from rack inventory")

    gpus = Counter(row["entity"]["owner_path"] for row in list_kind("internal_component")
                   if modeled(row["properties"])["component_kind"] in {"gpu", "gpu_package"})
    require(gpus == Counter({entity["path"]: expected["gpus_per_node"] for entity, _ in computes}),
            "explicit GPU membership differs")
    links = set()
    domain_members = {f"domain:plane{plane}": set() for plane in range(expected["nic_groups"])}
    for entity, facts in computes:
        path = entity["path"]
        require(facts["configured_gpu_count"] == expected["gpus_per_node"], "configured GPU population differs")
        specification = json.loads(modeled(inspect(entity)["properties"])["specification"])
        partitions = specification["port_capacity_partitions"]
        require(len(partitions) == expected["nic_groups"], "NIC population differs")
        wanted = set()
        for plane, partition in enumerate(partitions):
            terminals = {f"nic{plane * expected['faces'] + face}" for face in range(expected["faces"])}
            slices = partition["slices"]
            require(partition["capacity_bps"] == expected["nic_capacity_bps"] and len(slices) == len(terminals)
                    and {piece["terminal"] for piece in slices} == terminals
                    and all(piece["capacity_bps"] == expected["nic_capacity_bps"] // expected["faces"]
                            for piece in slices), "NIC capacity partition differs")
            ports = {f"{path}/{terminal}" for terminal in terminals}
            domain_members[f"domain:plane{plane}"].update(ports)
            wanted.update(ports)
        ports = [row for row in list_kind("fabric_port", owner_path=path) if row["entity"]["bank"] == "ports"]
        require(len(ports) == len(wanted) and {row["entity"]["path"] for row in ports} == wanted
                and all(modeled(row["properties"])["connector"] == "Mpo8" for row in ports),
                "exact compute port identities or connectors differ")
        relations = target_items(query("connections", {"entity": entity, "direction": "both",
                                                       "include_internal_ports": True, "page_size": 300}))
        for row in relations:
            if row["kind"] != "logical_internal_link":
                continue
            ends = {row["from"]["device_path"], row["to"]["device_path"]}
            require(row["mode"]["protocol"] == "nvlink" and path in ends and len(ends & switch_paths) == 1
                    and row["id"] not in links, "NVLink incidence differs")
            links.add(row["id"])
    require(len(links) == 1296, "NVLink incidence differs")
    domains = [row["entity"] for row in list_kind("reachability_domain")]
    require(len(domains) == len(domain_members) and {entity["name"] for entity in domains} == domain_members.keys(),
            "fabric plane population differs")
    for entity in domains:
        members = inspect(entity)["members"]
        wanted = domain_members[entity["name"]]
        require(len(members) == len(wanted) and set(members) == wanted, "fabric plane terminal membership differs")
    return {"compute_racks": len(racks), "compute_nodes": len(computes), "nvswitch_trays": len(switches),
            "modeled_gpus": sum(gpus.values()), "nic_groups": len(computes) * expected["nic_groups"],
            "authority": "configured native model; no hardware observation or facility power claim"}


def target_pages(query, operation, arguments, page_size):
    """Walk a complete target collection, checking progress and the declared total."""
    cursor = None
    seen = set()
    total = None
    returned = 0
    while True:
        supplied = {**arguments, "page_size": page_size}
        if cursor is not None:
            supplied["cursor"] = cursor
        page = query(operation, supplied)
        items = page["items"]
        require(page["status"] == "ok" and page["returned_count"] == len(items), "incomplete target page")
        if "total_count" in page and page["total_count"] is not None:
            require(total is None or total == page["total_count"], "target count changed during paging")
            total = page["total_count"]
        yield from items
        returned += len(items)
        require(total is None or returned <= total, "target pages exceed the declared total")
        cursor = page["next_cursor"]
        if cursor is None:
            require(total is None or returned == total, "target pages do not cover the declared total")
            return
        require(bool(items) and cursor not in seen, "target cursor did not advance")
        seen.add(cursor)


def audit_datacenter_target(query, racks=None, page_size=256):
    expected = SCENARIOS["datacenter-200mw"]
    if racks is None:
        racks = datacenter_rack_paths()
        require(len(racks) == expected["compute_racks"], "independent rack population differs")
        require(len(racks) * 8 == expected["compute_nodes"], "independent compute population differs")
    owners = {f"{rack}/computers[{node}]/unit": rack for rack in racks for node in range(8)}
    switches = {f"{rack}/switching": rack for rack in racks}

    def entities(kind, properties=(), **scope):
        return target_pages(query, "list", {
            "kinds": [kind], "include_properties": bool(properties),
            **({"properties": list(properties)} if properties else {}), **scope,
        }, page_size)

    def inspect(entity):
        reply = query("inspect", {"entity": entity})
        require(reply["status"] == "ok" and reply["detail"]["entity"] == entity, "target entity differs")
        return reply["detail"]

    observed_owners, observed_switches, specifications = {}, {}, {}
    for row in entities("device", ("node_kind", "rack_id", "configured_gpu_count", "specification_id", "specification_sha256")):
        entity = row["entity"]
        path = entity["path"]
        facts = modeled(row["properties"])
        if facts["node_kind"] == "compute":
            require(path not in observed_owners, "duplicate compute path")
            observed_owners[path] = facts["rack_id"]
            require(facts["configured_gpu_count"] == expected["gpus_per_node"], "configured GPU population differs")
            key = facts["specification_id"], facts["specification_sha256"]
            specifications.setdefault(key, entity)
        elif facts["node_kind"] == "nv_switch":
            require(path not in observed_switches, "duplicate NVSwitch path")
            observed_switches[path] = facts["rack_id"]
    require(observed_owners == owners, "exact compute population or rack ownership differs")
    require(observed_switches == switches, "exact NVSwitch population or rack ownership differs")

    rack_inventory = Counter(row["entity"]["path"] for row in entities("rack", hierarchy_scope="DC/HALL"))
    require(all(rack_inventory[rack] == 1 for rack in racks), "compute rack missing or duplicated in rack inventory")

    for (identifier, identity), entity in specifications.items():
        facts = modeled(inspect(entity)["properties"])
        require(facts["specification_id"] == identifier and facts["specification_sha256"] == identity,
                "compute specification changed between list and inspect")
        text = facts["specification"]
        require(identity == "sha256:" + hashlib.sha256(text.encode()).hexdigest(), "compute specification digest differs")
        specification = json.loads(text)
        require(specification["id"] == identifier, "compute specification identity differs")
        partitions = specification["port_capacity_partitions"]
        require(len(partitions) == expected["nic_groups"], "NIC population differs")
        for index, partition in enumerate(partitions):
            slices = partition["slices"]
            require(partition["capacity_bps"] == expected["nic_capacity_bps"] and len(slices) == 1
                    and slices[0]["terminal"] == f"nic{index}" and slices[0]["capacity_bps"] == expected["nic_capacity_bps"],
                    "NIC capacity partition differs")

    patches = {}
    domain_members = {f"domain:plane{index}": set() for index in range(expected["nic_groups"])}
    for path in sorted(owners):
        wanted = {f"{path}/nic{index}" for index in range(expected["nic_groups"])}
        observed = set()
        for row in entities("fabric_port", ("connector",), owner_path=path):
            entity = row["entity"]
            require(entity["device_path"] == path, "foreign port in compute owner's page")
            if entity["bank"] == "ports":
                port = entity["path"]
                require(port not in observed and modeled(row["properties"]).get("connector") == "Mpo8",
                        "compute port connector differs or is duplicated")
                observed.add(port)
        require(observed == wanted, "exact compute port identities differ")
        attached = set()
        for relation in target_pages(query, "connections", {
            "entity": {"kind": "device", "path": path}, "direction": "both",
        }, page_size):
            if relation["kind"] != "physical_cable":
                continue
            for end in ("connector_a", "connector_b"):
                identity = relation[end].get("port")
                if identity is None or identity.get("device_path") != path:
                    continue
                port = identity["path"]
                require(identity["kind"] == "fabric_port" and identity["bank"] == "ports"
                        and port in wanted and port not in attached,
                        "physical compute port attachment differs or is duplicated")
                attached.add(port)
                patches.setdefault(relation["id"], set()).add(end)
        require(attached == wanted, "physical compute port attachment missing")
        for index in range(expected["nic_groups"]):
            domain_members[f"domain:plane{index}"].add(f"{path}/nic{index}")

    inspected_cables = set()
    for row in entities("cable", ("connector_a", "connector_b")):
        cable = row["entity"]["id"]
        if cable in patches:
            require(cable not in inspected_cables
                    and all(modeled(row["properties"]).get(end) == "Mpo8" for end in patches[cable]),
                    "physical compute port connector differs or is duplicated")
            inspected_cables.add(cable)
    require(inspected_cables == patches.keys(), "physical compute connector missing")

    domains = [row["entity"] for row in entities("reachability_domain")]
    require(len(domains) == len(domain_members) and {entity["name"] for entity in domains} == domain_members.keys(),
            "fabric plane population differs")
    for entity in domains:
        detail = inspect(entity)
        members = detail["members"]
        wanted = domain_members[entity["name"]]
        require(modeled(detail["properties"]).get("member_count") == len(members)
                and len(members) == len(wanted) and set(members) == wanted, "fabric plane terminal membership differs")
    return {"compute_racks": len(racks), "compute_nodes": len(owners), "nvswitch_trays": len(switches),
            "modeled_gpus": len(owners) * expected["gpus_per_node"], "nic_groups": len(owners) * expected["nic_groups"],
            "authority": "configured native model; no hardware observation or facility power claim"}


def audit_model(scenario, model):
    expected = SCENARIOS[scenario]
    require(model["format"] == "computwin.system-model.v1", "unsupported system model")
    fabric = model["fabric"]
    computes = fabric["computes"]
    paths = {item["path"] for item in computes}
    require(len(computes) == len(paths) == expected["compute_nodes"], "compute population differs")
    instances = {item["owner_path"]: item["topology"] for item in fabric["internal_topology"]["instances"]}
    if scenario == "dual-epyc-9654-nps4":
        require(paths == {"host"} and set(instances) == {"host"}, "NUMA owner differs")
        topology = instances["host"]
        configured = {"sockets": ["socket_a", "socket_b"], "domains": [
            {"id": f"domain_{suffix}", "socket_id": "socket_a" if suffix in "abcd" else "socket_b",
             "cpu_components": [f"hardware/cpu_{suffix}"], "memory_components": [f"hardware/memory_{suffix}"]}
            for suffix in "abcdefgh"]}
        require(topology["configured_numa"] == configured, "NUMA membership differs")
        wanted = {f"hardware/{kind}_{suffix}": kind for suffix in "abcdefgh" for kind in ("cpu", "memory")}
        wanted["hardware/nic"] = "nic"
        components = topology["components"]
        require(len(components) == 17 and {c["id"]: c["kind"] for c in components} == wanted,
                "NUMA CPU/memory/NIC population differs")
        require(not topology["links"] and not topology["resources"], "NUMA physical facts were invented")
        require(all(set(c) <= {"id", "kind", "ports", "port_modes", "specification_id"} and
                    all(not modes for modes in c.get("port_modes", {}).values()) for c in components),
                "NUMA gained unknown capacity or service facts")
        return {"sockets": 2, "domains": 8, "cpu_groups": 8, "memory_groups": 8, "unassigned_nics": 1}
    placements = fabric["device_rack_placements"]
    racks = Counter(placements[path]["rack_path"] for path in paths)
    require(len(racks) == expected["compute_racks"], "compute rack population differs")
    require(set(racks.values()) == {expected["compute_nodes"] // expected["compute_racks"]}, "rack membership differs")
    switches = {path for path, kind in fabric["auxiliary_switch_kinds"].items() if kind == "nv_switch"}
    require(len(switches) == expected["nvswitch_trays"], "NVSwitch tray population differs")
    require(Counter(placements[path]["rack_path"] for path in switches) ==
            Counter({rack: expected["nvswitch_trays"] // expected["compute_racks"] for rack in racks}),
            "NVSwitch rack ownership differs")
    require(set(racks) <= {rack["id"] for rack in fabric["racks"]}, "compute rack missing from rack inventory")
    facts = fabric["device_hardware_facts"]
    connector_ports = {}
    for connector in fabric["connectors"]:
        connector_ports.setdefault(connector.get("bind_port"), []).append(connector)
    expected_domains = {f"domain:plane{plane}": set() for plane in range(expected["nic_groups"])}
    for compute in computes:
        hardware = facts[compute["path"]]
        require(hardware["configured_gpu_count"] == expected["gpus_per_node"], "configured GPU population differs")
        partitions = hardware["port_capacity_partitions"]
        require(len(partitions) == expected["nic_groups"], "NIC population differs")
        require(all(part["capacity_bps"] == expected["nic_capacity_bps"] and len(part["slices"]) == expected["faces"]
                    for part in partitions), "NIC capacity partition differs")
        require(compute["num_nics"] == expected["nic_groups"] * expected["faces"], "connector port count differs")
        expected_ports = {f"{compute['path']}/nic{index}" for index in range(expected["nic_groups"] * expected["faces"])}
        require(len(compute["ports"]) == len(expected_ports) and {port["path"] for port in compute["ports"]} == expected_ports,
                "exact compute port identities differ")
        partition_ports = [piece["terminal"] for part in partitions for piece in part["slices"]]
        require(len(partition_ports) == len(expected_ports) and set(partition_ports) == expected_ports,
                "capacity slices do not cover exact compute ports")
        for plane, part in enumerate(partitions):
            ports = {f"{compute['path']}/nic{plane * expected['faces'] + face}" for face in range(expected["faces"])}
            require({piece["terminal"] for piece in part["slices"]} == ports,
                    "capacity partition groups differ")
            require(all(piece["capacity_bps"] == expected["nic_capacity_bps"] // expected["faces"] for piece in part["slices"]),
                    "capacity slice rate differs")
            expected_domains[f"domain:plane{plane}"].update(ports)
        require(all(len(connector_ports.get(port, [])) == 1 and connector_ports[port][0]["connector_type"] == "Mpo8"
                    for port in expected_ports), "compute connector type or membership differs")
    domains = fabric["required_reachability_domains"]
    require(set(domains) == set(expected_domains) and all(len(domains[key]) == len(wanted) and set(domains[key]) == wanted
            for key, wanted in expected_domains.items()), "fabric plane terminal membership differs")
    if scenario == "gb200-nvl72-single-rack":
        require(all(sum(c["kind"] in {"gpu", "gpu_package"} for c in instances[path]["components"]) == 4
                    for path in paths), "explicit GPU membership differs")
        require(len(fabric["internal_topology"]["logical_links"]) == 1296, "NVLink incidence differs")
    else:
        audit_datacenter_power(model, racks)
    return {"compute_racks": len(racks), "compute_nodes": len(paths), "nvswitch_trays": len(switches),
            "modeled_gpus": len(paths) * expected["gpus_per_node"],
            "nic_groups": len(paths) * expected["nic_groups"],
            "authority": "configured native model; no hardware observation or facility power claim"}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--native-root", type=Path, required=True)
    parser.add_argument("--scenario", choices=SCENARIOS, default="gb200-nvl72-single-rack")
    parser.add_argument("--system-model", type=Path)
    args = parser.parse_args()
    try:
        result = {"source_sha256": source_inputs(args.native_root.resolve(), args.scenario)}
        if args.system_model:
            result["population"] = audit_model(args.scenario, json.loads(args.system_model.read_text()))
        print(json.dumps(result, indent=2))
        return 0
    except (OSError, ValueError, KeyError, TypeError) as error:
        print(f"FAIL: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
