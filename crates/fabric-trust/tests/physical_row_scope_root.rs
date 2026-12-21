//! RT-ARCH-099: `root.fabricdef` independently rejects a physical-Row
//! mutation and a logical topology-scope mutation before any authoritative
//! artifact can be derived from the fabric.
//!
//! Fixture: Hall > two physical Rows; Row A holds two Hypercube nodes, each
//! with one rack; Row B holds one node and rack. Labels are opaque.

use fabric_model::schema::NodeKind;
use fabric_model::topology_scope::TopologyScopeRole;
use fabric_model::{FabricDef, GraphHierarchyNodeDef, Provenance, RackDef, Unverified};
use fabric_trust::{
    validate_fabricdef_root, FabricDefRootObligation, FabricDefRootSource,
    FabricDefRootValidationError, FABRICDEF_ROW_SCOPE_SEMANTICS_VERSION,
};

fn node(path: &str, parent: Option<&str>, kind: NodeKind, order: u32) -> GraphHierarchyNodeDef {
    GraphHierarchyNodeDef {
        local_id: path.into(),
        path: path.into(),
        parent_path: parent.map(str::to_string),
        kind,
        logical_plane_ordinal: None,
        sibling_order: 0,
        traversal_order: order,
    }
}

fn rack(id: &str, row: Option<&str>) -> RackDef {
    RackDef {
        id: id.into(),
        row: row.map(str::to_string),
        position: None,
        position_3d: None,
        rack_type: "fixture".into(),
        template: None,
        part: None,
        rotation_udeg: None,
        orientation: None,
        envelope_mm: None,
    }
}

fn fabric() -> FabricDef {
    let mut fabric = FabricDef::new("physical-row-scope-root");
    fabric.graph_hierarchy = vec![
        node("hall", None, NodeKind::Hall, 0),
        node("row-a", Some("hall"), NodeKind::Row, 1),
        node("node-0", Some("row-a"), NodeKind::TopologyScope, 2),
        node("rack-0", Some("node-0"), NodeKind::Rack, 3),
        node("node-1", Some("row-a"), NodeKind::TopologyScope, 4),
        node("rack-1", Some("node-1"), NodeKind::Rack, 5),
        node("row-b", Some("hall"), NodeKind::Row, 6),
        node("node-2", Some("row-b"), NodeKind::TopologyScope, 7),
        node("rack-2", Some("node-2"), NodeKind::Rack, 8),
    ];
    for scope in ["node-0", "node-1", "node-2"] {
        fabric
            .topology_scopes
            .insert(scope.into(), TopologyScopeRole::HypercubeNode);
    }
    fabric.racks = vec![
        rack("rack-0", Some("row-a")),
        rack("rack-1", Some("row-a")),
        rack("rack-2", Some("row-b")),
    ];
    fabric
}

fn mint(fabric: &FabricDef) -> Result<String, String> {
    validate_fabricdef_root(
        FabricDefRootSource::Generated,
        &crate::physical_row_scope_root::checked_connector_catalog(),
        Unverified::new(fabric, Provenance::with_source("rt-arch-099", "fixture")),
    )
    .map(|root| root.receipt().links()[0].validator.clone())
    .map_err(|error| match error {
        FabricDefRootValidationError::Unmet {
            obligation, reason, ..
        } => format!("{obligation}: {reason}"),
        other => other.to_string(),
    })
}

#[test]
fn exact_rows_and_scopes_mint_a_receipt_naming_the_row_scope_semantics() {
    let validator = mint(&fabric()).unwrap();
    assert!(
        validator.contains(FABRICDEF_ROW_SCOPE_SEMANTICS_VERSION),
        "{validator}"
    );
    assert_eq!(
        FABRICDEF_ROW_SCOPE_SEMANTICS_VERSION,
        "computwin.fabricdef-row-scope-semantics.v1"
    );
    assert!(validator.ends_with("source=generated"), "{validator}");
    for source in [
        FabricDefRootSource::StructureBuild,
        FabricDefRootSource::WorkspaceSnapshot,
        FabricDefRootSource::NativeCompilation,
        FabricDefRootSource::Generated,
    ] {
        assert!(source
            .obligations()
            .contains(&FabricDefRootObligation::PhysicalRowTopologyScope));
    }
    // A fabric with no typed hierarchy carries no scope claims to check.
    let mut untyped = FabricDef::new("untyped");
    untyped.racks = vec![rack("authored", Some("ROW 7"))];
    assert!(mint(&untyped).is_ok());
}

