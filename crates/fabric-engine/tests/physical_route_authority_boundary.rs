use std::path::Path;

fn workspace_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("fabric-engine is nested under the workspace crates directory")
}

#[test]
fn raw_route_mechanics_are_not_public_authority_entrypoints() {
    let root = workspace_root();
    let detail = std::fs::read_to_string(root.join("crates/fabric-engine/src/detail.rs"))
        .expect("read connector index source");
    let routes = std::fs::read_to_string(root.join("crates/fabric-engine/src/physical_routes.rs"))
        .expect("read physical route source");

    for forbidden in [
        "pub fn validate_physical_routes(",
        "pub fn validate_materialized_physical_routes(",
        "pub fn trace_physical_route_for_connection(",
        "pub fn trace_physical_route_for_port(",
        "pub fn trace_physical_route_from_connector(",
        "pub fn visit_validated_physical_cable_segments(",
        "diagnose_materialized_physical_routes_with_cable_lengths",
    ] {
        assert!(
            !routes.contains(forbidden),
            "raw unversioned route API escaped as public: {forbidden}"
        );
    }
    for required in [
        "pub fn diagnose_physical_routes(",
        "pub fn diagnose_materialized_physical_routes(",
        "pub fn diagnose_physical_route_for_connection(",
        "pub fn diagnose_physical_route_for_port(",
        "pub fn diagnose_physical_route_from_connector(",
        "pub fn visit_validated_physical_cable_segments_with_catalog(",
        "pub fn visit_validated_physical_routes_with_catalog(",
    ] {
        assert!(
            routes.contains(required),
            "missing explicit diagnostic route API: {required}"
        );
    }

    assert!(!detail.contains("pub fn build(connectors:"));
    assert!(!detail.contains("pub fn build_for_fabric(fabric:"));
    assert!(!detail.contains("impl std::ops::Deref for DiagnosticConnectorIndex"));
    assert!(!routes.contains("impl std::ops::Deref for DiagnosticPhysicalRoute"));
    assert!(!detail.contains("fn passed("));
    assert!(!routes.contains("fn passed("));
}

#[test]
fn route_profiles_are_captured_once_without_per_connector_profile_clones() {
    let root = workspace_root();
    let detail = std::fs::read_to_string(root.join("crates/fabric-engine/src/detail.rs"))
        .expect("read connector index source");
    let routes = std::fs::read_to_string(root.join("crates/fabric-engine/src/physical_routes.rs"))
        .expect("read physical route source");

    assert!(
        detail.contains("connector_catalog: BTreeMap<String, ConnectorSpec>"),
        "ConnectorIndex must retain the one explicit catalog used at construction"
    );
    assert!(
        !detail.contains("Vec<ConnectorSpec>"),
        "30M-connector fabrics cannot afford one cloned profile per connector"
    );
    assert!(
        !routes.contains("standard_connector_active_pair"),
        "route traversal must consult the index-captured catalog, not process defaults"
    );
    assert!(
        routes.contains(".connector_profile(&connector.connector_type)"),
        "route traversal must resolve geometry from the captured index catalog"
    );
    assert!(
        !routes.contains("vec![None; fabric.connections.len()]")
            && !routes.contains("Vec<Option<Vec<String>>>"),
        "diagnostic stamping must not allocate a model-cardinality sidecar at 2GW scale"
    );
}

#[test]
fn rendering_callers_keep_the_diagnostic_marker_visible() {
    let root = workspace_root();
    for relative in [
        "crates/fabric-viewer/src/state.rs",
        "crates/fabric-viewer/src/logical.rs",
    ] {
        let source = std::fs::read_to_string(root.join(relative))
            .unwrap_or_else(|error| panic!("read {relative}: {error}"));
        for forbidden in [
            "validate_physical_routes(",
            "trace_physical_route_for_connection(",
            "trace_physical_route_from_connector(",
        ] {
            assert!(
                !source.contains(forbidden),
                "{relative} bypasses the diagnostic authority marker via {forbidden}"
            );
        }
    }

    let detail = std::fs::read_to_string(root.join("crates/fabric-engine/src/detail.rs"))
        .expect("read diagnostic rendering authority source");
    assert!(detail.contains("fabric: Arc<FabricDef>"));
    assert!(detail.contains("materialized: Arc<MaterializedView>"));
    assert!(!detail.contains("pub fn from_corresponding_inputs("));
    assert!(!detail.contains("pub fn fabric(&self)"));
    assert!(!detail.contains("pub fn materialized(&self)"));
    assert!(detail.contains("pub diagnostic_rendering_authority: DiagnosticRenderingAuthority"));
    assert!(detail.contains("checked_materialized_projection_commitment"));
    assert!(
        detail.contains("pub(crate) const fn index_for_diagnostic_rendering"),
        "raw lookup mechanics must stay crate-private"
    );
}
