use fabric_model::source_origins::{SourceDocument, SourceLocation, SourceOrigins, SourceSpan};
use fabric_model::{ComputeDef, FabricDef, MaterializeDefaults, Provenance, Unverified};
use fabric_trust::{validate_fabricdef_root, validate_materialized_view};
use std::collections::BTreeMap;
fn fabric() -> FabricDef {
    let mut fabric = FabricDef::new("origin fixture");
    fabric.computes.push(ComputeDef {
        name: "host".into(),
        path: "host".into(),
        num_nics: 0,
        ..Default::default()
    });
    fabric
        .graph_hierarchy
        .push(fabric_model::GraphHierarchyNodeDef {
            local_id: "host".into(),
            path: "host".into(),
            parent_path: None,
            kind: fabric_model::schema::NodeKind::Compute,
            logical_plane_ordinal: None,
            sibling_order: 0,
            traversal_order: 0,
        });
    fabric.source_origins = Some(SourceOrigins {
        documents: vec![SourceDocument {
            path: "/producer/source.v".into(),
            sha256: "a".repeat(64),
        }],
        locations: vec![SourceLocation {
            document: 0,
            span: Some(SourceSpan {
                start_line: 3,
                start_column: 1,
                end_line: 3,
                end_column: 20,
            }),
        }],
        devices: BTreeMap::from([("host".into(), 0)]),
        ..Default::default()
    });
    fabric
}
fn unverified<T>(value: T) -> Unverified<T> {
    Unverified::new(
        value,
        Provenance::with_source("source-origin-test", "producer attribution"),
    )
}
#[test]
fn source_origins_bind_native_receipts_and_materialized_correspondence() {
    let original = fabric();
    let native = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::source_origins::checked_connector_catalog(),
        unverified(original.clone()),
    )
    .unwrap();
    let view =
        fabric_engine::materialization::materialize(&original, MaterializeDefaults::default())
            .unwrap();
    validate_materialized_view(&native, unverified(view.clone())).unwrap();
    let mut changed = original.clone();
    changed.source_origins.as_mut().unwrap().documents[0].sha256 = "b".repeat(64);
    let other = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::source_origins::checked_connector_catalog(),
        unverified(changed),
    )
    .unwrap();
    assert_ne!(
        native.receipt().last_out_hash(),
        other.receipt().last_out_hash()
    );
    let mut forged = view.clone();
    forged.source_origins.as_mut().unwrap().locations[0]
        .span
        .as_mut()
        .unwrap()
        .start_column = 2;
    assert!(validate_materialized_view(&native, unverified(forged)).is_err());
    let mut omitted = view;
    omitted.source_origins = None;
    assert!(validate_materialized_view(&native, unverified(omitted)).is_err());
}
#[test]
fn source_origins_reject_phantom_identity_and_dangling_location_on_native_admission() {
    let mut changed = fabric();
    changed
        .source_origins
        .as_mut()
        .unwrap()
        .devices
        .insert("phantom".into(), 0);
    assert!(validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::source_origins::checked_connector_catalog(),
        unverified(changed)
    )
    .is_err());
    let mut changed = fabric();
    changed
        .source_origins
        .as_mut()
        .unwrap()
        .devices
        .insert("host".into(), 100);
    assert!(validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::source_origins::checked_connector_catalog(),
        unverified(changed)
    )
    .is_err());
}
/// RT-ARCH-361: the explicitly constructed and checked built-in connector
/// catalog this test binds at every FabricDef trust root.
fn checked_connector_catalog() -> fabric_model::connector_geometry::CheckedConnectorCatalog {
    fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin()
        .expect("built-in connector catalog is checked")
}
