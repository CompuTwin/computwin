//! RT-ARCH-103: rack-filtered cable responses are complete, deterministic,
//! duplicate-free, and fail closed on corrupt ownership of a rendered cable.

use std::collections::HashSet;

use fabric_viewer::state::AppState;
use serde_json::Value;

fn two_rack_view() -> fabric_model::MaterializedView {
    let directory = tempfile::tempdir().unwrap();
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/panels");
    for file in ["design.v", "design.json", "devices.json"] {
        std::fs::copy(fixture.join(file), directory.path().join(file)).unwrap();
    }
    let source = std::fs::read_to_string(directory.path().join("design.v")).unwrap();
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
    fabric_engine::materialization::materialize(&fabric, Default::default()).unwrap()
}

fn rack_response(state: &AppState, racks: &[&str]) -> String {
    state
        .cables_for_racks(&racks.iter().map(|rack| rack.to_string()).collect())
        .expect("rack cable query")
}

#[test]
fn rack_cable_responses_are_deterministic_ordered_and_duplicate_free() {
    let view = two_rack_view();
    let materialized_order: Vec<String> = view.cables.iter().map(|c| c.id.clone()).collect();
    let state = AppState::from_materialized_view(view).expect("viewer state");
    let first = rack_response(&state, &["one", "two"]);
    for _ in 0..8 {
        assert_eq!(rack_response(&state, &["two", "one"]), first);
    }
    let response: Value = serde_json::from_str(&first).unwrap();
    let ids: Vec<&str> = response["cables"]
        .as_array()
        .unwrap()
        .iter()
        .map(|cable| cable["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids, materialized_order,
        "complete, once each, materialized order"
    );
    let connectors: Vec<&str> = response["connectors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|connector| connector["id"].as_str().unwrap())
        .collect();
    let unique: HashSet<_> = connectors.iter().collect();
    assert_eq!(
        unique.len(),
        connectors.len(),
        "connector rows are duplicate-free"
    );
    for cable in response["cables"].as_array().unwrap() {
        for end in ["connector_a", "connector_b"] {
            assert!(
                unique.contains(&cable[end].as_str().unwrap()),
                "both endpoint rows of every cable are returned"
            );
        }
    }
}

#[test]
fn corrupt_rendered_cable_ownership_is_an_error_not_an_omission() {
    let mut view = two_rack_view();
    // Point one cabled device connector at a port no device owns. The
    // viewer must refuse the rack query instead of silently dropping it.
    let owned_ports: HashSet<String> = view
        .devices
        .iter()
        .flat_map(|device| device.all_ports().map(|port| port.path.clone()))
        .collect();
    let cabled: HashSet<_> = view
        .cables
        .iter()
        .flat_map(|cable| [cable.connector_a.clone(), cable.connector_b.clone()])
        .collect();
    let connector = view
        .connectors
        .iter_mut()
        .find(|connector| {
            cabled.contains(&connector.id)
                && connector
                    .bind_port
                    .as_ref()
                    .is_some_and(|port| owned_ports.contains(port))
                && !matches!(
                    connector.id,
                    fabric_model::connector_id::ConnectorId::PanelFace(_)
                )
        })
        .expect("a cabled device connector");
    connector.parent = None;
    connector.bind_port = Some("unowned-port-witness".into());
    let id = connector.id.to_string();
    let state = match AppState::from_materialized_view(view) {
        Ok(state) => state,
        // Earlier fail-closed validation is also acceptable.
        Err(error) => {
            let message = format!("{error:#}");
            assert!(message.contains("unowned-port-witness") || message.contains(&id));
            return;
        }
    };
    let error = state
        .cables_for_racks(&HashSet::from(["one".to_string()]))
        .expect_err("missing owner on a rendered cable must fail closed");
    let message = format!("{error:#}");
    assert!(message.contains(&id), "{message}");
    assert!(message.contains("no exact owner"), "{message}");
}

/// Source-boundary regression: no viewer rack-connector owner is recovered by
/// splitting or prefix-matching a display path.
#[test]
fn rack_connector_ownership_never_splits_display_paths() {
    fn body<'a>(source: &'a str, start: &str, end: &str) -> &'a str {
        let begin = source
            .find(start)
            .unwrap_or_else(|| panic!("missing {start}"));
        let rest = &source[begin..];
        &rest[..rest.find(end).unwrap_or_else(|| panic!("missing {end}"))]
    }
    let state = include_str!("../src/state.rs");
    let packed = include_str!("../../fabric-viewer-core/src/packed.rs");
    for (name, text) in [
        (
            "rack_connector_index",
            body(
                state,
                "fn rack_connector_index(",
                "fn connector_by_id_index(",
            ),
        ),
        (
            "cables_for_racks",
            body(state, "pub fn cables_for_racks(", "struct LeanConnector"),
        ),
        (
            "materialized_connector_rack_ownership",
            body(
                packed,
                "pub fn materialized_connector_rack_ownership(",
                "fn count_connectors_and_cables(",
            ),
        ),
    ] {
        for forbidden in [
            "find('.')",
            "rfind('.')",
            "split('.')",
            "rsplit",
            "split_once('.')",
            "starts_with(",
            "strip_prefix(",
        ] {
            assert!(
                !text.contains(forbidden),
                "{name} must not infer ownership with `{forbidden}`"
            );
        }
    }
}
