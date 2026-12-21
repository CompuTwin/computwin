"""Read-only physical queries. Every SQL lookup is keyed by definition or placement."""

import json
import sqlite3
from pathlib import Path


PORT_BINDING = Path(__file__).with_name("physical_port.sql").read_text()


def join(owner, path):
    if path == "\x01":
        return owner
    return "/".join(filter(None, (owner, path.removeprefix("\x01/"))))


class Snapshot:
    FORMAT = "computwin.physical-snapshot.v1"

    def __init__(self, path):
        path = Path(path)
        if path.is_dir():
            path = path / "model.sqlite"
        self.path = path.resolve()
        self.db = sqlite3.connect(self.path.as_uri() + "?mode=ro", uri=True)
        try:
            found, self.top = self.db.execute("select format,top from snapshot").fetchone()
            if found != self.FORMAT:
                self.db.close()
                raise ValueError(f"unsupported physical snapshot format: found {found}, accepted {self.FORMAT}")
            if not self.db.execute("select 1 from sqlite_schema where type='table' and name='wire_binding'").fetchone():
                self.db.close()
                raise ValueError("rebuild this earlier physical snapshot from the design to use compact wire storage")
        except (sqlite3.Error, TypeError) as e:
            self.db.close()
            raise ValueError("expected a CompuTwin physical snapshot") from e

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.db.close()

    def _placement(self, path):
        head, _, rest = path.partition("/")
        if head != self.top:
            raise ValueError(f"unknown root in {path}")
        owner, chain = head, []
        while rest:
            # An elaborated cell may contribute several authored generate scopes.
            end = len(rest)
            while end > 0:
                prefix = rest[:end]
                row = self.db.execute(
                    "select name,child,ordinal,physical_name from cell where owner=? "
                    "and (physical_name=? or name=?)", (owner, prefix, prefix),
                ).fetchone()
                if row is not None:
                    break
                end = rest.rfind("/", 0, end)
            else:
                raise ValueError(f"unknown placement {path}")
            chain.append(row)
            owner = row[1]
            rest = rest[end:].lstrip("/")
        return owner, chain

    def authored_terminal(self, path):
        owner, pin = path.rsplit("/", 1)
        placement = f"{self.top}/{owner}"
        row = self.db.execute("select pin from physical_port where owner=? and terminal=?",
                              (self.definition(placement), pin)).fetchone()
        return f"{placement}:{row[0] if row else pin}"

    def definition(self, path):
        return self._placement(path)[0]

    def locate(self, path):
        definition = self.definition(path)
        kind, location = self.db.execute(
            "select kind,location from definition where id=?", (definition,)
        ).fetchone()
        return {
            "placement": path,
            "definition": definition,
            "kind": kind,
            "location": location,
        }

    def physical(self, path, collection=None):
        """Return rows owned by this placement, including its context-specific values."""
        _, chain = self._placement(path)
        (term,) = self.db.execute(
            "select id from physical_term where definition=? and base is null", (self.top,)
        ).fetchone()
        context = 0
        for _, owner, ordinal, _ in chain:
            (child,) = self.db.execute(
                "select id from physical_term where definition=? and base is null", (owner,)
            ).fetchone()
            next_context = self.db.execute(
                "select context from context_edge where parent=? and parent_context=? "
                "and child=? and first<=? and until>?", (term, context, child, ordinal, ordinal),
            ).fetchone()
            context = next_context[0] if next_context else 0
            term = child
        variant = self.db.execute(
            "select term from variant where base=? and context=?", (term, context)
        ).fetchone()
        if variant:
            (term,) = variant
        rows = {}
        for family, key, encoded in self.db.execute(
            "select collection,key,value from physical_fact where term=? "
            "and (? is null or collection=?) order by collection,key", (term, collection, collection)
        ):
            rows.setdefault(family, {})[key] = json.loads(encoded)
        for family, key, pointer, encoded in self.db.execute(
            "select collection,key,pointer,value from fact_override where term=? and context=? "
            "and (? is null or collection=?)", (term, context, collection, collection),
        ):
            parts = [word.replace("~1", "/").replace("~0", "~") for word in pointer.split("/")[1:]]
            parent, last = rows[family], key
            for part in parts:
                parent = parent[last]
                last = int(part) if isinstance(parent, list) else part
            parent[last] = json.loads(encoded)
        return rows

    def assessments(self, name=None):
        if name is None:
            return {key: json.loads(value) for key, value in self.db.execute(
                "select name,result from assessment order by name")}
        row = self.db.execute("select result from assessment where name=?", (name,)).fetchone()
        return json.loads(row[0]) if row else None

    def definition_assessments(self, definition):
        row = self.db.execute("select id from physical_term where definition=? and base is null",
                              (definition,)).fetchone()
        if row is None:
            raise ValueError(f"unknown definition {definition}")
        return {key: json.loads(result) for key, result in self.db.execute(
            "select name,result from definition_assessment where term=? order by name", row)}

    def device_choice(self, path):
        _, chain = self._placement(path)
        device = "/".join(c[3] for c in chain)
        for row in self.assessments("device_preference_assessments") or ():
            if row["device"] == device:
                return row
        bound = self.component(path)
        if bound is None:
            return None
        hops = self.placement_hops(path)
        for region, value in self.db.execute("select region,result from device_choice where specification=? order by ordinal",
                                             (bound["specification"]["id"],)):
            pattern = json.loads(region)
            if len(hops) == len(pattern) and all(
                term == parent and lo <= index < hi
                for (term, index), (parent, lo, hi) in zip(hops, pattern)
            ):
                return {**json.loads(value), "device": device}
        return None

    def placement_hops(self, path):
        _, chain = self._placement(path)
        hops = []
        owner = self.top
        for _, child, ordinal, _ in chain:
            (term,) = self.db.execute("select id from physical_term where definition=? and base is null",
                                      (owner,)).fetchone()
            hops.append((term, ordinal))
            owner = child
        return hops

    def selection(self):
        resolution = self.assessments("resolution")
        objectives = resolution["objectives"]
        selected = resolution["selected"]
        ranks = []
        if "RT_PREFERRED_DEVICE" in objectives:
            winner = next(c for c in resolution["candidates"] if c["feasible"] and c["parameters"] == selected)
            ranks = winner["objective_ranks"][objectives.index("RT_PREFERRED_DEVICE")]
        return {**resolution, "parameters": selected, "device_ranks": ranks}

    def children(self, path):
        definition = self.definition(path)
        return [
            f"{path}/{name}"
            for (name,) in self.db.execute(
                "select name from cell where owner=? order by name", (definition,)
            )
        ]

    def placements_of(self, definitions):
        """Visit only the branches containing one of the requested definitions."""
        if not definitions:
            return
        parents = {}
        for owner, child in self.db.execute("select distinct owner,child from cell"):
            parents.setdefault(child, set()).add(owner)
        relevant = set(definitions)
        queue = list(relevant)
        for child in queue:
            for owner in parents.get(child, ()):
                if owner not in relevant:
                    relevant.add(owner)
                    queue.append(owner)
        pending = [(self.top, self.top)]
        while pending:
            path, owner = pending.pop()
            if owner in definitions:
                yield path
            for name, child in self.db.execute("select name,child from cell where owner=?", (owner,)):
                if child in relevant:
                    pending.append((path + "/" + name, child))

    def placements_with(self, collections):
        marks = ",".join("?" for _ in collections)
        definitions = {row[0] for row in self.db.execute(
            f"select distinct definition from physical_term join physical_fact on id=term "
            f"where collection in ({marks})", collections)}
        return self.placements_of(definitions)

    def terminals(self, path):
        pins = []
        for pin, first, step, width in self.db.execute(
            "select pin,first,step,width from wire_run where owner=? and cell=''",
            (self.definition(path),),
        ):
            if step:
                pins.extend(f"{path}:{pin}[{first + i * step}]" for i in range(width))
            else:
                pins.append(f"{path}:{pin}")
        return sorted(pins)

    def _wire(self, owner, cell, terminal):
        pin, bracket, suffix = terminal.rpartition("[")
        if bracket and suffix.endswith("]"):
            index = suffix[:-1]
            try:
                bit = int(index)
            except ValueError:
                bit = None
            if bit is not None and str(bit) == index and -(1 << 63) <= bit < (1 << 63):
                row = self.db.execute(
                    "with target as (select shape,net,(?-first)*step as offset from wire_binding "
                    "where owner=? and cell=? and pin=? and step!=0) "
                    "select t.net+s.delta+t.offset-s.position from target t "
                    "join wire_shape s on s.shape=t.shape where s.position<=t.offset "
                    "and t.offset-s.position<s.width order by s.position desc limit 1",
                    (bit, owner, cell, pin),
                ).fetchone()
                if row:
                    return row[0]
        row = self.db.execute(
            "select net from wire_binding where owner=? and cell=? and pin=? and step=0",
            (owner, cell, terminal),
        ).fetchone()
        return row[0] if row else None

    def terminal(self, address):
        path, sep, pin = address.partition(":")
        definition, chain = self._placement(path)
        path = "/".join([self.top, *(entry[0] for entry in chain)])
        net = self._wire(definition, "", pin)
        if not sep or net is None:
            raise ValueError(f"unknown terminal {address}")
        return path, definition, pin, net

    def _wire_ends(self, definition, net):
        for cell, child, pin, first, step, offset in self.db.execute(
            "select b.cell,c.child,b.pin,b.first+b.step*s.position,b.step,?-b.net-s.delta "
            "from wire_binding b join wire_shape s on s.shape=b.shape "
            "left join cell c on c.owner=b.owner and c.name=b.cell "
            "where b.owner=? and b.least<=? and ?<b.past and s.delta<=?-b.net "
            "and ?-b.net-s.delta<s.width",
            (net, definition, net, net, net, net),
        ):
            yield cell, child, f"{pin}[{first + step * offset}]" if step else pin

    def _net(self, address):
        """Walk only this net through hierarchical port boundaries."""
        path, definition, _, net = self.terminal(address)
        pending = [(path, definition, net)]
        seen, endpoints = set(), set()
        while pending:
            path, definition, net = pending.pop()
            if (path, net) in seen:
                continue
            seen.add((path, net))
            kind, endpoint = self.db.execute(
                "select kind,endpoint from definition where id=?", (definition,)
            ).fetchone()
            for cell, child, pin in self._wire_ends(definition, net):
                if cell:
                    child_net = self._wire(child, "", pin)
                    if child_net is not None:
                        pending.append((f"{path}/{cell}", child, child_net))
                    continue
                if endpoint:
                    endpoints.add((path, pin, kind))
                if "/" in path:
                    parent, cell = path.rsplit("/", 1)
                    owner = self.definition(parent)
                    binding = self._wire(owner, cell, pin)
                    if binding is not None:
                        pending.append((parent, owner, binding))
        return seen, endpoints

    def transfers(self, path, pin):
        """The installed cable strand or panel pair incident to this HDL binding."""
        owner = self.definition(path)
        return [(path + ":" + other, ordinal) for other, ordinal in self.db.execute(
            "select b.pin,t.ordinal from physical_port a join transfer t "
            "on t.owner=a.owner and t.inlet=a.terminal join physical_port b "
            "on b.owner=t.owner and b.terminal=t.outlet where a.owner=? and a.pin=? order by b.pin",
            (owner, pin))]

    def continuations(self, path, pin):
        bound = self.component(path)
        if bound is None:
            return []
        if bound["cable"] or bound["specification"]["kind"] == "panel":
            return [address for address, _ in self.transfers(path, pin)]
        return self.topology.partners(path, pin)

    def connections(self, address):
        links = []
        for path, pin, kind in sorted(self._net(address)[1]):
            if kind == "connection":
                peers = {
                    f"{far}:{port}"
                    for other in self.continuations(path, pin)
                    for far, port, k in self._net(other)[1]
                    if k != "connection"
                }
                links.extend({"connection": path, "peer": peer} for peer in sorted(peers) or [None])
        return links

    @property
    def topology(self):
        from .topology import Topology
        if not hasattr(self, "_topology"):
            self._topology = Topology(self)
        return self._topology

    def reachability(self, source, target):
        return self.topology.reach(source, target)

    def component(self, placement):
        row = self.db.execute(
            "select bound from component where owner=?", (self.definition(placement),)
        ).fetchone()
        return json.loads(row[0]) if row else None

    def facts(self, address):
        placement, sep, pin = address.partition(":")
        bound = self.component(placement)
        values = {}
        if sep:
            _, owner, _, _ = self.terminal(address)
            row = self.db.execute(
                "select terminal from physical_port where owner=? and pin=?",
                (owner, pin),
            ).fetchone()
            if row:
                physical = row[0]
                spec = bound["specification"]
                terminal = next(t for t in spec["terminals"] if t["id"] == physical)
                modes = {name: bound["modes"][name] for name in terminal["modes"]}
                values.update(terminal, physical_port=physical, modes=modes)
                rates = sorted({mode["rate_bps"] for mode in modes.values() if mode["rate_bps"]})
                if rates:
                    values["supported_bps"] = rates
        elif bound:
            values.update(bound["facts"])
            values.update(bound["cable"] or {})
        evidence = bound["specification"]["source"] if bound else None
        facts = {name: {"value": value, "evidence": evidence} for name, value in values.items()}
        for name, value, evidence, location in self.db.execute(
            "select name,value,evidence,location from observation where address=?",
            (address,),
        ):
            facts[name] = {
                "value": json.loads(value),
                "evidence": evidence,
                "location": location,
            }
        return facts

    def inspect(self, address):
        facts = self.facts(address)
        links = self.connections(address)
        return {
            "terminal": address,
            "facts": facts,
            "connections": links,
            "peers": sorted({i["peer"] for i in links if i["peer"] is not None}),
        }

    def check_peer(self, source, target, disabled=None):
        self.terminal(target)
        if disabled:
            self.definition(disabled)

        def unavailable(address):
            path = address.partition(":")[0]
            return disabled and (path == disabled or path.startswith(disabled + "/"))

        links = self.connections(source)
        if unavailable(source) or unavailable(target):
            outcome = "violated"
        elif any(
            link["peer"]
            and not unavailable(link["connection"])
            and not unavailable(link["peer"])
            and self._net(link["peer"])[0] & self._net(target)[0]
            for link in links
        ):
            outcome = "satisfied"
        else:
            outcome = "violated" if links and all(link["peer"] for link in links) else "unknown"
        return {
            "source": source,
            "target": target,
            "outcome": outcome,
            "evidence": links,
            "disabled": disabled,
        }

    def validation(self):
        return [json.loads(row) for (row,) in self.db.execute(
            "select result from validation order by position")]

    def evaluate(self):
        rows = []
        for owner, target, rule, encoded, sets, location in self.db.execute(
            "select * from authored_clause order by rowid"
        ):
            expected = json.loads(encoded)
            sets = json.loads(sets)
            base = {"rule": rule, "expected": expected, "location": location}
            if rule != "RT_PHYSICAL_PORT" or sets:
                rows.append({**base, "owner": owner, "source": target,
                             "sets": sets, "outcome": "unsupported"})
                continue
            parent, _, pin = target.rpartition("/")
            placements = [self.top] if owner == self.top else self.placements_of({owner})
            binding = self.db.execute(PORT_BINDING, (owner, parent, pin)).fetchall()
            if len(binding) > 1:
                raise ValueError(f"ambiguous physical placement in {owner}/{target}")
            local, actual = binding[0] if binding else (parent, None)
            for placement in placements:
                path = placement + "/" + local if local else placement
                rows.append({**base, "source": path + ":" + pin, "actual": actual,
                             "outcome": "satisfied" if actual == expected else "violated"})
        for rule, evidence in self.db.execute("select * from incomplete order by rule"):
            rows.append({"rule": rule, "outcome": "unknown", "terminals": json.loads(evidence)})
        return rows
