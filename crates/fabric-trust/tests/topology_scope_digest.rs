//! RT-ARCH-099: the canonical FabricDef digest binds the typed logical
//! topology-scope relation, so a mutation of either the physical Row axis or
//! the logical scope axis changes the digest independently.

use fabric_model::schema::NodeKind;
use fabric_model::topology_scope::TopologyScopeRole;
use fabric_model::{FabricDef, GraphHierarchyNodeDef};
use fabric_trust::fabric_def_identity;

fn row(path: &str, parent: Option<&str>, order: u32) -> GraphHierarchyNodeDef {
    GraphHierarchyNodeDef {
        local_id: path.into(),
        path: path.into(),
        parent_path: parent.map(str::to_string),
        kind: NodeKind::Row,
        logical_plane_ordinal: None,
        sibling_order: 0,
        traversal_order: order,
    }
}

fn fabric() -> FabricDef {
    let mut fabric = FabricDef::new("topology-scope-digest");
    fabric.graph_hierarchy = vec![
        row("physical", None, 0),
        row("logical", Some("physical"), 1),
    ];
    fabric
        .topology_scopes
        .insert("logical".into(), TopologyScopeRole::HypercubeNode);
    fabric
}

#[test]
fn fabric_digest_binds_topology_scope_relation() {
    let expected = fabric_def_identity(&fabric()).unwrap();
    assert_eq!(expected, fabric_def_identity(&fabric()).unwrap());

    let mut dropped = fabric();
    dropped.topology_scopes.clear();
    assert_ne!(expected, fabric_def_identity(&dropped).unwrap());

    let mut relabelled = fabric();
    relabelled
        .topology_scopes
        .insert("logical".into(), TopologyScopeRole::TorusNode);
    assert_ne!(expected, fabric_def_identity(&relabelled).unwrap());

    let mut moved = fabric();
    moved.topology_scopes.clear();
    moved
        .topology_scopes
        .insert("physical".into(), TopologyScopeRole::HypercubeNode);
    assert_ne!(expected, fabric_def_identity(&moved).unwrap());
}

#[test]
fn absent_topology_scopes_serialize_no_field() {
    // The relation is sparse: a fabric without scopes serializes no field.
    let mut plain = FabricDef::new("topology-scope-digest");
    plain.graph_hierarchy = vec![row("physical", None, 0)];
    let json = serde_json::to_string(&plain).unwrap();
    assert!(!json.contains("topology_scopes"), "{json}");
    let reopened: FabricDef = serde_json::from_str(&json).unwrap();
    assert_eq!(
        fabric_def_identity(&plain).unwrap(),
        fabric_def_identity(&reopened).unwrap()
    );

    let scoped = fabric();
    let reopened: FabricDef =
        serde_json::from_str(&serde_json::to_string(&scoped).unwrap()).unwrap();
    assert_eq!(reopened.topology_scopes, scoped.topology_scopes);
    assert_eq!(
        fabric_def_identity(&scoped).unwrap(),
        fabric_def_identity(&reopened).unwrap()
    );
}
