"""Place one periodic stencil rank per injection on a modeled three-axis torus."""

import argparse
from collections import Counter
import json
import math
import os
import re

from computwin_topology.target import TargetError, TargetSession


def rows(target, operation, **arguments):
    while True:
        page = target.query(operation, page_size=100, **arguments)
        yield from page["items"]
        if page["next_cursor"] is None:
            return
        arguments["cursor"] = page["next_cursor"]


def network(target):
    """Read each site's local processor and six signed neighbors from its links."""
    sites, peers = {}, {}
    devices = rows(target, "list", kinds=["device"], include_properties=True,
                   properties=["specification_id"])
    for item in devices:
        if item["properties"]["specification_id"].get("value") != "parallel.router.v1":
            continue
        router = item["entity"]["path"]
        ports = {}
        for link in rows(target, "connections", entity=item["entity"], direction="both"):
            # A physical_cable row for the same circuit is not a second step.
            if link["kind"] != "fabric_link":
                continue
            local, remote = link["from"], link["to"]
            if remote["device_path"] == router:
                local, remote = remote, local
            port = local["path"].rsplit("/", 1)[-1]
            if (local["device_path"] != router or port in ports
                    or link["direction"] != "bidirectional"):
                raise ValueError(f"unexpected connection at {router}/{port}")
            ports[port] = remote
        if set(ports) != {"local_port0", *(f"neighbor{i}" for i in range(6))}:
            raise ValueError(f"{router} needs a local injection and six signed neighbors")
        sites[router] = ports["local_port0"]["device_path"]
        # The shared lattice assigns (+X, -X, +Y, -Y, +Z, -Z) in this order.
        peers[router] = []
        for i in range(6):
            end = ports[f"neighbor{i}"]
            if not end["path"].endswith(f"/neighbor{i ^ 1}"):
                raise ValueError(f"direction mismatch at {router}/neighbor{i}")
            peers[router].append(end["device_path"])
    processors = set(sites.values())
    if not sites or len(processors) != len(sites) or sites.keys() & processors:
        raise ValueError("expected one distinct processor per parallel router")
    for router, adjacent in peers.items():
        for i, other in enumerate(adjacent):
            if other not in peers or peers[other][i ^ 1] != router:
                raise ValueError(f"missing reverse link at {router}/neighbor{i}")
    return sites, peers


def layout(peers, origin):
    """Walk rings, then verify the entire Cartesian product including the seams."""
    def ring(start, axis):
        current = start
        while True:
            yield current
            current = peers[current][2 * axis]
            if current == start:
                return

    # Each positive step has the opposite step as inverse, so each ring closes.
    shape = [sum(1 for _ in ring(origin, i)) for i in range(3)]
    if math.prod(shape) != len(peers):
        raise ValueError("the three rings do not span the installed sites")
    # Extend a point into a row, the row into a plane, then the plane into a volume.
    order = [origin]
    for axis, extent in enumerate(shape):
        layer = order.copy()
        for _ in range(1, extent):
            layer = [peers[site][2 * axis] for site in layer]
            order.extend(layer)
    if set(order) != peers.keys():
        raise ValueError("the proposed ranks do not cover each site once")
    return shape, order


def halo(shape, order, peers, by_name):
    """Count directed face messages per shortest network distance for two mappings."""
    nx, ny, _ = shape
    strides = (1, nx, nx * ny)
    xyz = {site: tuple(r // s % n for s, n in zip(strides, shape))
           for r, site in enumerate(order)}
    messages = Counter()
    for rank, site in enumerate(order):
        for axis, (stride, extent) in enumerate(zip(strides, shape)):
            step = 1 if xyz[site][axis] + 1 < extent else 1 - extent
            other = rank + step * stride
            if peers[site][2 * axis] != order[other]:
                raise ValueError(f"rank {rank} has a different positive neighbor on axis {axis}")
            # Each positive face also accounts for the return message.
            a, b = xyz[by_name[rank]], xyz[by_name[other]]
            delta = (abs(i - j) for i, j in zip(a, b))
            messages[sum(min(d, n - d) for d, n in zip(delta, shape))] += 2
    return xyz, dict(sorted(messages.items()))


def report(target):
    sites, peers = network(target)
    by_name = sorted(sites, key=lambda site: tuple(map(int, re.findall(r"\d+", sites[site]))))
    shape, order = layout(peers, by_name[0])
    xyz, messages = halo(shape, order, peers, by_name)
    brief = target.brief()
    return {
        "snapshot": brief["snapshot"]["fingerprint"],
        "runtime": brief["runtime"],
        "shape_xyz": shape,
        "messages_by_hops": {"numeric_order": messages, "torus_order": {1: sum(messages.values())}},
        "ranks": [{"rank": r, "xyz": xyz[site], "device": sites[site]}
                  for r, site in enumerate(order)],
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("graph", help="Cray T3E torus, Blue Gene/L midplane or full Ironwood cube")
    parser.add_argument("--executable", default=os.environ.get("COMPUTWIN_BINARY", "computwin"))
    args = parser.parse_args()
    try:
        with TargetSession(args.graph, executable=args.executable, frozen=True) as target:
            result = report(target)
            target.verify()
            print(json.dumps(result, indent=2))
    except (TargetError, OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
