//! RT-ARCH-812 follow-up: the query contract lists declared no-connects and reachability domains
//! (a board's nets) in one request. `examples/designs/board-pads` declares two no-connect pads
//! and three nets; `examples/designs/dual-rail-clos` declares one domain per plane. Every
//! assertion names a fact; nothing compares saved output.

use crate::common;

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

/// Build `examples/designs/<project>` and send each `(operation, arguments)` to one
/// `target session`, with the session's snapshot added. Each answer is the whole response line.
fn ask(project: &str, requests: &[(&str, Value)]) -> Vec<Value> {
    let dir = tempfile::tempdir().unwrap();
    let graph = common::build(dir.path(), project);
    session(&graph, requests)
}

fn session(graph: &Path, requests: &[(&str, Value)]) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "session"])
        .arg(graph)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    let ready: Value = serde_json::from_str(&line).unwrap();
    let snapshot = ready["target"]["snapshot"].clone();
    let mut answers = Vec::new();
    for (id, (operation, arguments)) in requests.iter().enumerate() {
        let mut arguments = arguments.clone();
        if *operation != "export" {
            arguments["snapshot"] = snapshot.clone();
            arguments["contract_version"] = json!(1);
        }
        writeln!(
            input,
            "{}",
            json!({"protocol_version":1,"id":id + 1,"operation":operation,"arguments":arguments})
        )
        .unwrap();
        input.flush().unwrap();
        line.clear();
        output.read_line(&mut line).unwrap();
        answers.push(serde_json::from_str(&line).unwrap());
    }
    drop(input);
    assert!(child.wait().unwrap().success());
    answers
}

fn ok(response: &Value) -> &Value {
    assert_eq!(response["status"], "ok", "{response}");
    &response["result"]
}

fn pad(id: &str, port: &str) -> Value {
    json!({"kind":"internal_port","owner_path":"board","component_id":id,"port":port})
}

fn domain(name: &str) -> Value {
    json!({"kind":"reachability_domain","name":name})
}

#[test]
fn one_list_returns_exactly_the_declared_no_connect_pads() {
    let answers = ask(
        "board-pads",
        &[
            ("list", json!({"no_connect":true})),
            ("list", json!({"kinds":["internal_port"],"no_connect":true})),
            // The same pads, found the slow way: every pad of the QFN, inspected one by one.
            (
                "list",
                json!({"kinds":["internal_port"],"owner_path":"board"}),
            ),
        ],
    );
    let listed = ok(&answers[0]);
    let entities: Vec<&Value> = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| &item["entity"])
        .collect();
    assert_eq!(entities, [&pad("U1", "3"), &pad("U1", "4")]);
    assert_eq!(listed["total_count"], 2);
    assert!(listed["next_cursor"].is_null());
    // Naming the kind says the same thing.
    assert_eq!(ok(&answers[1])["items"], listed["items"]);
    // The unfiltered pad list is larger, and the declared ones are among it.
    let every = ok(&answers[2])["items"].as_array().unwrap().clone();
    assert!(every.len() > 2);
    for declared in &entities {
        assert!(every.iter().any(|item| item["entity"] == **declared));
    }
}

