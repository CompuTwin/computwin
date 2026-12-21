"""Independent v1 payload invariants that JSON Schema cannot express.

This validates message consistency, not native identity membership, proof
certificates, dependency freshness, or cursor ownership. Rust and TypeScript
consumers must later agree with the same valid/invalid fixture corpus.
"""

import json


def identity(entity):
    kind = entity["kind"]
    fields = {
        "device": ("path",),
        "panel": ("path",),
        "rack_equipment": ("path",),
        "rack": ("path",),
        "panel_port": ("panel_path", "bank", "path"),
        "fabric_port": ("device_path", "bank", "path"),
        "internal_component": ("owner_path", "component_id"),
        "internal_port": ("owner_path", "component_id", "port"),
        "cable": ("id",),
        "service_resource": ("id",),
        "reachability_domain": ("name",),
    }[kind]
    result = {"kind": kind, **{key: entity[key] for key in fields}}
    if kind == "service_resource":
        result["scope"] = {"kind": entity["scope"]["kind"]}
        if result["scope"]["kind"] == "internal":
            result["scope"]["owner_path"] = entity["scope"]["owner_path"]
    return result


def canonical(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode("utf-8")


def _split_indices(segment):
    base, indices = segment, []
    while base.endswith("]"):
        at = base[:-1].rfind("[")
        digits = base[at + 1:-1] if at >= 0 else ""
        if at < 0 or not digits or not all("0" <= c <= "9" for c in digits):
            break
        indices.append(digits)
        base = base[:at]
    indices.reverse()
    return base, indices


def _decoded(base):
    data = base.encode("utf-8")
    if b"%" not in data:
        return data
    out, at = bytearray(), 0
    hexdigits = b"0123456789abcdefABCDEF"
    while at < len(data):
        if data[at] == 0x25 and at + 2 < len(data) and data[at + 1] in hexdigits and data[at + 2] in hexdigits:
            out.append(int(data[at + 1:at + 3], 16))
            at += 3
        else:
            out.append(data[at])
            at += 1
    return bytes(out)


def _digits_key(digits):
    trimmed = digits.lstrip("0")
    return (len(trimmed), trimmed)


def segment_key(segment):
    """Sort key of one path segment in natural path order (fabric_model::path_order)."""
    base, indices = _split_indices(segment)
    return (_decoded(base), [_digits_key(d) for d in indices], segment.encode("utf-8"))


def path_key(path):
    return [segment_key(part) for part in path.split("/")]


_ENTITY_FIELDS = {
    "panel_port": ("panel_path", "bank", "path"),
    "fabric_port": ("device_path", "bank", "path"),
    "internal_component": ("owner_path", "component_id"),
    "internal_port": ("owner_path", "component_id", "port"),
    "cable": ("id",),
    "service_resource": ("id",),
    "reachability_domain": ("name",),
}


def entity_order_key(entity):
    """List order of an entity identity: kind, then address fields in natural path order, then the
    canonical identity bytes (contracts/development/v1/semantics.md)."""
    kind = entity["kind"]
    scope = entity.get("scope") or {}
    key = [kind.encode("utf-8")]
    if kind == "service_resource":
        key += [scope.get("kind", "").encode("utf-8"), path_key(scope.get("owner_path", ""))]
    for field in _ENTITY_FIELDS.get(kind, ("path",)):
        key.append(path_key(entity.get(field, "")))
    key.append(canonical(identity(entity)))
    return key


def _relation_value_key(value):
    if isinstance(value, str):
        return (0, path_key(value))
    if isinstance(value, dict):
        return (1, [(name.encode("utf-8"), _relation_value_key(value[name])) for name in sorted(value)])
    return (2, canonical(value))


def relation_order_key(relation_identity_value):
    """List order of a relation identity: fields in sorted order, strings in natural path order,
    then the canonical identity bytes (contracts/development/v1/semantics.md)."""
    return [_relation_value_key(relation_identity_value), canonical(relation_identity_value)]


def relation_identity(relation):
    result = {"kind": relation["kind"]}
    if relation["kind"] == "fabric_binding":
        result.update(owner_path=relation["owner_path"], internal=identity(relation["internal"]), fabric_port=identity(relation["fabric_port"]))
    else:
        result["id"] = relation["id"]
        if relation["kind"] == "internal_link":
            result["owner_path"] = relation["owner_path"]
    return result


def dependency_identity(record):
    if record["kind"] == "directory_entry":
        return {key: record[key] for key in ("kind", "directory_uri", "name")}
    return {key: record[key] for key in ("kind", "uri")}


def endpoint_matches(endpoint, subject):
    if identity(endpoint) == identity(subject):
        return True
    if subject["kind"] == "internal_component" and endpoint["kind"] == "internal_port":
        return all(endpoint[key] == subject[key] for key in ("owner_path", "component_id"))
    if subject["kind"] == "panel" and endpoint["kind"] == "panel_port":
        return endpoint["panel_path"] == subject["path"]
    if subject["kind"] == "device":
        if endpoint["kind"] == "fabric_port":
            return endpoint["device_path"] == subject["path"]
        if endpoint["kind"] in ("internal_component", "internal_port"):
            return endpoint["owner_path"] == subject["path"]
    return False


def assembly_ports(relation):
    """Every resolved port of a cable_assembly's terminals."""
    for terminal in relation["terminals"]:
        for port in [terminal.get("bind_port")] + terminal.get("lane_ports", []):
            if port is not None:
                yield port


def assembly_cables(relation):
    """The assembly cable, its member cables and its splice segments."""
    return [relation["id"]] + relation["member_cable_ids"] + [
        terminal["segment_cable_id"] for terminal in relation["terminals"] if "segment_cable_id" in terminal
    ]


def incident(relation, subject, direction):
    if subject["kind"] == "cable":
        return (relation["kind"] == "physical_cable" and relation["id"] == subject["id"]) or (
            relation["kind"] == "fabric_link" and subject["id"] in relation["segment_cable_ids"]
        ) or (relation["kind"] == "cable_assembly" and subject["id"] in assembly_cables(relation))
    if subject["kind"] == "service_resource":
        return any(identity(resource) == identity(subject) for resource in relation["resources"])
    if relation["kind"] == "fabric_binding":
        return any(endpoint_matches(relation[key], subject) for key in ("internal", "fabric_port"))
    if relation["kind"] == "physical_cable":
        return any(relation[key]["port"] is not None and endpoint_matches(relation[key]["port"], subject) for key in ("connector_a", "connector_b"))
    if relation["kind"] == "cable_assembly":
        return any(endpoint_matches(port, subject) for port in assembly_ports(relation))
    incoming = endpoint_matches(relation["to"], subject)
    outgoing = endpoint_matches(relation["from"], subject)
    if relation["direction"] == "directed":
        return (direction in ("incoming", "both") and incoming) or (direction in ("outgoing", "both") and outgoing)
    return incoming or outgoing


def semantic_errors(value, reference, context=None):
    """Call only after JSON Schema accepts value and optional context.request."""
    errors = []
    context = context or {}
    request = context.get("request")
    # The advertised page ceiling binds only under the enforced resource
    # policy, as in the Rust decoder; report_only makes it advisory.
    ceiling_binds = context.get("resource_policy", "enforced") == "enforced"
    file, _, definition = reference.partition("#/$defs/")

    def ensure(condition, message):
        if not condition:
            errors.append(message)

    def span(item):
        ensure(item["end"] >= item["start"], "source span end precedes its start")

    def source(item):
        if "span" in item:
            span(item["span"])

    def evidence(item):
        for entry in item["source_refs"]:
            source(entry)

    def evidence_index(item, entries):
        ensure(item["evidence_index"] < len(entries), "evidence index is outside the record's evidence")

    def prop(item, entries):
        # A stand_in value names the evidence for where it was authored.
        if item["state"] in ("known", "stand_in"):
            evidence_index(item, entries)

    def entity(item, detail=False):
        if not detail:
            for entry in item["source_refs"]:
                source(entry)
            return
        for entry in item["evidence"]:
            evidence(entry)
        for entry in item["properties"].values():
            prop(entry, item["evidence"])
        if "producer_origin" in item:
            evidence_index(item["producer_origin"], item["evidence"])

    def relation(item):
        kind = item["kind"]
        evidence(item["evidence"])
        if kind == "internal_link":
            ensure(all(item[end]["owner_path"] == item["owner_path"] for end in ("from", "to")), "internal link endpoints have a different owner")
            ensure(all(resource["scope"]["owner_path"] == item["owner_path"] for resource in item["resources"]), "internal resource scope differs from link owner")
        if kind == "fabric_binding":
            ensure(item["internal"]["owner_path"] == item["owner_path"], "binding internal endpoint has a different owner")
            # Its fabric device may be a descendant of a tray instance. Only
            # CompuTwin's explicit hierarchy can establish that relationship.
        if kind in ("internal_link", "fabric_link", "fabric_transit", "logical_internal_link"):
            ensure(identity(item["from"]) != identity(item["to"]), "relation joins an endpoint to itself")
        if kind == "fabric_transit":
            ensure(item["from"]["device_path"] == item["to"]["device_path"], "transit endpoints are on different devices")
        if kind == "physical_cable":
            ensure(item["connector_a"]["id"] != item["connector_b"]["id"], "physical cable repeats one connector")
        if kind == "cable_assembly":
            ids = [terminal["id"] for terminal in item["terminals"]]
            ensure(len(set(ids)) == len(ids), "cable assembly repeats a terminal ID")
            # A branch's common lane names the common terminal's lane at that index.
            common = next((t for t in item["terminals"] if t["role"] == "common" and t["state"] == "mated"), None)
            for terminal in item["terminals"]:
                lane = terminal.get("common_lane")
                if lane is None:
                    continue
                path = lane.get("lane_port_path")
                if common is None:
                    ok = path is None
                else:
                    common_paths = common["lane_port_paths"]
                    ok = lane["index"] < len(common_paths) and (path is None or common_paths[lane["index"]] == path)
                ensure(ok, "cable assembly branch names a common lane that the common terminal does not have")
            for terminal in (t for t in item["terminals"] if t["state"] == "mated"):
                lanes, paths = terminal["lane_ports"], terminal["lane_port_paths"]
                ensure(len(lanes) == len(paths), "cable assembly terminal lane port paths differ in length from its lane ports")
                # A resolved port is the port at its authored path.
                pairs = [(terminal["bind_port"], terminal["bind_port_path"]), *zip(lanes, paths)]
                ensure(all(port is None or port["path"] == path for port, path in pairs), "cable assembly terminal resolves a port other than its authored path")
        keys = [canonical(identity(resource)) for resource in item["resources"]]
        ensure(len(set(keys)) == len(keys), "duplicate resource identity")

    def dependency(item):
        if item["kind"] == "directory_entry":
            ensure(item["name"] not in (".", "..") and "/" not in item["name"] and "\0" not in item["name"], "directory member name is not a single entry")

    def limits(item):
        ensure(item["default_page_size"] <= item["max_page_size"], "default page size exceeds its ceiling")

    if file == "common.schema.json":
        if definition == "SourceSpan":
            span(value)
        elif definition in ("SourceReference", "DiagnosticLocation"):
            source(value)
        elif definition == "Limits":
            limits(value)
        elif definition.endswith("Property"):
            # A property names an entry of its record's evidence; the record's
            # check (EntityDetail) proves the index, so none exists alone.
            pass
        elif definition == "Evidence":
            evidence(value)
        elif definition == "Diagnostic" and "source" in value:
            source(value["source"])
        elif definition == "ErrorResult":
            return semantic_errors(value, "resolve.response.schema.json", context)
        return errors
    if file == "entity-ref.schema.json" or file.startswith("target-"):
        # Target documents have no cross-field rules beyond their schemas.
        return errors
    if file == "entity.schema.json":
        if not definition or definition in ("EntitySummary", "EntityDetail"):
            entity(value, detail=definition != "EntitySummary")
        return errors
    if file == "relation.schema.json":
        relation(value)
        return errors
    if file == "dependency.schema.json":
        dependency(value)
        return errors
    if file.endswith(".request.schema.json"):
        if "page_size" in value and "limits" in context and ceiling_binds:
            ensure(value["page_size"] <= context["limits"]["max_page_size"], "requested page exceeds advertised limit")
        return errors

    if value["status"] == "error":
        for diagnostic in value["error"]["diagnostics"]:
            if "source" in diagnostic:
                source(diagnostic["source"])
        for changed in value["error"].get("changed_sources", []):
            ensure(not (changed["change"] == "removed" and "current_sha256" in changed), "removed source has a current digest")
            ensure(not (changed["change"] == "added" and "previous_sha256" in changed), "added source has a previous digest")
        if request and "snapshot" in request and "snapshot" in value.get("request", {}):
            ensure(all(value["request"]["snapshot"][key] == request["snapshot"][key] for key in ("session_id", "snapshot_id", "fingerprint")), "error request provenance identifies another snapshot")
        return errors

    if file == "capabilities.response.schema.json":
        limits(value["limits"])
        has_intent = any(item["kind"] == "system_model" for item in value["input_formats"])
        ensure(has_intent == value["features"]["native_system_model"], "native system-model capability disagrees with supported formats")
        return errors

    if request and "snapshot" in request:
        ensure(all(value["snapshot"][key] == request["snapshot"][key] for key in ("session_id", "snapshot_id", "fingerprint")), "reply identifies another snapshot")
    if value["authority"]["evidence_level"] == "checked":
        ensure(value["source"]["kind"] == "system_model", "raw structure/materialized input cannot claim checked intent authority")
    if file == "resolve.response.schema.json":
        if request and "expected_source_sha256" in request:
            ensure(value["source"]["sha256"] == request["expected_source_sha256"], "resolve ignored the caller's expected source digest")
        if value["coverage"]["internal_topology"] == "not_modeled":
            ensure(value["summary"]["internal_components"] == 0, "unmodeled internals cannot contain indexed components")
        return errors
    if file == "inspect.response.schema.json":
        entity(value["detail"], detail=True)
        if request:
            ensure(identity(value["detail"]["entity"]) == identity(request["entity"]), "inspect returned a different entity")
        return errors
    if file == "release.response.schema.json":
        return errors

    items = value["items"]
    ensure(value["returned_count"] == len(items), "returned count does not match page length")
    if value["next_cursor"] is not None:
        ensure(bool(items), "continuation cursor makes no progress")
    if "total_count" in value:
        ensure(value["total_count"] >= len(items), "total count is smaller than the page")
        if value["next_cursor"] is not None:
            ensure(value["total_count"] > len(items), "continuation cursor exceeds total count")
        if request and "cursor" not in request and value["next_cursor"] is None:
            ensure(value["total_count"] == len(items), "first terminal page silently truncates results")
    if request and "page_size" in request:
        ensure(len(items) <= request["page_size"], "reply exceeds requested page size")
    if "limits" in context:
        limit = context["limits"]
        ensure(len(items) <= (request or {}).get("page_size", limit["default_page_size"]), "reply exceeds effective page size")
        if ceiling_binds:
            ensure(len(items) <= limit["max_page_size"], "reply exceeds advertised page ceiling")

    if file == "list-components.response.schema.json":
        for item in items:
            entity(item)
            if request:
                ensure(item["entity"]["kind"] in request.get("kinds", ["internal_port" if request.get("no_connect") is True else "device"]), "entity kind falls outside the requested filter")
        keys = [canonical(identity(item["entity"])) for item in items]
    elif file == "list-dependencies.response.schema.json":
        for item in items:
            dependency(item)
        keys = [canonical(dependency_identity(item)) for item in items]
    elif file == "connections.response.schema.json":
        if request:
            ensure(identity(value["entity"]) == identity(request["entity"]), "connections returned a different subject")
        for item in items:
            relation(item)
            ensure(incident(item, value["entity"], (request or {}).get("direction", "both")), "relation is not incident in the requested direction")
        keys = [canonical(relation_identity(item)) for item in items]
    elif file == "validate.response.schema.json":
        totals = value["totals"]
        ensure(totals["total"] == sum(totals[key] for key in ("passed", "failed_errors", "failed_warnings", "failed_informational")), "validation totals do not reconcile")
        if value["authority"]["policy"] == "require_checked" and value["source"]["kind"] != "system_model":
            ensure(value["verdict"] == "unsupported", "raw non-intent input has unsupported checked-proof scope")
        if request:
            ensure(value["authority"]["policy"] == request["policy"], "validation used a different authority policy")
        if value["verdict"] == "valid":
            ensure(totals["failed_errors"] == 0 and value["authority"]["policy_satisfied"], "valid verdict conflicts with errors or authority")
        elif value["verdict"] == "invalid":
            ensure(totals["failed_errors"] > 0 or not value["authority"]["policy_satisfied"], "invalid verdict has no failing errors or authority")
        else:
            ensure(bool(value.get("reason")), "unsupported verdict lacks a reason")
        visible = dict.fromkeys(("passed", "failed_errors", "failed_warnings", "failed_informational"), 0)
        failed = {"error": "failed_errors", "warning": "failed_warnings", "info": "failed_informational"}
        for item in items:
            bucket = "passed" if item["passed"] else failed[item["severity"]]
            if item["passed"]:
                ensure(item["severity"] == "info", "passed check has a failing severity")
            visible[bucket] += item["occurrences"]
            for entry in item["source_refs"]:
                source(entry)
            for origin in item.get("producer_origins", []):
                for entry in origin["evidence"]:
                    evidence(entry)
                evidence_index(origin["origin"], origin["evidence"])
        ensure(all(visible[key] <= totals[key] for key in visible), "visible finding counts exceed the exact report ledger")
        if "total_count" in value:
            ensure(value["total_count"] <= totals["total"], "finding row count exceeds logical check count")
        keys = [item["sequence"] for item in items]
    else:
        raise ValueError(f"missing semantic validation for {file}")
    if file == "list-components.response.schema.json":
        order = [entity_order_key(item["entity"]) for item in items]
    elif file == "connections.response.schema.json":
        order = [relation_order_key(relation_identity(item)) for item in items]
    else:
        order = keys
    ensure(order == sorted(order), "page does not preserve canonical ordering")
    ensure(len(set(keys)) == len(keys), "page repeats a canonical identity")
    return errors
