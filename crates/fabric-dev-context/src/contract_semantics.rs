//! Machine message invariants after schema validation; no native membership or
//! source freshness is inferred by this layer.

use serde_json::{json, Value};
use std::collections::BTreeSet;

fn items(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or(&[])
}
fn count(value: &Value) -> u64 {
    // The schema has already proved this is an exact integer in the safe range.
    value
        .as_u64()
        .unwrap_or_else(|| value.as_f64().expect("schema validated count") as u64)
}
fn text(value: &Value) -> &str {
    value.as_str().expect("schema validated string")
}
fn has(value: &Value, key: &str) -> bool {
    value.get(key).is_some()
}
pub(crate) fn identity(entity: &Value) -> Value {
    let fields: &[&str] = match text(&entity["kind"]) {
        "device" | "panel" | "rack_equipment" | "rack" => &["path"],
        "panel_port" => &["panel_path", "bank", "path"],
        "fabric_port" => &["device_path", "bank", "path"],
        "internal_component" => &["owner_path", "component_id"],
        "internal_port" => &["owner_path", "component_id", "port"],
        "cable" | "service_resource" => &["id"],
        "reachability_domain" => &["name"],
        _ => unreachable!("schema validated entity kind"),
    };
    let mut result = json!({"kind": entity["kind"]});
    for field in fields {
        result[*field] = entity[*field].clone();
    }
    if entity["kind"] == "service_resource" {
        result["scope"] = json!({"kind": entity["scope"]["kind"]});
        if entity["scope"]["kind"] == "internal" {
            result["scope"]["owner_path"] = entity["scope"]["owner_path"].clone();
        }
    }
    result
}
pub(crate) fn relation_identity(item: &Value) -> Value {
    if item["kind"] == "fabric_binding" {
        json!({"kind": item["kind"], "owner_path": item["owner_path"], "internal": identity(&item["internal"]), "fabric_port": identity(&item["fabric_port"])})
    } else {
        let mut result = json!({"kind": item["kind"], "id": item["id"]});
        if item["kind"] == "internal_link" {
            result["owner_path"] = item["owner_path"].clone();
        }
        result
    }
}
fn endpoint_matches(endpoint: &Value, subject: &Value) -> bool {
    if identity(endpoint) == identity(subject) {
        return true;
    }
    if subject["kind"] == "internal_component" && endpoint["kind"] == "internal_port" {
        return endpoint["owner_path"] == subject["owner_path"]
            && endpoint["component_id"] == subject["component_id"];
    }
    if subject["kind"] == "panel" && endpoint["kind"] == "panel_port" {
        return endpoint["panel_path"] == subject["path"];
    }
    if subject["kind"] == "device" {
        if endpoint["kind"] == "fabric_port" {
            return endpoint["device_path"] == subject["path"];
        }
        if ["internal_component", "internal_port"].contains(&text(&endpoint["kind"])) {
            return endpoint["owner_path"] == subject["path"];
        }
    }
    false
}
/// Every resolved port of a cable_assembly's terminals.
fn assembly_ports(item: &Value) -> impl Iterator<Item = &Value> {
    items(&item["terminals"])
        .iter()
        .flat_map(|terminal| {
            std::iter::once(&terminal["bind_port"]).chain(items(&terminal["lane_ports"]).iter())
        })
        .filter(|port| port.is_object())
}

/// The assembly cable, its member cables and its splice segments.
fn assembly_cables(item: &Value) -> impl Iterator<Item = &Value> {
    std::iter::once(&item["id"])
        .chain(items(&item["member_cable_ids"]).iter())
        .chain(
            items(&item["terminals"])
                .iter()
                .map(|terminal| &terminal["segment_cable_id"])
                .filter(|id| id.is_string()),
        )
}