#[test]
fn the_listed_no_connects_are_the_pads_inspect_marks_and_no_others() {
    let answers = ask(
        "board-pads",
        &[("list", json!({"kinds":["internal_port"]}))],
    );
    let every: Vec<Value> = ok(&answers[0])["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["entity"].clone())
        .collect();
    let mut requests = vec![("list", json!({"no_connect":true}))];
    requests.extend(
        every
            .iter()
            .map(|entity| ("inspect", json!({"entity":entity}))),
    );
    let dir = tempfile::tempdir().unwrap();
    let graph = common::build(dir.path(), "board-pads");
    let answers = session(&graph, &requests);
    let listed: Vec<Value> = ok(&answers[0])["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["entity"].clone())
        .collect();
    let marked: Vec<Value> = every
        .iter()
        .zip(&answers[1..])
        .filter(|(_, answer)| {
            ok(answer)["detail"]["properties"]["no_connect"]["value"] == json!(true)
        })
        .map(|(entity, _)| entity.clone())
        .collect();
    assert_eq!(listed, marked);
}

#[test]
fn no_connect_pages_like_any_other_list() {
    let answers = ask(
        "board-pads",
        &[("list", json!({"no_connect":true,"page_size":1}))],
    );
    let first = ok(&answers[0]);
    assert_eq!(first["items"].as_array().unwrap().len(), 1);
    assert_eq!(first["items"][0]["entity"], pad("U1", "3"));
    let cursor = first["next_cursor"].clone();
    assert!(cursor.is_string(), "{first}");
    let answers = ask(
        "board-pads",
        &[
            ("list", json!({"no_connect":true,"page_size":1})),
            // A cursor of the filtered list is bound to its filter.
            ("list", json!({"page_size":1,"cursor":cursor})),
        ],
    );
    assert_eq!(answers[1]["status"], "error", "{}", answers[1]);
}

#[test]
fn no_connect_with_another_kind_is_refused_and_false_changes_nothing() {
    let answers = ask(
        "board-pads",
        &[
            ("list", json!({"no_connect":true,"kinds":["device"]})),
            (
                "list",
                json!({"no_connect":false,"kinds":["internal_component"]}),
            ),
            ("list", json!({"no_connect":false})),
            ("list", json!({})),
        ],
    );
    assert_eq!(answers[0]["status"], "error", "{}", answers[0]);
    assert_eq!(answers[0]["error"]["code"], "INVALID_ARGUMENT");
    assert!(ok(&answers[1])["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|item| item["entity"]["kind"] == "internal_component"));
    assert_eq!(ok(&answers[2])["items"], ok(&answers[3])["items"]);
}

#[test]
fn domains_list_with_names_and_counts_and_inspect_returns_the_members() {
    let answers = ask(
        "board-pads",
        &[
            ("list", json!({"kinds":["reachability_domain"]})),
            ("inspect", json!({"entity":domain("domain:net_GND")})),
            ("inspect", json!({"entity":domain("domain:net_SIG")})),
            ("inspect", json!({"entity":domain("net_GND")})),
            (
                "list",
                json!({"kinds":["reachability_domain"],"page_size":2}),
            ),
        ],
    );
    let listed = ok(&answers[0])["items"].as_array().unwrap().clone();
    let summary: Vec<(String, u64)> = listed
        .iter()
        .map(|item| {
            assert_eq!(item["entity"]["kind"], "reachability_domain");
            assert_eq!(item["label"], item["entity"]["name"]);
            (
                item["entity"]["name"].as_str().unwrap().to_owned(),
                item["member_count"].as_u64().unwrap(),
            )
        })
        .collect();
    // Sorted by name; the counts are the pads of each net.
    assert_eq!(
        summary,
        [
            ("domain:net_GND".to_owned(), 4),
            ("domain:net_SIG".to_owned(), 3),
            ("domain:net_VCC".to_owned(), 3),
        ]
    );
    let ground = ok(&answers[1])["detail"].clone();
    assert_eq!(
        ground["members"],
        json!(["board/C1/2", "board/C2/2", "board/U1/5", "board/U1/EP"])
    );
    assert_eq!(ground["properties"]["member_count"]["value"], 4);
    assert_eq!(ground["related_counts"]["relations"], 0);
    assert_eq!(
        ok(&answers[2])["detail"]["members"],
        json!(["board/C2/1", "board/R1/2", "board/U1/2"])
    );
    // Domains are named exactly, without the prefix the model adds.
    assert_eq!(answers[3]["status"], "error", "{}", answers[3]);
    assert_eq!(answers[3]["error"]["code"], "ENTITY_NOT_FOUND");
    // The same paging as any list.
    let paged = ok(&answers[4]);
    assert_eq!(paged["items"].as_array().unwrap().len(), 2);
    assert!(paged["next_cursor"].is_string());
    assert_eq!(paged["total_count"], 3);
}

#[test]
fn a_design_with_several_declared_domains_lists_every_one() {
    let answers = ask(
        "dual-rail-clos",
        &[
            ("list", json!({"kinds":["reachability_domain"]})),
            ("inspect", json!({"entity":domain("domain:plane_b")})),
        ],
    );
    let listed = ok(&answers[0])["items"].as_array().unwrap().clone();
    let names: Vec<&str> = listed
        .iter()
        .map(|item| item["entity"]["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["domain:plane_a", "domain:plane_b"]);
    // 64 nodes, and the management host the design adds to each plane.
    for item in &listed {
        assert_eq!(item["member_count"], 65, "{item}");
    }
    let plane_b = &ok(&answers[1])["detail"];
    let members = plane_b["members"].as_array().unwrap();
    assert_eq!(members.len(), 65);
    assert!(members
        .iter()
        .all(|m| m.as_str().unwrap().ends_with("uart_b")));
    let mut sorted = members.clone();
    sorted.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
    assert_eq!(members, &sorted);
}

#[test]
fn a_design_that_declares_no_domain_lists_none_and_no_connect_is_empty() {
    let answers = ask(
        "minimal-leaf-spine",
        &[
            ("list", json!({"kinds":["reachability_domain"]})),
            ("list", json!({"no_connect":true})),
        ],
    );
    assert_eq!(ok(&answers[0])["items"], json!([]));
    assert_eq!(ok(&answers[1])["items"], json!([]));
}

#[test]
fn a_domain_exports_with_its_members_and_has_no_relations() {
    let dir = tempfile::tempdir().unwrap();
    let graph = common::build(dir.path(), "board-pads");
    use sha2::{Digest, Sha256};

    let output = dir.path().join("domains.jsonl");
    let rejected = dir.path().join("invalid-selection.jsonl");
    let answers = session(
        &graph,
        &[
            (
                "export",
                json!({"kinds":["reachability_domain"],"output":output}),
            ),
            (
                "connections",
                json!({"entity":domain("domain:net_VCC"),"direction":"both"}),
            ),
            (
                "export",
                json!({"kinds":["reachability_domain"],"output":output}),
            ),
            (
                "export",
                json!({"kinds":["reachability_domain","not_a_kind"],"output":rejected}),
            ),
        ],
    );
    let receipt = &ok(&answers[0])["receipt"];
    let text = std::fs::read_to_string(&output).unwrap();
    let records: Vec<Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(receipt["records"], 3);
    assert_eq!(receipt["bytes"], text.len());
    assert_eq!(
        receipt["sha256"],
        format!("{:x}", Sha256::digest(text.as_bytes()))
    );
    let evidence_path = dir.path().join("domains.jsonl.evidence.sqlite");
    assert_eq!(receipt["evidence"]["path"], json!(evidence_path));
    let evidence = std::fs::read(&evidence_path).unwrap();
    assert_eq!(evidence, std::fs::read(graph.join("model.sqlite")).unwrap());
    let evidence_digest = format!("sha256:{:x}", Sha256::digest(&evidence));
    assert_eq!(receipt["evidence"]["sha256"], evidence_digest);
    assert_eq!(receipt["evidence"]["bytes"], evidence.len());
    let (names, members): (Vec<_>, Vec<_>) = records
        .iter()
        .map(|record| {
            assert_eq!(record["entity"]["kind"], "reachability_domain");
            assert_eq!(record["related_counts"]["relations"], 0);
            let source = &record["evidence"][0]["source_refs"][0];
            assert_eq!(source["evidence"], "materialized");
            assert_eq!(source["sha256"], evidence_digest);
            assert_eq!(source["selector"]["collection"], "term.domain_decls");
            assert!(source.get("uri").is_none());
            (
                record["entity"]["name"].as_str().unwrap(),
                record["members"].clone(),
            )
        })
        .unzip();
    assert_eq!(
        names,
        ["domain:net_GND", "domain:net_SIG", "domain:net_VCC"]
    );
    assert_eq!(
        members,
        [
            json!(["board/C1/2", "board/C2/2", "board/U1/5", "board/U1/EP"]),
            json!(["board/C2/1", "board/R1/2", "board/U1/2"]),
            json!(["board/C1/1", "board/R1/1", "board/U1/1"]),
        ]
    );
    assert_eq!(ok(&answers[1])["items"], json!([]));
    assert_eq!(ok(&answers[1])["total_count"], 0);
    assert_eq!(answers[2]["status"], "error", "{}", answers[2]);
    assert_eq!(answers[3]["status"], "error", "{}", answers[3]);
    assert!(!rejected.exists());
    assert!(!dir
        .path()
        .join("invalid-selection.jsonl.evidence.sqlite")
        .exists());

    let one_shot = dir.path().join("one-shot.jsonl");
    let command = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["target", "export"])
        .arg(&graph)
        .args(["--kind", "reachability_domain", "--output"])
        .arg(&one_shot)
        .output()
        .unwrap();
    assert!(
        command.status.success(),
        "{}",
        String::from_utf8_lossy(&command.stderr)
    );
    assert_eq!(std::fs::read_to_string(one_shot).unwrap(), text);
}

#[test]
fn a_frozen_domain_export_rejects_changed_evidence_without_publishing() {
    let mut session = Open::board_with_frozen(true);
    let model = session._dir.path().join("native.graph/model.sqlite");
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(model)
        .unwrap();
    file.write_all(b"changed").unwrap();
    drop(file);

    let output = session._dir.path().join("stale.jsonl");
    let arguments = json!({"kinds":["reachability_domain"],"output":output});
    for _ in 0..2 {
        let response = session.ask("export", arguments.clone());
        assert_eq!(response["status"], "error", "{response}");
        assert_eq!(response["error"]["code"], "STALE_SNAPSHOT", "{response}");
        assert!(!output.exists());
        assert!(!session
            ._dir
            .path()
            .join("stale.jsonl.evidence.sqlite")
            .exists());
    }
}

// RT-812: the bulk property form. `list` with `include_properties` returns, in the page, the
// properties `inspect` serves for each entity.

/// One open `target session` over `board-pads`, for tests that need a cursor or an
/// inspect answer from the same session (evidence and cursors are bound to it).
struct Open {
    _dir: tempfile::TempDir,
    child: std::process::Child,
    input: std::process::ChildStdin,
    output: BufReader<std::process::ChildStdout>,
    snapshot: Value,
    next_id: u64,
}

impl Open {
    fn board() -> Open {
        Self::board_with_frozen(false)
    }

    fn board_with_frozen(frozen: bool) -> Open {
        let dir = tempfile::tempdir().unwrap();
        let graph = common::build(dir.path(), "board-pads");
        let mut command = Command::new(env!("CARGO_BIN_EXE_computwin"));
        command.args(["target", "session"]).arg(&graph);
        if frozen {
            command.arg("--frozen");
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        let ready: Value = serde_json::from_str(&line).unwrap();
        Open {
            _dir: dir,
            child,
            input,
            output,
            snapshot: ready["target"]["snapshot"].clone(),
            next_id: 1,
        }
    }

    /// The whole response line.
    fn ask(&mut self, operation: &str, mut arguments: Value) -> Value {
        if operation != "export" {
            arguments["snapshot"] = self.snapshot.clone();
            arguments["contract_version"] = json!(1);
        }
        writeln!(
            self.input,
            "{}",
            json!({"protocol_version":1,"id":self.next_id,"operation":operation,"arguments":arguments})
        )
        .unwrap();
        self.next_id += 1;
        self.input.flush().unwrap();
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    /// Every page of one list request, followed through `next_cursor`.
    fn pages(&mut self, arguments: Value) -> Vec<Value> {
        let mut pages: Vec<Value> = Vec::new();
        loop {
            let mut next = arguments.clone();
            if let Some(cursor) = pages.last().and_then(|page| page["next_cursor"].as_str()) {
                next["cursor"] = json!(cursor);
            }
            let answer = self.ask("list", next);
            pages.push(ok(&answer).clone());
            if pages.last().unwrap()["next_cursor"].is_null() {
                return pages;
            }
        }
    }

    fn inspect_each(&mut self, items: &[Value]) -> Vec<Value> {
        items
            .iter()
            .map(|item| {
                let answer = self.ask("inspect", json!({"entity":item["entity"]}));
                ok(&answer)["detail"].clone()
            })
            .collect()
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn without_specification(properties: &Value) -> Value {
    let mut properties = properties.clone();
    properties.as_object_mut().unwrap().remove("specification");
    properties
}

/// Each property with its `evidence_index` replaced by the evidence record it names, so
/// a list item's trimmed evidence and inspect's whole array compare by what they resolve to.
fn resolved(properties: &Value, evidence: &Value) -> Value {
    let evidence = evidence.as_array().cloned().unwrap_or_default();
    let mut out = serde_json::Map::new();
    for (name, property) in properties.as_object().unwrap() {
        let mut property = property.clone();
        if let Some(index) = property["evidence_index"].as_u64() {
            let record = evidence
                .get(index as usize)
                .unwrap_or_else(|| panic!("{name}: evidence_index {index} is outside the evidence"))
                .clone();
            let fields = property.as_object_mut().unwrap();
            fields.remove("evidence_index");
            fields.insert("evidence_record".into(), record);
        }
        out.insert(name.clone(), property);
    }
    Value::Object(out)
}

#[test]
fn list_with_include_properties_returns_what_inspect_returns_for_every_part() {
    let mut open = Open::board();
    let listed = open.ask(
        "list",
        json!({"kinds":["internal_component"],"include_properties":true}),
    );
    let listed = ok(&listed).clone();
    let items = listed["items"].as_array().unwrap().clone();
    assert!(items.len() >= 3, "{listed}");
    assert!(listed["next_cursor"].is_null());
    // Same parts in the same order as the plain list; the plain list carries no properties.
    let plain = open.ask("list", json!({"kinds":["internal_component"]}));
    let plain = ok(&plain)["items"].as_array().unwrap().clone();
    assert_eq!(
        items.iter().map(|i| &i["entity"]).collect::<Vec<_>>(),
        plain.iter().map(|i| &i["entity"]).collect::<Vec<_>>()
    );
    assert!(plain.iter().all(|item| item.get("properties").is_none()));
    let mut with_placement = 0;
    for (item, detail) in items.iter().zip(open.inspect_each(&items)) {
        // Every entry is inspect's own, part by part; the specification text is the one
        // entry left out unless named.
        assert_eq!(
            resolved(&item["properties"], &item["evidence"]),
            resolved(
                &without_specification(&detail["properties"]),
                &detail["evidence"]
            ),
            "{}",
            item["entity"]
        );
        assert_eq!(item["label"], detail["label"]);
        assert_eq!(item["properties"]["specification_id"]["state"], "known");
        assert!(item["properties"]["specification_sha256"].is_object());
        assert!(item["properties"].get("specification").is_none());
        if item["properties"].get("placement_x_mm").is_some() {
            with_placement += 1;
        }
    }
    assert!(with_placement >= 2, "{listed}");
}

#[test]
fn naming_specification_returns_the_full_specification_exactly_as_inspect_does() {
    let mut open = Open::board();
    let listed = open.ask(
        "list",
        json!({"kinds":["internal_component"],"include_properties":true,
               "properties":["specification","specification_id"]}),
    );
    let items = ok(&listed)["items"].as_array().unwrap().clone();
    for (item, detail) in items.iter().zip(open.inspect_each(&items)) {
        assert_eq!(item["properties"].as_object().unwrap().len(), 2, "{item}");
        let listed = resolved(&item["properties"], &item["evidence"]);
        let inspected = resolved(&detail["properties"], &detail["evidence"]);
        assert_eq!(listed["specification"], inspected["specification"]);
        assert_eq!(listed["specification_id"], inspected["specification_id"]);
    }
}

#[test]
fn the_properties_filter_returns_only_the_named_keys_and_unknown_names_are_absent() {
    let mut open = Open::board();
    let named = open.ask(
        "list",
        json!({"kinds":["internal_component"],"include_properties":true,
               "properties":["footprint","placement_x_mm","placement_y_mm"]}),
    );
    let named = ok(&named)["items"].as_array().unwrap().clone();
    assert!(!named.is_empty());
    let mut keys = std::collections::BTreeSet::new();
    for item in &named {
        for key in item["properties"].as_object().unwrap().keys() {
            keys.insert(key.clone());
        }
    }
    assert_eq!(
        keys.iter().map(String::as_str).collect::<Vec<_>>(),
        ["footprint", "placement_x_mm", "placement_y_mm"]
    );
    // An unknown name is not an error: every item answers with no properties.
    let unknown = open.ask(
        "list",
        json!({"kinds":["internal_component"],"include_properties":true,
               "properties":["no_such_property"]}),
    );
    let unknown = ok(&unknown)["items"].as_array().unwrap().clone();
    assert_eq!(unknown.len(), named.len());
    assert!(unknown
        .iter()
        .all(|item| item["properties"] == json!({}) && item.get("evidence").is_none()));
    // `properties` without include_properties true, and an empty filter, are refused.
    for refused in [
        json!({"kinds":["internal_component"],"properties":["footprint"]}),
        json!({"kinds":["internal_component"],"include_properties":false,"properties":["footprint"]}),
        json!({"kinds":["internal_component"],"include_properties":true,"properties":[]}),
    ] {
        let answer = open.ask("list", refused);
        assert_eq!(answer["status"], "error", "{answer}");
        assert_eq!(answer["error"]["code"], "INVALID_ARGUMENT", "{answer}");
    }
}

#[test]
fn paging_works_with_properties_included() {
    let mut open = Open::board();
    let whole = open.pages(json!({"kinds":["internal_component"],"include_properties":true}));
    assert_eq!(whole.len(), 1);
    let all = whole[0]["items"].as_array().unwrap().clone();
    let pages =
        open.pages(json!({"kinds":["internal_component"],"include_properties":true,"page_size":1}));
    assert_eq!(pages.len(), all.len());
    let paged: Vec<Value> = pages
        .iter()
        .flat_map(|page| page["items"].as_array().unwrap().clone())
        .collect();
    assert_eq!(paged, all);
    assert!(pages
        .iter()
        .all(|page| page["total_count"] == json!(all.len())));
    // A cursor is bound to the properties request: it does not continue a plain list.
    let cursor = pages[0]["next_cursor"].clone();
    let answer = open.ask(
        "list",
        json!({"kinds":["internal_component"],"page_size":1,"cursor":cursor}),
    );
    assert_eq!(answer["status"], "error", "{answer}");
}

#[test]
fn include_properties_serves_any_kind_exactly_as_inspect_does() {
    let mut open = Open::board();
    for kind in ["device", "internal_port", "reachability_domain"] {
        let listed = open.ask("list", json!({"kinds":[kind],"include_properties":true}));
        let items = ok(&listed)["items"].as_array().unwrap().clone();
        assert!(!items.is_empty(), "{kind}");
        for (item, detail) in items.iter().zip(open.inspect_each(&items)) {
            assert_eq!(
                resolved(&item["properties"], &item["evidence"]),
                resolved(
                    &without_specification(&detail["properties"]),
                    &detail["evidence"]
                ),
                "{kind} {}",
                item["entity"]
            );
        }
    }
}

#[test]
fn listed_evidence_holds_only_the_entries_the_properties_name_in_first_use_order() {
    let mut open = Open::board();
    let full = open.ask(
        "list",
        json!({"kinds":["device","internal_component"],"include_properties":true}),
    );
    let full = ok(&full)["items"].as_array().unwrap().clone();
    // Devices also name a hierarchy_ancestry evidence entry, so naming fewer
    // properties drops it from the listed evidence.
    let filtered = open.ask(
        "list",
        json!({"kinds":["device","internal_component"],"include_properties":true,
               "properties":["node_kind","specification_id","footprint","placement_x_mm","placement_y_mm"]}),
    );
    let filtered = ok(&filtered)["items"].as_array().unwrap().clone();
    let size = |items: &[Value]| -> usize {
        items
            .iter()
            .map(|item| item["evidence"].to_string().len())
            .sum()
    };
    assert!(
        size(&filtered) < size(&full),
        "{} !< {}",
        size(&filtered),
        size(&full)
    );
    let mut trimmed_somewhere = false;
    for (item, detail) in filtered.iter().zip(open.inspect_each(&filtered)) {
        let whole = detail["evidence"].as_array().unwrap();
        // The original index each kept property named, via inspect's own entry.
        let mut originals: Vec<u64> = item["properties"]
            .as_object()
            .unwrap()
            .keys()
            .filter_map(|name| detail["properties"][name]["evidence_index"].as_u64())
            .collect();
        originals.sort_unstable();
        originals.dedup();
        let kept = item
            .get("evidence")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        // Exactly the referenced entries, in the original array's order.
        assert_eq!(
            kept,
            originals
                .iter()
                .map(|&i| whole[i as usize].clone())
                .collect::<Vec<_>>(),
            "{}",
            item["entity"]
        );
        // Every index addresses the trimmed array, and every kept entry is used.
        let used: std::collections::BTreeSet<u64> = item["properties"]
            .as_object()
            .unwrap()
            .values()
            .filter_map(|property| property["evidence_index"].as_u64())
            .collect();
        assert_eq!(used.len(), kept.len(), "{}", item["entity"]);
        assert!(used.iter().all(|&i| (i as usize) < kept.len()));
        trimmed_somewhere |= kept.len() < whole.len();
        if kept.is_empty() {
            assert!(item.get("evidence").is_none());
        }
    }
    assert!(trimmed_somewhere, "the filtered list trimmed no evidence");
}
