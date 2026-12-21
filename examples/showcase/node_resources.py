"""Report inventory for selected physical owners using one pinned target session."""

import argparse
import json
import os
from collections import Counter

from computwin_topology.target import TargetError, TargetSession

FIELDS = ("component_kind", "core_count", "capacity_bytes",
          "configured_numa_socket_id", "configured_numa_domain_id")


def inventory(target, specs, owner):
    groups = {}
    totals = Counter()
    cursor = None
    while True:
        page = target.query(
            "list", kinds=["internal_component"], owner_path=owner, include_properties=True,
            properties=["specification_id", "specification_sha256", *FIELDS],
            page_size=50, **({"cursor": cursor} if cursor is not None else {}),
        )
        for item in page["items"]:
            entity = item["entity"]
            if entity["owner_path"] != owner:
                raise ValueError(f"unexpected owner for {item['label']}")
            facts = item["properties"]
            # Join by digest. A group in brief() can span multiple owners or machines.
            digest = facts["specification_sha256"].get("value")
            spec = specs.get(digest, {})
            # Evidence indices are local to a query row. Keep the instance IDs
            # for a fresh lookup and preserve distinct reasons for unknown facts.
            values = {
                field: {k: v for k, v in facts[field].items() if k != "evidence_index"}
                for field in FIELDS
            }
            spec_id = facts["specification_id"].get("value")
            key = (spec_id, digest, json.dumps(values, sort_keys=True))
            if key not in groups:
                groups[key] = {
                    "specification": spec_id,
                    "specification_sha256": digest,
                    "state": spec.get("state", "unknown"),
                    "source": (spec.get("definition") or {}).get("source"),
                    "per_component": values,
                    "instances": [],
                }
            totals[values["component_kind"].get("value") or "unknown"] += 1
            groups[key]["instances"].append(entity["component_id"])
        cursor = page["next_cursor"]
        if cursor is None:
            break
    if not groups:
        raise ValueError(f"no internal components returned for {owner!r}")
    for group in groups.values():
        group["count"] = len(group["instances"])
    return {"counts_by_kind": dict(totals), "groups": list(groups.values())}


def report(target, owners):
    brief = target.brief()
    specs = {}
    for group in brief["hardware_groups"]:
        spec = group.get("specification")
        if spec and spec.get("sha256"):
            specs[spec["sha256"]] = spec
    return {
        "snapshot": brief["snapshot"]["fingerprint"],
        "runtime": brief["runtime"],
        "owners": {owner: inventory(target, specs, owner) for owner in owners},
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("graph", help="model directory from computwin build")
    parser.add_argument("owners", nargs="+", help="exact device paths, e.g. frontier el_capitan")
    parser.add_argument("--executable", default=os.environ.get("COMPUTWIN_BINARY", "computwin"),
                        help="path to computwin (defaults to COMPUTWIN_BINARY or PATH)")
    args = parser.parse_args()
    try:
        with TargetSession(args.graph, executable=args.executable) as target:
            print(json.dumps(report(target, args.owners), indent=2))
    except (TargetError, ValueError, OSError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
