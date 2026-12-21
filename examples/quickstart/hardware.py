"""Wiring, fault containment and data-locality experiments."""

import re
from itertools import combinations
from math import prod

from model import invoke, known, require


def board(model, args):
    socket = args.socket
    node = f"carrier/sockets[{socket}]/node"
    host = "carrier/host"
    traces = []
    for src, dst, name in (
        (f"{host}/tx{socket}", f"{node}/D7", "rx_trace"),
        (f"{node}/D6", f"{host}/rx{socket}", "tx_trace"),
    ):
        trace = invoke("trace", model.graph, "--from", src, "--to", dst)
        require("conductor=" + name in trace, "Expected UART conductor absent")
        traces.append({"source": src, "destination": dst, "conductor": name})
    other = f"{host}/tx{1 - socket}"
    rejected = invoke(
        "trace",
        model.graph,
        "--from",
        other,
        "--to",
        f"{node}/D7",
        expected_error=f"no path between {other} and {node}/D7",
    )
    return {
        "channel": socket,
        "firmware_rx": "D7",
        "firmware_tx": "D6",
        "traces": traces,
        "control": rejected,
        "note": "Trace length and baud rate are unknown.",
    }


RACK = "SITE/hall/row/racks[0]/rack"
NODE = RACK + "/nodes[0]/node"


def power(model):
    cuts = {}
    for name, path in (("pdu", RACK + "/pdu"), ("regulator", NODE + "/board/buck")):
        failure = model.fail("vertex", path)
        dies = sorted(
            owner
            for owner, pins in failure["survivors"]["cut_off"].items()
            if "vdd" in pins
        )
        cuts[name] = {"path": path, "unpowered_dies": dies}
    require(
        cuts["regulator"]["unpowered_dies"] == [NODE + "/board/pkg/die"]
        and len(cuts["pdu"]["unpowered_dies"]) == 2,
        "Unexpected power fault domain",
    )
    return {
        "independent_failures": cuts,
        "backup_rack": RACK.replace("racks[0]", "racks[1]"),
        "note": "A backup in a different rack avoids sharing this PDU.",
    }


def readers(model):
    """Three independent reads of the same graph by firmware, network and placement clients."""
    trace = invoke(
        "trace",
        model.graph,
        "--verbose",
        "--from",
        NODE + "/board/pkg/die/rx",
        "--to",
        NODE + "/board/cage/host_rx",
    )
    pin = re.search(r"pkg/die/rx -> pkg/([A-Za-z0-9]+)\s", trace)
    require(pin, "No package pin for the receive path")
    fiber = invoke(
        "trace",
        model.graph,
        "--from",
        NODE + "/nic",
        "--to",
        NODE.replace("racks[0]", "racks[1]") + "/nic",
    )
    length = re.search(r"Cable length: ([0-9.]+) m\b", fiber)
    require(length, "No fiber length")
    loss = power(model)["independent_failures"]["pdu"]
    return {
        "receive_pin": pin.group(1),
        "fiber_m": float(length[1]),
        "unpowered_dies": loss["unpowered_dies"],
    }


def numa(model):
    # Each block exchanges an FP64 halo with every neighbor, including diagonals.
    fields = (
        "specification_id",
        "configured_numa_domain_id",
        "configured_numa_socket_id",
    )
    cpus, memory = {}, {}
    for item in model.items("internal_component", fields, owner_path="host"):
        kind = known(item, "specification_id")
        if kind not in (
            "configured.numa.cpu-group.v1",
            "configured.numa.memory-group.v1",
        ):
            continue
        table = cpus if kind == "configured.numa.cpu-group.v1" else memory
        domain = known(item, "configured_numa_domain_id")
        require(domain not in table, "Duplicate NUMA domain")
        table[domain] = known(item, "configured_numa_socket_id")
    sockets = sorted(set(cpus.values()))
    require(
        cpus == memory and len(cpus) == 8 and len(sockets) == 2,
        "Need eight CPU and memory domains on two sockets",
    )
    original = tuple(sockets.index(cpus[d]) for d in sorted(cpus))
    require(original.count(0) == 4, "Need four domains per socket")
    shape = (64, 8, 8)

    def transfer(i, j):
        return 8 * prod(
            1 if (i ^ j) & (1 << axis) else extent for axis, extent in enumerate(shape)
        )

    def cost(layout):
        return sum(
            transfer(i, j) for i in range(8) for j in range(8) if layout[i] != layout[j]
        )

    choices = [
        tuple(int(i in group) for i in range(8)) for group in combinations(range(8), 4)
    ]
    best = min(choices, key=lambda order: (cost(order), order))
    return {
        "domains": cpus,
        "shape": shape,
        "balanced_layouts": len(choices),
        "original": original,
        "proposed": best,
        "bytes_before": cost(original),
        "bytes_after": cost(best),
        "note": "Directed cross-socket bytes per step. Runtime affinity is unbound.",
    }


def mesh(model, args):
    chips = model.items("internal_component", ("specification_id", "capacity_bytes"))
    rows = {}
    banks, cores = {}, {}
    for item in chips:
        entity = item["entity"]
        ident = entity["component_id"]
        rows[ident] = entity
        coordinate = re.search(r"/rows\[(\d+)\]/columns\[(\d+)\]/", ident)
        if not coordinate:
            continue
        index = int(coordinate[1]) * 16 + int(coordinate[2])
        kind = known(item, "specification_id")
        if kind == "riscv.mesh128.core.v1":
            cores[index] = ident
        elif kind == "riscv.mesh128.bank.v1":
            banks[index] = (ident, int(known(item, "capacity_bytes")))
    require(len(cores) == len(banks) == 128, "Expected one complete mesh")
    (size,) = {b for _, b in banks.values()}
    require(size > 0x6000, "Offset is outside the bank")
    route = [0]
    for stride, hops in ((1, args.bank % 16), (16, args.bank // 16)):
        for _ in range(hops):
            route.append(route[-1] + stride)

    def verify_link(link, a, b):
        endpoints = set()
        for edge in model.connections(rows[link]):
            if edge["kind"] == "internal_link":
                endpoints.update(edge[side]["component_id"] for side in ("from", "to"))
        require({link, a, b} == endpoints, "Missing or ambiguous link " + link)

    for i, j in zip(route, route[1:]):
        direction = "horizontal" if j == i + 1 else "vertical"
        link = cores[i].rsplit("/", 2)[0] + "/" + direction + "/edge"
        verify_link(link, cores[i], cores[j])
    for k in {0, args.bank}:
        verify_link(
            banks[k][0].rsplit("/", 1)[0] + "/local_memory", cores[k], banks[k][0]
        )
    return {
        "cores": len(cores),
        "bytes_per_bank": size,
        "source": cores[0],
        "target": banks[args.bank][0],
        "address": hex(args.bank * size + 0x6000),
        "route": route,
        "mesh_hops": len(route) - 1,
        "local_address": hex(0x6000),
        "local_mesh_hops": 0,
        "note": "Functional adjacency only. Moving the word requires private data and free space.",
    }