pub(crate) fn incident(item: &Value, subject: &Value, direction: &str) -> bool {
    if subject["kind"] == "cable" {
        return (item["kind"] == "physical_cable" && item["id"] == subject["id"])
            || (item["kind"] == "fabric_link"
                && items(&item["segment_cable_ids"]).contains(&subject["id"]))
            || (item["kind"] == "cable_assembly"
                && assembly_cables(item).any(|id| *id == subject["id"]));
    }
    if subject["kind"] == "service_resource" {
        return items(&item["resources"])
            .iter()
            .any(|resource| identity(resource) == identity(subject));
    }
    if item["kind"] == "fabric_binding" {
        return ["internal", "fabric_port"]
            .iter()
            .any(|key| endpoint_matches(&item[*key], subject));
    }
    if item["kind"] == "physical_cable" {
        return ["connector_a", "connector_b"].iter().any(|key| {
            !item[*key]["port"].is_null() && endpoint_matches(&item[*key]["port"], subject)
        });
    }
    if item["kind"] == "cable_assembly" {
        return assembly_ports(item).any(|port| endpoint_matches(port, subject));
    }
    let incoming = endpoint_matches(&item["to"], subject);
    let outgoing = endpoint_matches(&item["from"], subject);
    if item["direction"] == "directed" {
        (direction != "outgoing" && incoming) || (direction != "incoming" && outgoing)
    } else {
        incoming || outgoing
    }
}
pub(crate) fn canonical(value: &Value) -> String {
    match value {
        Value::Object(fields) => {
            let mut fields: Vec<_> = fields.iter().collect();
            fields.sort_by_key(|(key, _)| *key);
            format!(
                "{{{}}}",
                fields
                    .into_iter()
                    .map(|(key, item)| format!(
                        "{}:{}",
                        serde_json::to_string(key).unwrap(),
                        canonical(item)
                    ))
                    .collect::<Vec<_>>()
                    .join(",")
            )
        }
        Value::Array(values) => format!(
            "[{}]",
            values.iter().map(canonical).collect::<Vec<_>>().join(",")
        ),
        _ => value.to_string(),
    }
}

#[derive(Default)]
struct Checks {
    errors: Vec<String>,
}
impl Checks {
    fn ensure(&mut self, valid: bool, message: &str) {
        if !valid && self.errors.len() < 16 {
            self.errors.push(message.to_owned());
        }
    }
    fn span(&mut self, value: &Value) {
        self.ensure(
            count(&value["end"]) >= count(&value["start"]),
            "source span end precedes its start",
        );
    }
    fn source(&mut self, value: &Value) {
        if let Some(span) = value.get("span") {
            self.span(span);
        }
    }
    fn evidence(&mut self, value: &Value) {
        for source in items(&value["source_refs"]) {
            self.source(source);
        }
    }
    /// A record's evidence index names an entry of that record's `evidence`.
    fn evidence_index(&mut self, value: &Value, evidence: &Value) {
        self.ensure(
            count(&value["evidence_index"]) < items(evidence).len() as u64,
            "evidence index is outside the record's evidence",
        );
    }
    fn property(&mut self, value: &Value, evidence: &Value) {
        // A stand_in value names the evidence for where it was authored.
        if value["state"] == "known" || value["state"] == "stand_in" {
            self.evidence_index(value, evidence);
        }
    }
    fn entity(&mut self, value: &Value, detail: bool) {
        if !detail {
            for source in items(&value["source_refs"]) {
                self.source(source);
            }
            return;
        }
        for entry in items(&value["evidence"]) {
            self.evidence(entry);
        }
        for property in value["properties"].as_object().unwrap().values() {
            self.property(property, &value["evidence"]);
        }
        if has(value, "producer_origin") {
            self.evidence_index(&value["producer_origin"], &value["evidence"]);
        }
    }
    fn limits(&mut self, value: &Value) {
        self.ensure(
            count(&value["default_page_size"]) <= count(&value["max_page_size"]),
            "default page size exceeds its ceiling",
        );
    }
    fn dependency(&mut self, value: &Value) {
        if value["kind"] == "directory_entry" {
            let name = text(&value["name"]);
            self.ensure(
                ![".", ".."].contains(&name) && !name.contains(['/', '\0']),
                "directory member name is not a single entry",
            );
        }
    }
    fn relation(&mut self, item: &Value) {
        self.evidence(&item["evidence"]);
        let resources = items(&item["resources"]);
        match text(&item["kind"]) {
            "internal_link" => {
                self.ensure(
                    ["from", "to"]
                        .iter()
                        .all(|key| item[*key]["owner_path"] == item["owner_path"]),
                    "internal link endpoints have a different owner",
                );
                self.ensure(
                    resources
                        .iter()
                        .all(|resource| resource["scope"]["owner_path"] == item["owner_path"]),
                    "internal resource scope differs from link owner",
                );
            }
            "fabric_binding" => self.ensure(
                item["internal"]["owner_path"] == item["owner_path"],
                "binding internal endpoint has a different owner",
            ),
            "fabric_transit" => self.ensure(
                item["from"]["device_path"] == item["to"]["device_path"],
                "transit endpoints are on different devices",
            ),
            "physical_cable" => self.ensure(
                item["connector_a"]["id"] != item["connector_b"]["id"],
                "physical cable repeats one connector",
            ),
            "cable_assembly" => {
                let terminals = items(&item["terminals"]);
                self.ensure(
                    terminals
                        .iter()
                        .map(|terminal| text(&terminal["id"]))
                        .collect::<BTreeSet<_>>()
                        .len()
                        == terminals.len(),
                    "cable assembly repeats a terminal ID",
                );
                // A branch's common lane names the common terminal's lane at that index.
                let common_paths: Option<&[Value]> = terminals
                    .iter()
                    .find(|t| t["role"] == "common" && t["state"] == "mated")
                    .map(|t| items(&t["lane_port_paths"]));
                for lane in terminals.iter().filter_map(|t| t.get("common_lane")) {
                    let index = lane["index"].as_u64().map(|index| index as usize);
                    let path = &lane["lane_port_path"];
                    self.ensure(
                        match (common_paths, index) {
                            (Some(paths), Some(index)) => {
                                index < paths.len()
                                    && (path.is_null() || paths.get(index) == Some(path))
                            }
                            (None, _) => path.is_null(),
                            _ => false,
                        },
                        "cable assembly branch names a common lane that the common terminal does not have",
                    );
                }
                for terminal in terminals.iter().filter(|t| t["state"] == "mated") {
                    let lanes = items(&terminal["lane_ports"]);
                    let paths = items(&terminal["lane_port_paths"]);
                    self.ensure(
                        lanes.len() == paths.len(),
                        "cable assembly terminal lane port paths differ in length from its lane ports",
                    );
                    // A resolved port is the port at its authored path: a device port by its
                    // `path`, a terminal of a part (a carrier's face, RT-ARCH-956) by the vertex
                    // path of its internal port, `{owner_path}/{component_id}/{port}`.
                    let resolved = |port: &Value, path: &Value| {
                        port.is_null()
                            || port["path"] == *path
                            || (port["kind"] == "internal_port"
                                && json!(format!(
                                    "{}/{}",
                                    fabric_model::internal_graph::component_path(
                                        text(&port["owner_path"]),
                                        text(&port["component_id"])
                                    ),
                                    fabric_model::identifier_escape::escape(text(&port["port"]))
                                )) == *path)
                    };
                    self.ensure(
                        resolved(&terminal["bind_port"], &terminal["bind_port_path"])
                            && lanes
                                .iter()
                                .zip(paths)
                                .all(|(port, path)| resolved(port, path)),
                        "cable assembly terminal resolves a port other than its authored path",
                    );
                }
            }
            _ => {}
        }
        if [
            "internal_link",
            "fabric_link",
            "fabric_transit",
            "logical_internal_link",
        ]
        .contains(&text(&item["kind"]))
        {
            self.ensure(
                identity(&item["from"]) != identity(&item["to"]),
                "relation joins an endpoint to itself",
            );
        }
        self.ensure(
            resources
                .iter()
                .map(|resource| canonical(&identity(resource)))
                .collect::<BTreeSet<_>>()
                .len()
                == resources.len(),
            "duplicate resource identity",
        );
    }
}

