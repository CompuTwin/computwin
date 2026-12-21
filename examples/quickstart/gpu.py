"""Examples for logical NVLink grouping and per-rank memory. No scheduler calls."""

import json
from collections import Counter

from model import EXAMPLES, known, require


def rack(model, path):
    """Join logical links to the packages at each end via their fabric bindings."""
    specs = ("specification_id",)
    trays = model.items("device", hierarchy_scope=path)
    bindings, links = {}, {}
    gpus, switches = set(), set()
    for tray in trays:
        entity = tray["entity"]
        owner = entity["path"]
        require(owner.startswith(path + "/"), "Unexpected device outside rack")
        for part in model.items("internal_component", specs, owner_path=owner):
            identity = known(part, "specification_id")
            key = (owner, part["entity"]["component_id"])
            if identity == "nvidia.gb200.gpu.v1":
                gpus.add(key)
            elif identity == "nvidia.gb200.nvswitch.v1":
                switches.add(key)
        for edge in model.connections(entity):
            if edge["kind"] == "fabric_binding":
                ref = edge["internal"]
                port = edge["fabric_port"]["path"]
                require(port not in bindings, "Ambiguous port binding")
                bindings[port] = (ref["owner_path"], ref["component_id"])
            elif (
                edge["kind"] == "logical_internal_link"
                and edge["mode"]["protocol"] == "nvlink"
            ):
                require(edge["owner_path"] == path, "NVLink leaves selected domain")
                pair = edge["from"]["path"], edge["to"]["path"]
                require(
                    links.setdefault(edge["id"], pair) == pair,
                    "Inconsistent link endpoints",
                )

    require(len(gpus) == 72 and len(switches) == 18, "Expected a complete NVL72 domain")
    connected = set()
    for a, b in links.values():
        x, y = bindings[a], bindings[b]
        connected.add((y, x) if x in switches else (x, y))
    require(
        connected == {(g, s) for g in gpus for s in switches},
        "Incomplete NVLink domain",
    )
    return {
        "gpus": len(gpus),
        "switch_asics": len(switches),
        "logical_pairs": len(connected),
        "devices": sorted(t["entity"]["path"] for t in trays),
    }


def place(free, offline, inventory):
    """Fit eight groups without crossing a physical domain or trusting oversubscription."""
    require(
        offline not in free and set(free) <= set(inventory), "Invalid available rack"
    )
    groups = []
    for name, slots in sorted(free.items()):
        require(
            type(slots) is int and 0 <= slots <= inventory[name], "Invalid free count"
        )
        for _ in range(min(slots // 8, 8 - len(groups))):
            start = 8 * len(groups)
            groups.append(
                {
                    "group": len(groups) + 1,
                    "rack": name,
                    "ranks": list(range(start, start + 8)),
                }
            )
    require(
        len(groups) == 8, f"Only {len(groups)} of 8 groups fit intact. No plan issued."
    )
    return groups


def outage(model, args):
    paths = {
        f"{i:02}": f"DC/HALL/rows[{args.row}]/row/racks[{i - 1}]/unit"
        for i in (3, 4, 5)
    }
    racks = {r["entity"]["path"] for r in model.items("rack")}
    require(set(paths.values()) <= racks, "Unknown rack in selected row")
    domains = {name: rack(model, path) for name, path in paths.items()}
    failure = model.fail("scope", paths["04"])
    devices = sorted(part["path"] for part in failure["failed_parts"])
    require(devices == domains["04"]["devices"], "Failure and inventory disagree")
    inventory = {name: profile["gpus"] for name, profile in domains.items()}
    excluded = len(failure["scopes"][0]["owners_by_kind"]["gpu"])
    require(excluded == inventory["04"], "Failed GPU count disagrees with inventory")
    free = {"03": args.free03, "05": args.free05}
    groups = place(free, "04", inventory)
    return {
        "offline": paths["04"],
        "excluded_gpus": excluded,
        "failed_trays": len(devices),
        "paths": paths,
        "scheduler_input": free,
        "groups_per_rack": Counter(g["rack"] for g in groups),
        "verified_logical_pairs": {k: v["logical_pairs"] for k, v in domains.items()},
        "groups": groups,
        "note": "Proposal only. No reservation or runtime device binding.",
    }


def training(model, args):
    paths = [f"DC/HALL/ROW_0/RACK_{i}" for i in range(2)]
    profiles = [rack(model, path) for path in paths]
    size = args.group_size
    available = [r["gpus"] for r in profiles]
    groups = [n // size for n in available]
    return {
        "rack_paths": paths,
        "packages": available,
        "group_size": size,
        "groups_per_rack": groups,
        "intact_groups": sum(groups),
        "unused": [n % size for n in available],
        "logical_pairs_per_rack": [p["logical_pairs"] for p in profiles],
        "note": "One tensor-parallel group per set of local GPUs. Other traffic can cross racks.",
    }


def inference(model, args):
    packages = [g for g in model.brief() if g["specification"]["id"] == "vr.rubin.v1"]
    (capacity,) = {g["facts"]["capacity_bytes"] for g in packages}
    require(capacity is not None, "No modeled GPU capacity")
    count = sum(g["count"] for g in packages)
    m = json.loads((EXAMPLES / "llm-topology/model-405b.json").read_text())
    # Same untied GQA decoder and KV-cache accounting as examples/workloads/llm.py.
    h, v, layers = m["hidden"], m["vocab"], m["layers"]
    kv_width = m["kv_heads"] * (h // m["heads"])
    replicated = v * h + 2 * layers * h + h
    sharded = v * h + layers * (2 * h * h + 2 * h * kv_width + 3 * h * m["ffn"])
    cache = (
        2
        * layers
        * kv_width
        * m["cache_bytes"]
        * args.tokens
        * m["concurrent_sequences"]
    )
    estimates = []
    for tp in (1, 2, 4, 8):
        weights = (replicated + sharded // tp) * m["weight_bytes"]
        per_gpu = (
            weights
            + cache // tp
            + m["inference_activation_bytes"]
            + m["workspace_bytes"]
        )
        estimates.append(
            {"tp": tp, "bytes_per_gpu": per_gpu, "estimated_fit": per_gpu <= capacity}
        )
    return {
        "packages": count,
        "capacity_bytes_per_package": capacity,
        "tokens": args.tokens,
        "concurrent_sequences": m["concurrent_sequences"],
        "estimates": estimates,
        "note": "Configured memory estimate. Check free memory and runtime overhead before launch.",
    }


def kernel(model, args):
    devices = [
        g
        for g in model.brief()
        if g["specification"]["id"] == "illustrative.gpu-capacity.gpu.v1"
    ]
    require(devices, "No configured GPUs")
    cfg = json.loads((EXAMPLES / "case_studies/gpu_memory_model.json").read_text())
    lanes, banks = cfg["warp_lanes"], cfg["shared_memory_banks"]
    require(
        cfg["bank_width_bytes"] == cfg["element_bytes"], "Expected one word per bank"
    )

    def rounds(stride):
        loads = Counter(i * stride % banks for i in range(lanes))
        return max(loads.values())

    return {
        "example_gpu": devices[0]["example"]["label"],
        "configured_lanes": lanes,
        "configured_banks": banks,
        "element_bytes": cfg["element_bytes"],
        "rounds_by_stride": {s: rounds(s) for s in (32, 33, args.stride)},
        "note": "Bank geometry is a configured supplement. Rounds are estimates, not timings.",
    }
