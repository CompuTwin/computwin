//! Exact native hierarchy filters avoid inspecting unrelated inventory.
use crate::support;
use fabric_dev_context::target_session::TargetSession;
use fabric_engine::model_store::{physical, SEAL_FILE};
use serde_json::{json, Value};
use std::fs;

fn project(chips: bool) -> tempfile::TempDir {
    project_with(chips, false)
}

/// The scope fixture; with `equipment`, every rack also holds one power shelf.
fn project_with(chips: bool, equipment: bool) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let mut specs: Vec<_> = [
        ("host", "computer"),
        ("rack", "rack"),
        ("row", "row"),
        ("cpu", "cpu"),
    ]
    .into_iter()
    .map(|(id, kind)| {
        let mut spec = json!({"id":id,"revision":"1","kind":kind,
            "source":{"title":"Illustrative scope fixture","reference":"fixture","revision":"1"}});
        if matches!(kind, "computer" | "rack") {
            spec["facts"] = json!({"rack_units":{"value":{"literal":if kind=="rack"{42}else{1}},"unit":"rack_units"}});
        }
        spec
    })
    .collect();
    if equipment {
        specs.push(json!({"id":"power","revision":"1","kind":"rack_equipment","rack_equipment":{"role":"power"},
            "source":{"title":"Illustrative scope fixture","reference":"fixture","revision":"1"},
            "modes":[],"facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}}));
    }
    fs::write(
        dir.path().join("devices.json"),
        json!({"format":"computwin.specifications.v1","components":specs}).to_string(),
    )
    .unwrap();
    fs::write(dir.path().join("design.json"), json!({"format":"computwin.design.v1","top":"design","sources":["design.v"],"specifications":["devices.json"],"constraints":["constraints.tcl"]}).to_string()).unwrap();
    let host = if chips {
        r#"(* blackbox, rt_spec="cpu" *) module cpu; endmodule
(* rt_spec="host" *) module host; cpu chip(); endmodule"#
    } else {
        r#"(* blackbox, rt_spec="host" *) module host; endmodule"#
    };
    fs::write(
        dir.path().join("design.v"),
        format!(
            r#"{host}
{power}
(* rt_spec="rack" *) module rack; host left(); host right();{shelf} endmodule
(* rt_spec="row" *) module row; rack alpha(); rack \rack.with.dot (); endmodule
module design; row west(); row west_extra(); endmodule
"#,
            power = if equipment {
                r#"(* blackbox, rt_spec="power" *) module power; endmodule"#
            } else {
                ""
            },
            shelf = if equipment { " power shelf();" } else { "" },
        ),
    )
    .unwrap();
    let mut constraints = String::new();
    for row in ["west", "west_extra"] {
        for rack in ["alpha", "rack%2Ewith%2Edot"] {
            for (device, unit) in [("left", 1), ("right", 2)] {
                constraints.push_str(&format!(
                    "set_property RT_RACK_U {unit} [get_cells {{{row}/{rack}/{device}}}]\n"
                ));
            }
            if equipment {
                constraints.push_str(&format!(
                    "set_property RT_RACK_U 3 [get_cells {{{row}/{rack}/shelf}}]\n"
                ));
            }
        }
    }
    fs::write(dir.path().join("constraints.tcl"), constraints).unwrap();
    dir
}

#[test]
fn sealed_scope_filter_keeps_exact_membership_pages_and_cursor_identity() {
    check_scope(false);
}

#[test]
fn sealed_chip_scope_uses_same_captured_hierarchy_authority() {
    check_scope(true);
}

fn check_scope(chips: bool) {
    let authoring = project(chips);
    let dir = tempfile::tempdir().unwrap();
    let source = support::compile_project(&authoring.path().join("design.v"), dir.path());
    drop(authoring);

    let session = support::open_target(&source);
    let all_devices = support::session_list_all(&session, &["device"], json!({}));
    assert_eq!(all_devices.len(), 8);
    let all_internals = support::session_list_all(&session, &["internal_component"], json!({}));
    assert_eq!(!all_internals.is_empty(), chips);

    let request = json!({"kinds": ["device"], "hierarchy_scope": "west", "page_size": 1});
    let first = support::session_query(&session, "list", request.clone()).unwrap();
    assert!(
        first.get("total_count").is_none(),
        "scoped term pages stream without pre-counting the subtree: {first}"
    );

    let inspected = support::session_inspect_reply(
        &session,
        json!({"kind": "device", "path": "west/alpha/left"}),
    );
    let ancestry = &inspected["detail"]["properties"]["hierarchy_ancestry"];
    assert_eq!(ancestry["state"], "known");
    assert_eq!(
        ancestry["value"],
        json!([
            {"path":"west/alpha/left","parent_path":"west/alpha","kind":"compute"},
            {"path":"west/alpha","parent_path":"west","kind":"rack"},
            {"path":"west","parent_path":null,"kind":"row"}
        ])
    );
    let detail = &inspected["detail"];
    let refs = detail["evidence"][ancestry["evidence_index"].as_u64().unwrap() as usize]
        ["source_refs"]
        .as_array()
        .unwrap();
    assert_eq!(refs.len(), 3);
    for reference in refs {
        assert_eq!(reference["selector"]["collection"], "term.graph_hierarchy");
        assert_eq!(reference["uri"], inspected["source"]["uri"]);
        assert_eq!(reference["sha256"], inspected["source"]["sha256"]);
    }

    let mut page = first.clone();
    let mut paths = Vec::new();
    loop {
        assert!(page.get("total_count").is_none());
        for item in page["items"].as_array().unwrap() {
            paths.push(item["entity"]["path"].as_str().unwrap().to_owned());
        }
        if page["next_cursor"].is_null() {
            break;
        }
        let mut next = request.clone();
        next["cursor"] = page["next_cursor"].clone();
        page = support::session_query(&session, "list", next).unwrap();
    }
    let mut expected = vec![
        "west/alpha/left",
        "west/alpha/right",
        "west/rack%2Ewith%2Edot/left",
        "west/rack%2Ewith%2Edot/right",
    ];
    expected.sort();
    paths.sort();
    assert_eq!(paths, expected);

    for scope in ["missing", "wes", "west/alpha/left"] {
        let mut invalid = request.clone();
        invalid["hierarchy_scope"] = json!(scope);
        let err = support::session_query(&session, "list", invalid).unwrap_err();
        assert!(
            err.contains("hierarchy scope") && err.contains(scope),
            "{scope}: {err}"
        );
    }

    let mut different = request.clone();
    different["hierarchy_scope"] = json!("west_extra");
    different["cursor"] = first["next_cursor"].clone();
    let err = support::session_query(&session, "list", different).unwrap_err();
    assert!(err.contains("cursor"), "{err}");

    let mut kinds = request.clone();
    kinds["kinds"] = json!(["internal_component"]);
    assert!(support::session_query(&session, "list", kinds).is_err());

    let mut exact = request.clone();
    exact["owner_path"] = json!("west/alpha/left");
    let reply = support::session_query(&session, "list", exact.clone()).unwrap();
    assert_eq!(reply["items"].as_array().unwrap().len(), 1);
    assert!(reply["next_cursor"].is_null());
    exact["owner_path"] = json!("west_extra/alpha/left");
    let empty_reply = support::session_query(&session, "list", exact).unwrap();
    assert_eq!(empty_reply["items"].as_array().unwrap().len(), 0);

    let rack_members = scoped(&session, json!(["device"]), "west/rack%2Ewith%2Edot").unwrap();
    assert_eq!(rack_members.len(), 2);
}

#[test]
fn sealed_scope_rejects_count_preserving_membership_mutations() {
    for chips in [false, true] {
        let authoring = project(chips);
        let dir = tempfile::tempdir().unwrap();
        let model = support::compile_project(&authoring.path().join("design.v"), dir.path());
        // Mutating cell placement targets in model.sqlite breaks the installation clause proof
        // even after re-sealing the SQLite bytes.
        {
            let rw = rusqlite::Connection::open(&model).unwrap();
            let changed = rw
                .execute(
                    "update authored_clause set target = 'west_extra/alpha/left' where target = 'west/alpha/left'",
                    [],
                )
                .unwrap();
            assert!(changed > 0);
        }
        let seal = physical::seal(&model).unwrap();
        fs::write(dir.path().join(SEAL_FILE), seal.to_json().unwrap()).unwrap();
        let (_, db) = physical::open_archive(dir.path()).unwrap();
        assert!(
            physical::load_for_graph(&db).is_err(),
            "tampered placement evidence in model.sqlite must fail verification"
        );
    }
}

fn sealed_session(design: &std::path::Path) -> (tempfile::TempDir, TargetSession) {
    let dir = tempfile::tempdir().unwrap();
    let source = support::compile_project(design, dir.path());
    let session = support::open_target(&source);
    (dir, session)
}

fn scoped(session: &TargetSession, kinds: Value, scope: &str) -> Result<Vec<Value>, String> {
    let reply = support::session_query(
        session,
        "list",
        json!({"kinds": kinds, "hierarchy_scope": scope, "page_size": 100}),
    )?;
    assert!(reply["next_cursor"].is_null());
    Ok(reply["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["entity"].clone())
        .collect())
}

#[test]
fn scope_selects_racks_panels_and_rack_equipment() {
    let authoring = project_with(false, true);
    let (_dir, session) = sealed_session(&authoring.path().join("design.v"));
    let racks = scoped(&session, json!(["rack"]), "west").unwrap();
    assert_eq!(
        racks,
        vec![
            json!({"kind":"rack","path":"west/alpha"}),
            json!({"kind":"rack","path":"west/rack%2Ewith%2Edot"}),
        ]
    );
    let mut rack_and_hosts = scoped(&session, json!(["device", "rack"]), "west/alpha").unwrap();
    rack_and_hosts.sort_by_key(|v| v.to_string());
    assert_eq!(
        rack_and_hosts,
        vec![
            json!({"kind":"device","path":"west/alpha/left"}),
            json!({"kind":"device","path":"west/alpha/right"}),
            json!({"kind":"rack","path":"west/alpha"}),
        ]
    );
    let equipment = scoped(&session, json!(["rack_equipment"]), "west").unwrap();
    assert_eq!(
        equipment,
        vec![
            json!({"kind":"rack_equipment","path":"west/alpha/shelf"}),
            json!({"kind":"rack_equipment","path":"west/rack%2Ewith%2Edot/shelf"}),
        ]
    );
    assert!(scoped(&session, json!(["cable"]), "west").is_err());
    assert!(scoped(&session, json!(["rack", "fabric_port"]), "west").is_err());

    let shuffle = support::workspace().join("examples/designs/designer-shuffle/design.v");
    let (_dir, session) = sealed_session(&shuffle);
    let panels = scoped(&session, json!(["panel"]), "rack").unwrap();
    assert_eq!(
        panels,
        vec![
            json!({"kind":"panel","path":"rack/panel_a"}),
            json!({"kind":"panel","path":"rack/panel_b"}),
        ]
    );
}

#[test]
fn rack_hierarchy_mutations_never_reach_scope_selection() {
    let authoring = project_with(false, true);
    let design = authoring.path().join("design.v");
    let source = fs::read_to_string(&design).unwrap().replace(
        "module design; row west();",
        "(* rt_spec=\"rack\" *) module bare; power shelf(); endmodule\nmodule design; row west();",
    );
    let source = source.replace(
        "rack alpha(); rack \\rack.with.dot (); endmodule",
        "rack alpha(); rack \\rack.with.dot (); bare spare(); endmodule",
    );
    fs::write(&design, source).unwrap();
    let mut constraints = fs::read_to_string(authoring.path().join("constraints.tcl")).unwrap();
    for row in ["west", "west_extra"] {
        constraints.push_str(&format!(
            "set_property RT_RACK_U 1 [get_cells {{{row}/spare/shelf}}]\n"
        ));
    }
    fs::write(authoring.path().join("constraints.tcl"), constraints).unwrap();

    let (_archive, session) = sealed_session(&design);
    assert!(scoped(&session, json!(["rack"]), "west")
        .unwrap()
        .contains(&json!({"kind":"rack","path":"west/spare"})));
}
