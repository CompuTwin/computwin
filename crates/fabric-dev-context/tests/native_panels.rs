//! Passive panel terminals retain exact ownership through source-free capture.
use crate::support;
use serde_json::{json, Value};

#[test]
fn sealed_panel_model_admits_every_physical_cable_endpoint() {
    let root = support::workspace();
    let fixture_dir = root.join("tests/fixtures/verilog/panels");
    let staged = tempfile::tempdir().unwrap();
    for file in ["design.v", "design.json", "devices.json"] {
        std::fs::copy(fixture_dir.join(file), staged.path().join(file)).unwrap();
    }
    let manifest = std::fs::read_to_string(staged.path().join("design.json"))
        .unwrap()
        .replace(
            "\"constraints\": []",
            "\"constraints\": [\"constraints.tcl\"]",
        );
    std::fs::write(staged.path().join("design.json"), manifest).unwrap();
    std::fs::write(
        staged.path().join("constraints.tcl"),
        "for {set i 0} {$i < 3} {incr i} {\n  set_property RT_REACHABILITY_TERMINALS [concat [get_pins \"rack/pairs\\[$i\\]/left/uplink\"] [get_pins \"rack/pairs\\[$i\\]/right/uplink\"]] [create_network_domain \"pair_$i\"]\n}\n",
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let source = support::compile_project(&staged.path().join("design.v"), dir.path());
    let session = support::open_target(&source);
    let deps = support::session_query(&session, "dependencies", json!({})).unwrap();
    assert_eq!(deps["items"].as_array().unwrap().len(), 2);

    let relations = support::session_export_records(&session, &["relation"]);
    assert_eq!(
        relations
            .iter()
            .filter(|r| r["kind"] == "physical_cable")
            .count(),
        9
    );

    let all_items = support::session_list_all(
        &session,
        &[
            "device",
            "fabric_port",
            "cable",
            "panel",
            "panel_port",
            "rack",
        ],
        json!({}),
    );
    let refs: Vec<Value> = all_items.iter().map(|i| i["entity"].clone()).collect();
    assert_eq!(refs.iter().filter(|r| r["kind"] == "panel").count(), 2);
    assert_eq!(
        refs.iter().filter(|r| r["kind"] == "panel_port").count(),
        12
    );

    for panel in ["rack/panel_a", "rack/panel_b"] {
        let panel_ref = json!({"kind": "panel", "path": panel});
        let panel_conns = support::session_connections(&session, panel_ref, "both").unwrap();
        assert_eq!(panel_conns.len(), 6);
        for (bank, prefix) in [("front", "f"), ("back", "b")] {
            for ordinal in 0..3 {
                let value = json!({
                    "kind": "panel_port",
                    "panel_path": panel,
                    "bank": bank,
                    "path": format!("{panel}/{prefix}{ordinal}")
                });
                let inspected = support::session_inspect(&session, value.clone());
                assert_eq!(inspected["entity"], value);
                let incident =
                    support::session_connections(&session, value.clone(), "both").unwrap();
                assert_eq!(incident.len(), 1);
                let cable = match (panel, bank) {
                    ("rack/panel_a", "front") => "patch_a",
                    ("rack/panel_b", "back") => "patch_b",
                    _ => "trunk",
                };
                assert_eq!(incident[0]["id"], format!("rack/pairs[{ordinal}]/{cable}"));
                assert!(["connector_a", "connector_b"]
                    .into_iter()
                    .any(|end| incident[0][end]["port"] == value));
                for (field, bad) in [
                    ("panel_path", "rack/foreign"),
                    ("bank", if bank == "front" { "back" } else { "front" }),
                    ("path", "rack/missing"),
                ] {
                    let mut wrong = value.clone();
                    wrong[field] = json!(bad);
                    assert!(
                        support::session_query(&session, "inspect", json!({"entity": wrong}))
                            .is_err()
                    );
                    assert!(support::session_connections(&session, wrong, "both").is_err());
                }
            }
        }
    }

    for owner in ["rack/panel_a", "rack/panel_b", "rack/foreign"] {
        let mut request =
            json!({"kinds": ["panel", "panel_port"], "owner_path": owner, "page_size": 2});
        let mut rows = Vec::new();
        loop {
            let body = support::session_query(&session, "list", request.clone()).unwrap();
            assert_eq!(body["authority"]["evidence_level"], "diagnostic_only");
            assert!(body["items"].as_array().unwrap().len() <= 2);
            for row in body["items"].as_array().unwrap() {
                rows.push(row["entity"].clone());
                assert!(row["source_refs"][0]["selector"]["collection"]
                    .as_str()
                    .unwrap()
                    .starts_with("term."));
                let detail = support::session_inspect(&session, row["entity"].clone());
                assert_eq!(detail["entity"], row["entity"]);
            }
            if body["next_cursor"].is_null() {
                break;
            }
            request["cursor"] = body["next_cursor"].clone();
        }
        let expected: Vec<_> = refs
            .iter()
            .filter(|r| {
                r["kind"] == "panel" && r["path"] == owner
                    || r["kind"] == "panel_port" && r["panel_path"] == owner
            })
            .cloned()
            .collect();
        assert_eq!(rows, expected);
    }

    for (panel, patch) in [("rack/panel_a", "patch_a"), ("rack/panel_b", "patch_b")] {
        let mut request = json!({
            "entity": {"kind": "panel", "path": panel},
            "direction": "both",
            "page_size": 2
        });
        let mut ids = std::collections::BTreeSet::new();
        loop {
            let body = support::session_query(&session, "connections", request.clone()).unwrap();
            assert_eq!(body["total_count"], 6);
            assert!(body["items"].as_array().unwrap().len() <= 2);
            for row in body["items"].as_array().unwrap() {
                assert_eq!(row["kind"], "physical_cable");
                assert!(ids.insert(row["id"].as_str().unwrap().to_owned()));
                assert!(["connector_a", "connector_b"]
                    .into_iter()
                    .any(|end| row[end]["port"]["kind"] == "panel_port"
                        && row[end]["port"]["panel_path"] == panel));
                assert!(!row["evidence"]["source_refs"]
                    .as_array()
                    .unwrap()
                    .is_empty());
            }
            if body["next_cursor"].is_null() {
                break;
            }
            request["cursor"] = body["next_cursor"].clone();
        }
        assert_eq!(
            ids,
            (0..3)
                .flat_map(|i| [patch, "trunk"].map(move |name| format!("rack/pairs[{i}]/{name}")))
                .collect()
        );
    }
}
