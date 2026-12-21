"""Independent semantic oracle for the partial memdev v1 wire contract.

Call only after JSON Schema validation. No source execution, filesystem lookup,
hardware resolution, or live freshness claim is made by this module.
"""

FIELDS = ("target_role", "memory_role", "access", "objective")
RANK = {"file": 0, "symbol": 1, "parameter": 2}
ROLE_CODES = {"missing_role": "ROLE_MISSING", "missing_entity": "ENTITY_MISSING",
              "wrong_kind": "ROLE_KIND_MISMATCH", "not_modeled": "INTERNAL_TOPOLOGY_NOT_MODELED"}


def scope_key(scope):
    return (RANK[scope["kind"]], scope.get("symbol", ""), scope.get("parameter", ""))


def scope_order(scope):
    span = scope.get("span", {"start": 0, "end": 0})
    return (span["start"], span["end"], *scope_key(scope))


def declaration_order(declaration):
    return (RANK[declaration["scope"]["kind"]], declaration["id"].encode("utf-8"))


def span_key(value):
    return tuple(value[k] for k in ("unit", "start", "end")) if value else None


def applicable(parent, child):
    if parent["kind"] == "file":
        return True
    if child["kind"] == "file" or parent["symbol"] != child["symbol"]:
        return False
    if parent["kind"] == "parameter" and scope_key(parent) != scope_key(child):
        return False
    return parent["span"]["start"] <= child["span"]["start"] <= child["span"]["end"] <= parent["span"]["end"]


def intersects(span, selection):
    if selection["start"] == selection["end"]:
        return span["start"] <= selection["start"] < span["end"]
    return span["start"] < selection["end"] and selection["start"] < span["end"]


def declaration_core(declaration):
    """Known identity-bearing fields; future output additions do not change them."""
    scope, origin = declaration["scope"], declaration["origin"]
    location = origin["location"]
    return (
        declaration["id"], scope_key(scope),
        tuple(scope.get("span", {}).get(k) for k in ("unit", "start", "end")),
        origin["kind"], origin.get("binding_id"),
        tuple(origin.get("adapter", {}).get(k) for k in ("name", "version")),
        location["uri"], location["sha256"],
        tuple(location.get("span", {}).get(k) for k in ("unit", "start", "end")),
        tuple(location.get("selector", {}).get(k) for k in ("collection", "index")),
        tuple(declaration["intent"].get(field) for field in FIELDS),
    )


