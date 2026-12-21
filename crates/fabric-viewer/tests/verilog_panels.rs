use fabric_viewer::state::AppState;

#[test]
fn native_panel_routes_load_and_reload_without_invented_connector_coordinates() {
    let fixture_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/panels");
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
    let path = staged.path().join("design.v");
    let archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &path,
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let fabric = fabric_engine::model_store::physical::load_primary(&db)
        .unwrap()
        .fabric()
        .unwrap();
    let expected_cables: std::collections::BTreeSet<_> = fabric
        .connections
        .iter()
        .flat_map(|c| c.segment_cable_ids.iter().cloned())
        .collect();
    assert_eq!(expected_cables.len(), 9);
    let state = AppState::from_fabric(fabric).unwrap();
    let base: serde_json::Value =
        serde_json::from_slice(state.packed_base_json().unwrap()).unwrap();
    assert_eq!(base["unplaced_cables"].as_array().unwrap().len(), 9);
    let unplaced = |state: &AppState| {
        let header = fabric_viewer::packed::decode_packed_cable_wire_header(
            state.packed_cables_binary().unwrap(),
        )
        .unwrap();
        assert_eq!(header.num_connectors(), 0);
        assert_eq!(header.num_panel_peers(), 0);
    };
    unplaced(&state);
    let actual: std::collections::BTreeSet<_> = state
        .materialized()
        .cables
        .iter()
        .map(|c| c.id.clone())
        .collect();
    assert_eq!(actual, expected_cables);
    for panel in &state.materialized().panels {
        assert_eq!(
            panel.port_indexing,
            fabric_model::materialized::PanelPortIndexing::Ordered
        );
        assert!(panel.geometry.is_none());
        assert!(panel.position_3d.is_none());
    }
    assert!(state
        .materialized()
        .connectors
        .iter()
        .all(|c| c.position.is_none()));
    let reloaded = AppState::from_materialized_view(state.materialized().clone()).unwrap();
    reloaded.packed_base_json().unwrap();
    unplaced(&reloaded);
    assert_eq!(reloaded.materialized().cables.len(), 9);
    for panel in &reloaded.fabric().panels {
        assert!(
            panel.front_ports.is_some(),
            "reload lost exact front terminal identities"
        );
        assert!(
            panel.back_ports.is_some(),
            "reload lost exact back terminal identities"
        );
    }
}
