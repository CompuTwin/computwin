//! RT-ARCH-105: the viewer loads a native multi-ended harness as one assembly
//! whose legs share its single physical segment identity.
use fabric_viewer::state::AppState;

#[test]
fn native_harness_renders_four_legs_of_one_assembly_and_reloads_losslessly() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/cable-harness/design.v");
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
    let assemblies = fabric.cable_assemblies.clone();
    assert_eq!(assemblies.len(), 1);
    let state = AppState::from_fabric(fabric).unwrap();
    assert_eq!(state.materialized().cable_assemblies, assemblies);
    assert!(state.materialized().cables.is_empty());
    state.packed_base_json().unwrap();
    state.packed_cables_binary().unwrap();
    let topology = state.logical_topology(Default::default()).unwrap();
    assert_eq!(topology.total_links, 4);
    let segments: std::collections::BTreeSet<String> = state
        .fabric()
        .connections
        .iter()
        .flat_map(|c| c.segment_cable_ids.iter().cloned())
        .collect();
    assert_eq!(segments, ["harness".to_string()].into());
    let links = serde_json::to_value(&topology).unwrap()["links"].clone();
    let links = links.as_array().unwrap();
    assert_eq!(links.len(), 4);
    for link in links {
        let detail = state
            .logical_link_detail(link["id"].as_str().unwrap())
            .unwrap()
            .expect("link detail");
        let detail = serde_json::to_value(&detail).unwrap();
        let connections = detail["connections"].as_array().unwrap();
        assert_eq!(connections.len(), 1, "{detail}");
        let connection = &connections[0];
        assert_eq!(connection["cable_name"], "harness", "{detail}");
        let path = connection["physical_path"].as_array().unwrap();
        assert_eq!(path.len(), 1, "one shared assembly segment: {detail}");
        assert_eq!(path[0]["cable_id"], "harness");
        assert_eq!(path[0]["role"], "assembly_leg");
        assert_eq!(path[0]["connector_a"], "harness/a");
        assert_eq!(path[0]["length_nm"], 3_000_000_000u64);
    }
    let reloaded = AppState::from_materialized_view(state.materialized().clone()).unwrap();
    assert_eq!(reloaded.materialized().cable_assemblies, assemblies);
}