/// Physical-axis mutations: logical scopes untouched, only Row facts change.
#[test]
fn physical_row_mutations_are_rejected() {
    let cases: Vec<(&str, Box<dyn Fn(&mut FabricDef)>)> = vec![
        // The legacy overload: a rack reports its logical node as its row.
        (
            "logical node as row",
            Box::new(|f| f.racks[0].row = Some("node-0".into())),
        ),
        (
            "other physical row",
            Box::new(|f| f.racks[1].row = Some("row-b".into())),
        ),
        ("dropped row", Box::new(|f| f.racks[2].row = None)),
        // Hierarchy moves a node to row-b, but the rack row is stale.
        (
            "stale row after move",
            Box::new(|f| f.graph_hierarchy[4].parent_path = Some("row-b".into())),
        ),
        // A second typed Row ancestor makes physical ownership ambiguous.
        (
            "nested rows",
            Box::new(|f| f.graph_hierarchy[2].kind = NodeKind::Row),
        ),
    ];
    for (name, mutate) in cases {
        let mut changed = fabric();
        mutate(&mut changed);
        if name == "nested rows" {
            changed.topology_scopes.remove("node-0");
        }
        let error = mint(&changed).expect_err(name);
        assert!(
            error.starts_with("physical-row-topology-scope: "),
            "{name}: {error}"
        );
        assert!(
            error.contains("row") || error.contains("Row"),
            "{name}: {error}"
        );
    }
}

/// Logical-axis mutations: every rack row stays its exact physical Row.
#[test]
fn logical_scope_mutations_are_rejected() {
    let cases: Vec<(&str, Box<dyn Fn(&mut FabricDef)>)> = vec![
        (
            "role removed",
            Box::new(|f| {
                f.topology_scopes.remove("node-1");
            }),
        ),
        (
            "role on a physical row",
            Box::new(|f| {
                f.topology_scopes
                    .insert("row-a".into(), TopologyScopeRole::DragonflyGroup);
            }),
        ),
        (
            "role on a rack",
            Box::new(|f| {
                f.topology_scopes
                    .insert("rack-2".into(), TopologyScopeRole::TorusNode);
            }),
        ),
        (
            "role names an absent node",
            Box::new(|f| {
                f.topology_scopes
                    .insert("node-9".into(), TopologyScopeRole::HypercubeNode);
            }),
        ),
    ];
    for (name, mutate) in cases {
        let mut changed = fabric();
        mutate(&mut changed);
        assert_eq!(
            changed
                .racks
                .iter()
                .map(|r| r.row.clone())
                .collect::<Vec<_>>(),
            fabric()
                .racks
                .iter()
                .map(|r| r.row.clone())
                .collect::<Vec<_>>(),
        );
        let error = mint(&changed).expect_err(name);
        assert!(
            error.starts_with("physical-row-topology-scope: "),
            "{name}: {error}"
        );
        assert!(error.contains("topology"), "{name}: {error}");
    }
    // Scope evidence without a typed hierarchy is unverifiable.
    let mut orphan = FabricDef::new("orphan");
    orphan
        .topology_scopes
        .insert("node-0".into(), TopologyScopeRole::HypercubeNode);
    assert!(mint(&orphan).is_err());
}

/// The diagnostic class does not discharge the obligation and its receipt
/// does not claim the row-scope semantics.
#[test]
fn diagnostic_subject_does_not_claim_row_scope_semantics() {
    let source = FabricDefRootSource::DiagnosticSubject;
    assert!(!source
        .obligations()
        .contains(&FabricDefRootObligation::PhysicalRowTopologyScope));
    let subject = fabric();
    let root = validate_fabricdef_root(
        source,
        &crate::physical_row_scope_root::checked_connector_catalog(),
        Unverified::new(&subject, Provenance::with_source("rt-arch-099", "diag")),
    )
    .unwrap();
    assert!(!root.receipt().links()[0]
        .validator
        .contains(FABRICDEF_ROW_SCOPE_SEMANTICS_VERSION));
}

/// RT-ARCH-361: the explicitly constructed and checked built-in connector
/// catalog this test binds at every FabricDef trust root.
fn checked_connector_catalog() -> fabric_model::connector_geometry::CheckedConnectorCatalog {
    fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin()
        .expect("built-in connector catalog is checked")
}
