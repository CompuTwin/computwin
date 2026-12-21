use std::collections::{BTreeSet, HashSet};

use fabric_viewer::state::AppState;
use serde_json::Value;

#[test]
fn rack_cable_queries_preserve_native_device_and_panel_terminal_ownership() {
    let directory = tempfile::tempdir().unwrap();
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/panels");
    for file in ["design.v", "design.json", "devices.json"] {
        std::fs::copy(fixture.join(file), directory.path().join(file)).unwrap();
    }
    let source = std::fs::read_to_string(directory.path().join("design.v")).unwrap();
    assert!(source.contains("rack rack();"));
    std::fs::write(
        directory.path().join("design.v"),
        source.replace("rack rack();", "rack one(); rack two();"),
    )
    .unwrap();
    let manifest = std::fs::read_to_string(directory.path().join("design.json"))
        .unwrap()
        .replace(
            "\"constraints\": []",
            "\"constraints\": [\"constraints.tcl\"]",
        );
    std::fs::write(directory.path().join("design.json"), manifest).unwrap();
    std::fs::write(
        directory.path().join("constraints.tcl"),
        "foreach r {one two} {\n  for {set i 0} {$i < 3} {incr i} {\n    set_property RT_REACHABILITY_TERMINALS [concat [get_pins \"$r/pairs\\[$i\\]/left/uplink\"] [get_pins \"$r/pairs\\[$i\\]/right/uplink\"]] [create_network_domain \"${r}_$i\"]\n  }\n}\n",
    )
    .unwrap();
    let archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &directory.path().join("design.v"),
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .expect("valid two-rack native design");
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let fabric = fabric_engine::model_store::physical::load_primary(&db)
        .unwrap()
        .fabric()
        .unwrap();
    let view = fabric_engine::materialization::materialize(&fabric, Default::default()).unwrap();
    assert_eq!(view.cables.len(), 18);
    assert_eq!(view.panels.len(), 4);
    assert_eq!(view.devices.len(), 12);
    drop(directory);
    let state = AppState::from_materialized_view(view).expect("source-free viewer state");
    let mut union = BTreeSet::new();
    for rack in ["one", "two"] {
        let expected: BTreeSet<_> = (0..3)
            .flat_map(|i| {
                let state = &state;
                ["patch_a", "trunk", "patch_b"].map(move |segment| {
                    let endpoint = format!("{rack}/pairs[{i}]/{segment}/a");
                    state
                        .materialized()
                        .cables
                        .iter()
                        .find(|cable| {
                            cable.connector_a.to_string() == endpoint
                                || cable.connector_b.to_string() == endpoint
                        })
                        .expect("authored segment must exist")
                        .id
                        .clone()
                })
            })
            .collect();
        assert_eq!(expected.len(), 9);
        let response: Value = serde_json::from_str(
            &state
                .cables_for_racks(&HashSet::from([rack.to_owned()]))
                .unwrap(),
        )
        .unwrap();
        let actual: BTreeSet<_> = response["cables"]
            .as_array()
            .unwrap()
            .iter()
            .map(|cable| cable["id"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            actual, expected,
            "rack {rack} must include every physical segment"
        );
        assert_eq!(response["connectors"].as_array().unwrap().len(), 18);
        assert!(union.is_disjoint(&actual));
        union.extend(actual);
    }
    let response: Value = serde_json::from_str(
        &state
            .cables_for_racks(&HashSet::from(["unknown".into()]))
            .unwrap(),
    )
    .unwrap();
    assert!(response["cables"].as_array().unwrap().is_empty());
    assert!(response["connectors"].as_array().unwrap().is_empty());
    assert_eq!(union.len(), 18);
}
