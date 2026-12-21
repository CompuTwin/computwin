//! RT-ARCH-799: a design whose internal links carry lengths is written in the one FabricDef
//! format, `computwin.fabric-def.v1`, with the one `computwin.fabric-def-digest.v1`
//! identity, like every other design, and the identity covers the length.
use fabric_model::codec::{self, DocumentContext};
use fabric_model::connector_geometry::CheckedConnectorCatalog;
use fabric_model::internal_topology::{
    InternalTopologyInstance, InternalTopologyView, TopologyTemplate,
};
use fabric_model::schema::NodeKind;
use fabric_model::{
    ComputeDef, FabricDef, FabricDefFormat, GraphHierarchyNodeDef, PortDef, Provenance, Unverified,
};
use fabric_trust::{validate_fabricdef_root, FabricDefRootSource};
use serde_json::{json, Value};

fn base() -> FabricDef {
    let mut fabric = FabricDef::new("internal-link-length");
    fabric.computes.push(ComputeDef {
        name: "host0".into(),
        path: "host0".into(),
        num_nics: 1,
        ports: vec![PortDef {
            index: 0,
            path: "host0/nic0".into(),
            direction: Default::default(),
        }],
        ..Default::default()
    });
    fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
        local_id: "host0".into(),
        path: "host0".into(),
        parent_path: None,
        kind: NodeKind::Compute,
        logical_plane_ordinal: None,
        sibling_order: 0,
        traversal_order: 0,
    });
    fabric.internal_topology = Some(InternalTopologyView {
        hierarchy: fabric.graph_hierarchy.clone(),
        instances: vec![InternalTopologyInstance {
            owner_path: "host0".into(),
            template: "host".into(),
            topology: TopologyTemplate {
                components: Vec::new(),
                resources: Vec::new(),
                links: Vec::new(),
                configured_numa: None,
            }
            .into(),
            bindings: Vec::new(),
            fabric_terminals: Vec::new(),
        }],
        ..Default::default()
    });
    fabric
}

fn with_link(link: Value) -> FabricDef {
    let mut value = serde_json::to_value(base()).unwrap();
    let mut component = json!({"id": "trace", "kind": "internal_link", "ports": ["a", "b"]});
    component
        .as_object_mut()
        .unwrap()
        .extend(link.as_object().unwrap().clone());
    value["format"] = FabricDefFormat::CURRENT.into();
    value["internal_topology"]["instances"][0]["topology"]["components"]
        .as_array_mut()
        .unwrap()
        .push(component);
    serde_json::from_value(value).unwrap()
}

fn admit(fabric: FabricDef) -> FabricDef {
    let catalog = CheckedConnectorCatalog::select_builtin().unwrap();
    validate_fabricdef_root(
        FabricDefRootSource::Generated,
        &catalog,
        Unverified::new(fabric, Provenance::with_source("test", "internal-link")),
    )
    .unwrap()
    .into_inner()
}

#[test]
fn a_link_length_is_written_in_the_one_fabric_def_format_and_reopens() {
    let admitted = admit(with_link(json!({"length_nm": 25_000_000u64})));
    let value = serde_json::to_value(&admitted).unwrap();
    assert_eq!(value["format"], "computwin.fabric-def.v1");
    let decoded: FabricDef =
        codec::decode_json_value(value, DocumentContext::new("fabric_def", "1")).unwrap();
    let reopened = admit(decoded);
    let (path, link) = reopened.internal_link_lengths().next().unwrap();
    assert!(path.ends_with("/trace"), "{path}");
    assert_eq!(link.length_nm.unwrap().nm(), 25_000_000);
}

#[test]
fn a_design_without_a_link_length_is_written_in_the_same_format() {
    let with = serde_json::to_value(admit(with_link(json!({"length_nm": 25_000_000u64})))).unwrap();
    let without = serde_json::to_value(admit(base())).unwrap();
    assert_eq!(with["format"], "computwin.fabric-def.v1");
    assert_eq!(with["format"], without["format"]);
}

#[test]
fn a_link_length_has_the_one_identity_that_covers_it() {
    let first = fabric_trust::fabric_def_identity(&with_link(json!({"length_nm": 1000}))).unwrap();
    let second = fabric_trust::fabric_def_identity(&with_link(json!({"length_nm": 2000}))).unwrap();
    assert!(
        first
            .to_string()
            .starts_with("computwin.fabric-def-digest.v1:sha256:"),
        "{first}"
    );
    assert_ne!(first, second);
}
