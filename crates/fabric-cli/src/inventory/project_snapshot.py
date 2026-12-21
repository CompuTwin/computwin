"""Resolve a reviewed inventory against the compiled physical snapshot."""
import json
from pathlib import Path
import sys

import inventory_kit as kit
from engine.model import Snapshot


def observations(model, root):
    record_file = root / kit.RECORD
    if not record_file.is_file():
        return
    record = kit.load(record_file.read_bytes())
    kit.require(record["format"] == "computwin.import-record.v1", "unsupported import record")
    placements = {}
    for path in model.children(model.top):
        component = model.component(path)
        if component:
            reference = component["specification"]["source"]["reference"]
            prefix = kit.RECORD + "#"
            if reference.startswith(prefix):
                key = reference[len(prefix) :]
                kit.require(key not in placements, f"{reference}: ambiguous inventory placement")
                placements[key] = path
    objects = record["objects"]
    for key, obj in objects.items():
        address = placements.get(key)
        fields = obj["fields"]
        if obj["kind"] == "interfaces":
            host = placements.get(fields["host"])
            if host:
                pin = kit.symbol(key)
                address = f"{host}:{pin}"
                if address not in model.terminals(host):
                    continue
        if not address:
            if obj["kind"] == "cables":
                gaps = kit.cable_gaps(fields, objects)
                for port_key in fields["endpoints"]:
                    port = objects[port_key]["fields"]
                    host = placements.get(port["host"])
                    if not host:
                        continue
                    terminal = f"{host}:{kit.symbol(port_key)}"
                    if terminal in model.terminals(host):
                        yield (terminal, "reported_cable",
                               json.dumps({"id": key, "missing": gaps}),
                               json.dumps(obj["evidence"]["endpoints"]), f"{kit.RECORD}#{key}")
            continue
        for name in ("name", "negotiated_bps", "supported_bps", "endpoints"):
            if name in fields:
                yield (address, name, json.dumps(fields[name]),
                       json.dumps(obj["evidence"][name], sort_keys=True), f"{kit.RECORD}#{key}")


def snapshot_observations(model, root):
    rows = list(observations(model, root))
    open_nics = []
    for address in sorted({row[0] for row in rows if row[1] == "name"}):
        path, sep, pin = address.partition(":")
        if not sep or model.locate(path)["kind"] != "computer":
            continue
        interface = model.component(path)["specification"]["interfaces"].get(pin)
        facts = model.facts(address)
        if (interface and not interface["required"]
                and facts.get("logical_index", {}).get("value") is not None
                and not model.connections(address)):
            open_nics.append(address)
    return {"observations": rows, "open": open_nics}


def main():
    with Snapshot(sys.argv[1]) as model:
        print(json.dumps(snapshot_observations(model, Path(sys.argv[2]))))
