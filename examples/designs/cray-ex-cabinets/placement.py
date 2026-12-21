"""Find the fewest modeled chassis that could hold a job in one cabinet."""

import argparse
import json
import os

from computwin_topology.target import TargetError, TargetSession

COMPUTE = {f"hpc.{name}.node.v1" for name in ("alps", "aurora", "elcapitan", "frontier")}
RABBIT = "ex.rabbit.v1"


def cabinet(target, rack):
    groups = {}
    cursor = None
    while True:
        page = target.query(
            "list", kinds=["device"], hierarchy_scope=rack, include_properties=True,
            properties=["hierarchy_ancestry", "specification_id"], page_size=50,
            **({"cursor": cursor} if cursor is not None else {}),
        )
        for device in page["items"]:
            path = device["entity"]["path"]
            props = device["properties"]
            ancestry = props["hierarchy_ancestry"].get("value", [])
            owners = {a["kind"]: a["path"] for a in ancestry}
            if owners.get("rack") != rack or "tray" not in owners:
                raise ValueError(f"missing rack or chassis evidence for {path}")
            group = groups.setdefault(owners["tray"], {"nodes": [], "storage": []})
            spec = props["specification_id"].get("value")
            if spec in COMPUTE:
                group["nodes"].append(path)
            elif spec == RABBIT:
                group["storage"].append(path)
            else:
                raise ValueError(f"unexpected device {path} with specification {spec!r}")
        cursor = page["next_cursor"]
        if cursor is None:
            return groups


def placement(target, rack, count):
    if count < 1:
        raise ValueError("request at least one compute node")
    groups = cabinet(target, rack)
    available = sum(len(g["nodes"]) for g in groups.values())
    if count > available:
        raise ValueError(f"{rack} has only {available} modeled compute nodes")

    # With identical node requirements and no reservations, the largest k
    # chassis have as much capacity as any k. Break ties by model identity.
    remaining = count
    selected = []
    for key in sorted(groups, key=lambda k: (-len(groups[k]["nodes"]), k)):
        group = groups[key]
        nodes = sorted(group["nodes"])[:remaining]
        if nodes:
            selected.append({"chassis": key, "nodes": nodes, "storage": sorted(group["storage"])})
            remaining -= len(nodes)
        if not remaining:
            break
    brief = target.brief()
    return {
        "snapshot": brief["snapshot"]["fingerprint"],
        "runtime": brief["runtime"],
        "rack": rack,
        "installed_compute_nodes": available,
        "requested_compute_nodes": count,
        "minimum_chassis": len(selected),
        "candidate": selected,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("graph", help="model directory from computwin build")
    parser.add_argument("rack", help="exact path from a rack listing")
    parser.add_argument("nodes", type=int, help="number of whole compute nodes")
    parser.add_argument("--executable", default=os.environ.get("COMPUTWIN_BINARY", "computwin"))
    args = parser.parse_args()
    try:
        with TargetSession(args.graph, executable=args.executable) as target:
            print(json.dumps(placement(target, args.rack, args.nodes), indent=2))
    except (OSError, ValueError, TargetError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