#[derive(Eq, PartialEq, Ord, PartialOrd)]
enum PageKey {
    Identity(String),
    Sequence(u64),
}

pub(crate) fn validate(
    value: &Value,
    reference: &str,
    request: Option<&Value>,
    limits: Option<&Value>,
    resource_policy: crate::resource_policy::ResourcePolicy,
) -> Vec<String> {
    let mut checks = Checks::default();
    let c = &mut checks;
    let (file, definition) = reference.split_once("#/$defs/").unwrap_or((reference, ""));
    if file == "common.schema.json" {
        match definition {
            "SourceSpan" => c.span(value),
            "SourceReference" | "DiagnosticLocation" => c.source(value),
            "Limits" => c.limits(value),
            "Evidence" => c.evidence(value),
            "Diagnostic" => {
                if has(value, "source") {
                    c.source(&value["source"]);
                }
            }
            "ErrorResult" => {
                return validate(
                    value,
                    "resolve.response.schema.json",
                    request,
                    limits,
                    resource_policy,
                )
            }
            // A property names an entry of its record's evidence; the record's
            // check (EntityDetail) proves the index, so none exists alone.
            name if name.ends_with("Property") => {}
            _ => {}
        }
        return checks.errors;
    }
    // Target documents have no cross-field rules beyond their schemas.
    if file == "entity-ref.schema.json" || file.starts_with("target-") {
        return checks.errors;
    }
    if file == "entity.schema.json" {
        if ["", "EntitySummary", "EntityDetail"].contains(&definition) {
            c.entity(value, definition != "EntitySummary");
        }
        return checks.errors;
    }
    if file == "relation.schema.json" {
        c.relation(value);
        return checks.errors;
    }
    if file == "dependency.schema.json" {
        c.dependency(value);
        return checks.errors;
    }
    if file.ends_with(".request.schema.json") {
        if let (Some(size), Some(limits)) = (value.get("page_size"), limits) {
            if resource_policy == crate::resource_policy::ResourcePolicy::Enforced {
                c.ensure(
                    count(size) <= count(&limits["max_page_size"]),
                    "requested page exceeds advertised limit",
                );
            }
        }
        return checks.errors;
    }
    if value["status"] == "error" {
        for diagnostic in items(&value["error"]["diagnostics"]) {
            if has(diagnostic, "source") {
                c.source(&diagnostic["source"]);
            }
        }
        for changed in items(&value["error"]["changed_sources"]) {
            c.ensure(
                !(changed["change"] == "removed" && has(changed, "current_sha256")),
                "removed source has a current digest",
            );
            c.ensure(
                !(changed["change"] == "added" && has(changed, "previous_sha256")),
                "added source has a previous digest",
            );
        }
        if let Some(snapshot) = request.and_then(|r| r.get("snapshot")) {
            if let Some(actual) = value["request"].get("snapshot") {
                c.ensure(
                    ["session_id", "snapshot_id", "fingerprint"]
                        .iter()
                        .all(|key| actual[*key] == snapshot[*key]),
                    "error provenance identifies another snapshot",
                );
            }
        }
        return checks.errors;
    }
    if file == "capabilities.response.schema.json" {
        c.limits(&value["limits"]);
        c.ensure(
            items(&value["input_formats"])
                .iter()
                .any(|item| item["kind"] == "system_model")
                == value["features"]["native_system_model"].as_bool().unwrap(),
            "native system-model capability disagrees with supported formats",
        );
        return checks.errors;
    }
    if let Some(snapshot) = request.and_then(|r| r.get("snapshot")) {
        c.ensure(
            ["session_id", "snapshot_id", "fingerprint"]
                .iter()
                .all(|key| value["snapshot"][*key] == snapshot[*key]),
            "reply identifies another snapshot",
        );
    }
    if value["authority"]["evidence_level"] == "checked" {
        c.ensure(
            value["source"]["kind"] == "system_model",
            "raw source cannot claim checked intent authority",
        );
    }
    if file == "resolve.response.schema.json" {
        if let Some(expected) = request.and_then(|r| r.get("expected_source_sha256")) {
            c.ensure(
                value["source"]["sha256"] == *expected,
                "resolve ignored expected source digest",
            );
        }
        if value["coverage"]["internal_topology"] == "not_modeled" {
            c.ensure(
                count(&value["summary"]["internal_components"]) == 0,
                "unmodeled internals cannot contain indexed components",
            );
        }
        return checks.errors;
    }
    if file == "inspect.response.schema.json" {
        c.entity(&value["detail"], true);
        if let Some(request) = request {
            c.ensure(
                identity(&value["detail"]["entity"]) == identity(&request["entity"]),
                "inspect returned a different entity",
            );
        }
        return checks.errors;
    }
    if file == "release.response.schema.json" {
        return checks.errors;
    }
    let rows = items(&value["items"]);
    let size = rows.len() as u64;
    c.ensure(
        count(&value["returned_count"]) == size,
        "returned count does not match page length",
    );
    if !value["next_cursor"].is_null() {
        c.ensure(size > 0, "continuation cursor makes no progress");
    }
    if let Some(total) = value.get("total_count") {
        c.ensure(count(total) >= size, "total count is smaller than the page");
        if !value["next_cursor"].is_null() {
            c.ensure(count(total) > size, "continuation exceeds total count");
        }
        if request.is_some_and(|r| !has(r, "cursor")) && value["next_cursor"].is_null() {
            c.ensure(
                count(total) == size,
                "first terminal page silently truncates results",
            );
        }
    }
    if let Some(requested_size) = request.and_then(|r| r.get("page_size")) {
        c.ensure(
            size <= count(requested_size),
            "reply exceeds requested page size",
        );
    }
    if let Some(limits) = limits {
        let effective = request
            .and_then(|r| r.get("page_size"))
            .unwrap_or(&limits["default_page_size"]);
        c.ensure(
            size <= count(effective),
            "reply exceeds effective page size",
        );
        if resource_policy == crate::resource_policy::ResourcePolicy::Enforced {
            c.ensure(
                size <= count(&limits["max_page_size"]),
                "reply exceeds advertised page ceiling",
            );
        }
    }
    let keys: Vec<PageKey> = match file {
        "list-components.response.schema.json" => rows.iter().map(|item| {
            c.entity(item, false);
            if let Some(request) = request {
                let default_kind = if request.get("no_connect") == Some(&json!(true)) { "internal_port" } else { "device" };
                c.ensure(request.get("kinds").map_or(item["entity"]["kind"] == default_kind, |kinds| items(kinds).contains(&item["entity"]["kind"])), "entity kind falls outside requested filter");
            }
            PageKey::Identity(canonical(&identity(&item["entity"])))
        }).collect(),
        "list-dependencies.response.schema.json" => rows.iter().map(|item| {
            c.dependency(item);
            let identity = if item["kind"] == "directory_entry" { json!({"kind": item["kind"], "directory_uri": item["directory_uri"], "name": item["name"]}) }
                else { json!({"kind": item["kind"], "uri": item["uri"]}) };
            PageKey::Identity(canonical(&identity))
        }).collect(),
        "connections.response.schema.json" => {
            if let Some(request) = request { c.ensure(identity(&value["entity"]) == identity(&request["entity"]), "connections returned a different subject"); }
            rows.iter().map(|item| {
                c.relation(item);
                c.ensure(incident(item, &value["entity"], request.and_then(|r| r["direction"].as_str()).unwrap_or("both")), "relation is not incident in requested direction");
                PageKey::Identity(canonical(&relation_identity(item)))
            }).collect()
        }
        "validate.response.schema.json" => {
            let totals = &value["totals"];
            let buckets = ["passed", "failed_errors", "failed_warnings", "failed_informational"];
            c.ensure(count(&totals["total"]) as u128 == buckets.iter().map(|key| count(&totals[*key]) as u128).sum::<u128>(), "validation totals do not reconcile");
            if value["authority"]["policy"] == "require_checked" && value["source"]["kind"] != "system_model" { c.ensure(value["verdict"] == "unsupported", "raw non-intent input has unsupported checked-proof scope"); }
            if let Some(request) = request { c.ensure(value["authority"]["policy"] == request["policy"], "validation used a different authority policy"); }
            match text(&value["verdict"]) {
                "valid" => c.ensure(count(&totals["failed_errors"]) == 0 && value["authority"]["policy_satisfied"] == true, "valid verdict conflicts with errors or authority"),
                "invalid" => c.ensure(count(&totals["failed_errors"]) > 0 || value["authority"]["policy_satisfied"] == false, "invalid verdict has no failing errors or authority"),
                _ => c.ensure(value["reason"].as_str().is_some_and(|reason| !reason.is_empty()), "unsupported verdict lacks a reason"),
            }
            let mut visible = [0u128; 4];
            let keys = rows.iter().map(|item| {
                let bucket = if item["passed"] == true {
                    c.ensure(item["severity"] == "info", "passed check has a failing severity"); 0
                } else { match text(&item["severity"]) { "error" => 1, "warning" => 2, _ => 3 } };
                visible[bucket] += count(&item["occurrences"]) as u128;
                for source in items(&item["source_refs"]) { c.source(source); }
                for origin in items(&item["producer_origins"]) {
                    for entry in items(&origin["evidence"]) { c.evidence(entry); }
                    c.evidence_index(&origin["origin"], &origin["evidence"]);
                }
                PageKey::Sequence(count(&item["sequence"]))
            }).collect();
            c.ensure(buckets.iter().enumerate().all(|(i, key)| visible[i] <= count(&totals[*key]) as u128), "visible findings exceed exact ledger");
            if let Some(total) = value.get("total_count") { c.ensure(count(total) <= count(&totals["total"]), "finding rows exceed logical checks"); }
            keys
        }
        _ => unreachable!("registered machine response"),
    };
    c.ensure(
        keys.windows(2)
            .all(|pair| match (file, &pair[0], &pair[1]) {
                (
                    "list-components.response.schema.json",
                    PageKey::Identity(a),
                    PageKey::Identity(b),
                ) => !crate::identity_order::compare_identities(a, b).is_gt(),
                (
                    "connections.response.schema.json",
                    PageKey::Identity(a),
                    PageKey::Identity(b),
                ) => !crate::identity_order::compare_relations(a, b).is_gt(),
                _ => pair[0] <= pair[1],
            }),
        "page does not preserve canonical ordering",
    );
    c.ensure(
        keys.iter().collect::<BTreeSet<_>>().len() == keys.len(),
        "page repeats a canonical identity",
    );
    checks.errors
}
