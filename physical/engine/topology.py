"""Placement-resolved adjacency and directed traversal of a saved physical model."""
from functools import cache
import json
import os
import subprocess

from .model import join


class Topology:
    def __init__(self, model):
        self.model = model
        self.aliases = {}
        # Caches live only as long as this open, read-only snapshot.
        self.component = cache(model.component)
        self.net = cache(model._net)
        self.placed = cache(self._placed)
        self.ends = cache(self._ends)
        self.load_scope = cache(self._load_aliases)

    def _placed(self, path):
        return "/".join(row[3] for row in self.model._placement(path)[1])

    def vertex(self, address):
        path, definition, pin, _ = self.model.terminal(address)
        row = self.model.db.execute("select terminal from physical_port where owner=? and pin=?",
                                    (definition, pin)).fetchone()
        return join(self.placed(path), row[0] if row else pin)

    def _ends(self, address):
        """Resolve a strand end at the fabric boundary, including a device export."""
        net, endpoints = self.net(address)
        ports = set()
        for owner, number in net:
            definition = self.model.definition(owner)
            for cell, _, pin in self.model._wire_ends(definition, number):
                if cell:
                    continue
                vertex = self.vertex(owner + ":" + pin)
                physical = vertex.rsplit("/", 1)[-1]
                if self.model.physical(owner, "faces").get("faces", {}).get(physical, {}).get("fabric_port"):
                    ports.add(vertex)
        physical = ports or {self.vertex(path + ":" + pin) for path, pin, kind in endpoints
                             if kind != "connection"}
        for path, _, _ in endpoints:
            self.load_ancestors(path)
        return {self.aliases.get(vertex, vertex) for vertex in physical}

    def _load_aliases(self, path):
        prefix = self.placed(path)
        family = "internal_topology.instances"
        for instance in self.model.physical(path, family).get(family, {}).values():
            owner = join(prefix, instance["owner_path"])
            for binding in instance["bindings"]:
                endpoint = binding["endpoint"]
                part = endpoint["component"]
                inner = owner if part == "." else join(owner, part)
                if endpoint.get("port"):
                    self.aliases[join(inner, endpoint["port"])] = join(prefix, binding["fabric_port_path"])

    def load_ancestors(self, path):
        _, chain = self.model._placement(path)
        scope = self.model.top
        self.load_scope(scope)
        for name, *_ in chain:
            scope = join(scope, name)
            self.load_scope(scope)

    def start(self, address):
        path, _, _, _ = self.model.terminal(address)
        self.load_ancestors(path)
        vertex = self.vertex(address)
        if self.component(path) is None or self.component(path)["cable"]:
            ends = self.ends(address)
            if len(ends) == 1:
                vertex, = ends
        return self.aliases.get(vertex, vertex)

    def query(self, command, *args, payload=None):
        run = subprocess.run([os.environ.get("COMPUTWIN_BIN", "computwin"), command,
                              self.model.path, *args], input=payload, capture_output=True, text=True)
        if run.returncode:
            raise ValueError(run.stderr.strip())
        return json.loads(run.stdout)

    def partners(self, path, pin):
        """Boundary pins joined inside this placement, including any contained chips."""
        source = self.start(path + ":" + pin)
        boundary = {self.start(address): address for address in self.model.terminals(path)}
        reachable = self.query("__port-peers", self.placed(path), source,
                               payload=json.dumps(sorted(boundary)))
        return sorted(boundary[vertex] for vertex in reachable)

    def reach(self, source, target):
        start, end = self.start(source), self.start(target)
        route = self.query("reach", start, end)
        result = {"source": source, "target": target, "outcome": route["outcome"], "connections": []}
        if route["outcome"] != "satisfied":
            return result
        conductors = []
        for step in route["witness"]:
            for owner in step.get("segments", [step["owner"]]):
                path = join(self.model.top, owner)
                if result["connections"][-1:] == [path]:
                    continue
                result["connections"].append(path)
                if step["kind"] in ("cable", "conductor"):
                    bound = self.component(path)
                    spec = bound["specification"]
                    medium = bound["cable"]["medium"] if bound["cable"] else spec["internal_link"]["protocol"]
                    conductors.append({"placement": path, "medium": medium,
                                       "length": bound["facts"].get("length"),
                                       "declared_length": spec["facts"].get("length")})
        return {**result, **route, "conductors": conductors}