def semantic_errors(value, reference, context=None):
    context = context or {}
    errors = []

    def require(condition, message):
        if not condition:
            errors.append(message)

    def span(item, length=None):
        require(item["start"] <= item["end"], "reversed UTF-16 span")
        if length is not None:
            require(item["end"] <= length, "span exceeds source UTF-16 length")

    def location(item, revision=None, length=None):
        if revision:
            require((item["uri"], item["sha256"]) == (revision["uri"], revision["sha256"]), "location differs from exact parent revision")
        if "span" in item:
            span(item["span"], length)

    def diagnostics(items, revisions=None):
        require(len({item["id"] for item in items}) == len(items), "duplicate diagnostic IDs")
        for item in items:
            if "location" in item:
                loc = item["location"]
                if revisions is None:
                    location(loc)
                else:
                    revision = revisions.get(loc["uri"])
                    require(revision is not None, "diagnostic location is outside manifest/source revisions")
                    location(loc, revision, revision.get("utf16_length") if revision else None)

    def limits(item):
        require(item["default_page_size"] <= item["max_page_size"], "default page exceeds maximum")

    def relative_file(path):
        parts = path.split("/")
        require(all(parts) and parts[-1] not in {".", ".."}, "relative file path has an empty or directory-only final segment")

    def declaration(item, source=None, manifest=None):
        scope, origin = item["scope"], item["origin"]
        if "span" in scope:
            span(scope["span"], source.get("utf16_length") if source else None)
            require(scope["span"]["start"] < scope["span"]["end"], "symbol/parameter scope is empty")
        if origin["kind"] == "manifest":
            require(scope["kind"] != "parameter", "v1 manifest does not declare parameter scopes")
            location(origin["location"], manifest)
        else:
            require(scope["kind"] != "file", "v1 annotations require a symbol or parameter")
            location(origin["location"], source, source.get("utf16_length") if source else None)

    def scope_context(item, source=None, manifest=None, revisions=None, coverage=None):
        scope = item["scope"]
        if "span" in scope:
            span(scope["span"], source.get("utf16_length") if source else None)
            require(scope["span"]["start"] < scope["span"]["end"], "symbol/parameter scope is empty")
        declarations = item["declarations"]
        ids = [d["id"] for d in declarations]
        require(len(set(ids)) == len(ids), "duplicate declaration IDs within scope")
        require(declarations == sorted(declarations, key=declaration_order), "declarations are not in specificity/UTF-8 ID order")
        for d in declarations:
            declaration(d, source, manifest)
            require(applicable(d["scope"], scope), "declaration does not apply to this exact scope")
            if scope_key(d["scope"]) == scope_key(scope) and "span" in scope:
                require(span_key(d["scope"]["span"]) == span_key(scope["span"]), "same scope identity has conflicting span")
        diagnostics(item["diagnostics"], revisions)
        by_diagnostic = {d["id"]: d for d in item["diagnostics"]}
        for d in item["diagnostics"]:
            require(set(d.get("declaration_ids", [])) <= set(ids), "diagnostic references an absent declaration")
        conflicts = {}
        for field in FIELDS:
            candidates = [d for d in declarations if field in d["intent"]]
            winners = []
            if candidates:
                rank = max(RANK[d["scope"]["kind"]] for d in candidates)
                winners = [d for d in candidates if RANK[d["scope"]["kind"]] == rank]
            values = {d["intent"][field] for d in winners}
            if len(values) > 1:
                conflicts[field] = {d["id"] for d in winners}
                require(field not in item["effective"], "conflicting field must be omitted, without falling back")
            elif values:
                require(item["effective"].get(field) == next(iter(values)), "effective intent differs from most-specific declaration")
                require(item["field_sources"].get(field) == [d["id"] for d in winners], "effective field lacks exact winning declarations")
            else:
                require(field not in item["effective"], "effective field has no declaration")
            if len(values) != 1:
                require(field not in item["field_sources"], "omitted field retains effective provenance")
        conflict_diags = [d for d in item["diagnostics"] if d["code"] == "INTENT_CONFLICT"]
        require(len(conflict_diags) == len(conflicts), "missing/extra conflict diagnostic")
        for d in conflict_diags:
            require(d.get("field") in conflicts and set(d.get("declaration_ids", [])) == conflicts.get(d.get("field")), "conflict diagnostic has wrong field/declarations")
            require(d["severity"] == "error", "intent conflict requires error severity")
        for field in ("target_role", "memory_role"):
            role = item["effective"].get(field)
            binding = item["role_bindings"].get(field)
            require((role is None) == (binding is None), "role resolution must exist exactly for effective role fields")
            if role is None or binding is None:
                continue
            require(binding["role"] == role, "resolved role differs from effective declared role")
            if binding["state"] == "unresolved":
                diagnostic = by_diagnostic.get(binding["diagnostic_id"], {})
                require(diagnostic.get("code") == ROLE_CODES[binding["reason"]] and diagnostic.get("field") == field, "unresolved role lacks its matching diagnostic")
            else:
                entity = binding["entity"]
                compatible = (
                    (field == "target_role" and ((entity["kind"] == "device" and binding.get("node_kind") == "compute") or
                     (entity["kind"] == "internal_component" and binding.get("component_kind") in {"cpu", "gpu", "core", "cpu_package", "gpu_package"}))) or
                    (field == "memory_role" and entity["kind"] == "internal_component" and binding.get("component_kind") in {"memory", "memory_module", "memory_chip"})
                )
                require(compatible, "resolved entity kind is incompatible with role use")
                if coverage and entity["kind"] == "internal_component":
                    require(coverage["internal_topology"] == "modeled", "resolved internal role contradicts absent internal topology")
                for source_ref in binding["source_refs"]:
                    if "span" in source_ref:
                        span(source_ref["span"])

    stem, _, definition = reference.partition("#/$defs/")
    if stem == "common.schema.json":
        if definition in {"Span", "InputSpan"}:
            span(value)
        elif definition == "Location":
            location(value)
        elif definition == "Scope" and "span" in value:
            span(value["span"])
            require(value["span"]["start"] < value["span"]["end"], "empty scope")
        elif definition == "Limits":
            limits(value)
        elif definition == "RelativeFilePath":
            relative_file(value)
    elif stem == "manifest.schema.json":
        require(value["default_profile"] in value["profiles"], "default profile does not exist")
        bindings = value.get("bindings", [])
        require(len({b["id"] for b in bindings}) == len(bindings), "binding IDs must be unique")
        for profile in value["profiles"].values():
            relative_file(profile["machine"])
        for binding in bindings:
            relative_file(binding["source"]["file"])
        # Missing/wrong-kind roles are resolvable project diagnostics, not JSON
        # shape errors. The selected profile and native snapshot decide them.
    elif stem == "intent.schema.json":
        if definition == "Declaration":
            declaration(value)
        elif not definition or definition == "ScopeContext":
            scope_context(value)
    elif stem == "code-context.request.schema.json":
        if "range" in value:
            span(value["range"])
        if "limits" in context and "page_size" in value:
            require(value["page_size"] <= context["limits"]["max_page_size"], "requested page exceeds configured maximum")
    elif stem == "code-context.response.schema.json":
        request = context.get("request", {})
        if value["status"] == "error":
            error = value["error"]
            diagnostics(error["diagnostics"])
            for field in ("source_uri", "profile"):
                if field in request and field in error:
                    require(error[field] == request[field], "error has contradictory request provenance")
            return errors
        data, page = value["context"], value["page"]
        source, manifest = data["source"], data["manifest"]
        revisions = {manifest["uri"]: manifest, source["uri"]: source}
        require(source["uri"] != manifest["uri"], "source and manifest must be different files")
        limits(value["limits"])
        if "limits" in context:
            require(all(value["limits"][key] == context["limits"][key] for key in ("default_page_size", "max_page_size", "max_payload_bytes")), "response limits differ from configured limits")
        for request_field, actual in (("source_uri", source["uri"]), ("expected_source_sha256", source["sha256"]), ("profile", data["profile"])):
            if request_field in request:
                require(request[request_field] == actual, "response differs from requested source revision/profile")
        if "request" in context:
            require(span_key(data["range"]) == span_key(request.get("range")), "response range differs from request")
        if data["range"] is not None:
            span(data["range"], source["utf16_length"])
        if data["machine_source"]["kind"] != "intent":
            require(data["authority"]["evidence_level"] != "checked", "raw machine inputs cannot claim checked intent authority")
        diagnostics(data["diagnostics"], revisions)
        require(data["file_context"]["scope"]["kind"] == "file", "file context has non-file scope")
        scopes = data["scopes"]
        require(all(s["scope"]["kind"] != "file" for s in scopes), "file scope must not appear in paginated scopes")
        keys = [scope_key(s["scope"]) for s in scopes]
        require(len(set(keys)) == len(keys), "duplicate scope identity")
        require(scopes == sorted(scopes, key=lambda s: scope_order(s["scope"])), "scopes are not in source order")
        declarations_by_id = {}
        declarations_in_page = {}
        file_declarations = {d["id"]: declaration_core(d) for d in data["file_context"]["declarations"]}
        for item in [data["file_context"], *scopes]:
            scope_context(item, source, manifest, revisions, data["coverage"])
            file_inputs = {d["id"]: declaration_core(d) for d in item["declarations"] if d["scope"]["kind"] == "file"}
            require(file_inputs == file_declarations, "scope omits/changes inherited file declarations")
            for d in item["declarations"]:
                previous = declarations_by_id.setdefault(d["id"], declaration_core(d))
                declarations_in_page[d["id"]] = d
                require(previous == declaration_core(d), "same declaration ID has inconsistent contents")
                if d["origin"]["kind"] == "annotation":
                    require(data["extraction"]["state"] == "supported", "unavailable/failed extraction leaks annotation declarations")
                    require(all(d["origin"]["adapter"][key] == data["extraction"].get("adapter", {}).get(key) for key in ("name", "version")), "annotation adapter differs from extraction adapter")
            if item is not data["file_context"] and data["range"] is not None:
                require(intersects(item["scope"]["span"], data["range"]), "scope does not intersect requested selection")
        for item in [data["file_context"], *scopes]:
            actual_ids = {d["id"] for d in item["declarations"]}
            known_applicable = {d["id"] for d in declarations_in_page.values() if applicable(d["scope"], item["scope"])}
            require(known_applicable <= actual_ids, "scope omits an applicable declaration present elsewhere in this page")
        if data["extraction"]["state"] != "supported":
            require(not scopes, "unavailable/failed extraction must return only file context")
        if data["extraction"]["state"] == "parse_error":
            require(any(d["code"] == "SOURCE_PARSE_ERROR" and d.get("location", {}).get("uri") == source["uri"] for d in data["diagnostics"]), "parse error lacks a current source diagnostic")
        count = len(scopes)
        require(page["returned_count"] == count, "page count differs from scope count")
        require(page["total_count"] >= count, "page total below returned count")
        maximum = request.get("page_size", value["limits"]["default_page_size"])
        require(maximum <= value["limits"]["max_page_size"], "request exceeds advertised page maximum")
        require(count <= maximum, "response exceeds requested/default page size")
        if page["next_cursor"] is not None:
            require(count > 0 and page["total_count"] > count, "continuation must make progress and leave remaining scopes")
            require(page["next_cursor"] != request.get("cursor"), "continuation cursor did not advance")
        elif not request.get("cursor"):
            require(page["total_count"] == count, "first terminal page hides scopes")
    return errors
