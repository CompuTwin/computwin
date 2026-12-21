//! RT-ARCH-034: exact rack and standalone bundle families in the
//! `FabricDef -> MaterializedView` refinement proof.
//!
//! Each family is deleted, duplicated, given a phantom row, and mutated one
//! physical fact at a time behind a stable identity. Every forgery must be
//! rejected before a materialized witness can be minted.

use fabric_engine::materialization::materialize;
use fabric_model::materialized::MvWeightSource;
use fabric_model::schema::NodeKind;
use fabric_model::{
    connector_id, BundleDef, BundleTypeDef, CableMedium, ComputeDef, ConnectionDef, ConnectorDef,
    FabricDef, GraphHierarchyNodeDef, MaterializeDefaults, MaterializedView, PortDef,
    PortDirection, PositionDef, Provenance, RackDef, SwitchDef, Unverified,
};
use fabric_trust::{
    validate_fabricdef_root, validate_materialized, validate_materialized_view, MaterializedUnmet,
    MaterializedValidationError,
};

const BUNDLE: &str = "bundle-a";
const MATE_KEY: &str = "CAB-RB-1";

fn node(path: &str, parent: Option<&str>, kind: NodeKind, order: u32) -> GraphHierarchyNodeDef {
    GraphHierarchyNodeDef {
        local_id: path.rsplit('.').next().unwrap().into(),
        path: path.into(),
        parent_path: parent.map(str::to_string),
        kind,
        logical_plane_ordinal: None,
        sibling_order: order,
        traversal_order: order,
    }
}

/// One switch and one compute in two racks of one hall, joined by a single
/// bundled cable, plus one declared bundle that carries no cable.
fn rack_bundle_fabric() -> FabricDef {
    let mut fabric = FabricDef::new("trust-rack-bundle-fixture");
    fabric.add_switch(SwitchDef {
        name: "leaf-0".into(),
        path: "hall0.rack0.leaf-0".into(),
        tier: "leaf".into(),
        num_ports: 1,
        populated_ports: None,
        ports: vec![PortDef {
            index: 0,
            path: "hall0.rack0.leaf-0.p0".into(),
            direction: PortDirection::Down,
        }],
        location: None,
        position_3d: None,
        part: None,
        height_u: Some(1),
    });
    fabric.add_compute(ComputeDef {
        name: "compute-0".into(),
        path: "hall0.rack1.compute-0".into(),
        num_nics: 1,
        ports: vec![PortDef {
            index: 0,
            path: "hall0.rack1.compute-0.nic0".into(),
            direction: PortDirection::Up,
        }],
        num_nvlink_ports: 0,
        nvlink_ports: Vec::new(),
        location: None,
        position_3d: None,
        part: None,
        height_u: Some(1),
    });
    fabric.graph_hierarchy = vec![
        node("hall0", None, NodeKind::Hall, 0),
        node("hall0.rack0", Some("hall0"), NodeKind::Rack, 1),
        node(
            "hall0.rack0.leaf-0",
            Some("hall0.rack0"),
            NodeKind::Switch,
            2,
        ),
        node("hall0.rack1", Some("hall0"), NodeKind::Rack, 3),
        node(
            "hall0.rack1.compute-0",
            Some("hall0.rack1"),
            NodeKind::Compute,
            4,
        ),
    ];
    for (index, id) in ["hall0.rack0", "hall0.rack1"].into_iter().enumerate() {
        fabric.racks.push(RackDef {
            id: id.into(),
            // The fixture hierarchy has no typed Row, so the exact physical
            // row is unknown (RT-ARCH-099 root obligation).
            row: None,
            position: Some(index as u32),
            position_3d: Some(PositionDef {
                x: 0.6 * index as f64,
                y: 0.0,
                z: 0.0,
            }),
            rack_type: "42U".into(),
            template: Some("standard-rack".into()),
            part: None,
            rotation_udeg: None,
            orientation: None,
            envelope_mm: None,
        });
    }
    fabric.add_connection(ConnectionDef {
        src_path: "hall0.rack1.compute-0.nic0".into(),
        dst_path: "hall0.rack0.leaf-0.p0".into(),
        positions: 2,
        length_nm: Some(fabric_model::Length::from_cm(300).unwrap()),
        length_unknown: None,
        cable_name: Some(MATE_KEY.into()),
        segment_cable_ids: Vec::new(),
        bundle_name: Some(BUNDLE.into()),
        medium: CableMedium::Fiber,
        mate_key: None,
        polarity: None,
    });
    for (id, bind_port) in [
        (
            connector_id::direct("hall0.rack1.compute-0.nic0", "hall0.rack0.leaf-0.p0"),
            "hall0.rack1.compute-0.nic0",
        ),
        (
            connector_id::direct("hall0.rack0.leaf-0.p0", "hall0.rack1.compute-0.nic0"),
            "hall0.rack0.leaf-0.p0",
        ),
    ] {
        fabric.add_connector(ConnectorDef {
            authored_cable_id: None,
            id,
            connector_type: "LcDuplex".into(),
            bind_port: Some(bind_port.into()),
            parent: None,
            parent_index: None,
            position: None,
            mate_key: Some(MATE_KEY.into()),
            bundle_name: Some(BUNDLE.into()),
            label: None,
            label_positions: None,
            length_m: Some(3.0),
            part: None,
            medium: Some(CableMedium::Fiber),
        });
    }
    fabric.bundles.push(BundleDef {
        name: BUNDLE.into(),
        bundle_type: BundleTypeDef::CableTray,
        description: Some("overhead tray".into()),
        location: Some("row-a".into()),
    });
    fabric.bundles.push(BundleDef {
        name: "bundle-empty".into(),
        bundle_type: BundleTypeDef::Conduit,
        description: None,
        location: Some("row-b".into()),
    });
    fabric
}

fn unverified<T>(value: T, source: &str) -> Unverified<T> {
    Unverified::new(
        value,
        Provenance::with_source("rack-bundle-refinement", source),
    )
}

fn faithful() -> (FabricDef, MaterializedView) {
    let fabric = rack_bundle_fabric();
    let view = materialize(&fabric, MaterializeDefaults::default()).expect("materialize fixture");
    (fabric, view)
}

/// Reject through both the diagnostic validator and the witness-minting path.
fn assert_forgery_rejected(
    fabric: &FabricDef,
    view: MaterializedView,
    label: &str,
    expected: impl Fn(&MaterializedUnmet) -> bool,
) {
    let unmet = validate_materialized(fabric, &view);
    assert!(
        unmet.iter().any(&expected),
        "{label}: expected obligation not reported: {unmet:?}"
    );
    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_rack_bundle_refinement::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let error = validate_materialized_view(&trusted_fabric, unverified(view, label))
        .expect_err("a forged rack or bundle row must not mint a materialized witness");
    let MaterializedValidationError::Unmet(minted) = error else {
        panic!("{label}: expected unmet materialized obligation, got {error:?}");
    };
    assert!(minted.iter().any(&expected), "{label}: {minted:?}");
}

#[test]
fn faithful_rack_and_bundle_projection_mints_with_exact_facts() {
    let (fabric, view) = faithful();
    assert_eq!(view.racks.len(), 2);
    assert_eq!(
        view.racks[0].hall_id.as_deref(),
        Some("hall0"),
        "fixture must exercise the typed Hall ancestor"
    );
    assert_eq!(view.bundles.len(), 2, "declared bundles, one cabled");
    let cabled = view.bundles.iter().find(|b| b.id == BUNDLE).unwrap();
    assert_eq!(cabled.cables.len(), 1);
    assert_eq!(validate_materialized(&fabric, &view), Vec::new());

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_rack_bundle_refinement::checked_connector_catalog(),
        unverified(&fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    validate_materialized_view(&trusted_fabric, unverified(view, "faithful"))
        .expect("faithful rack and bundle projection mints");
}

#[test]
fn rack_family_deletion_phantom_and_duplicate_rows_cannot_mint() {
    let (fabric, view) = faithful();

    let mut deleted = view.clone();
    deleted.racks.remove(1);
    assert_forgery_rejected(
        &fabric,
        deleted,
        "deleted rack",
        |item| matches!(item, MaterializedUnmet::MissingRack { id } if id == "hall0.rack1"),
    );

    let mut phantom = view.clone();
    let mut extra = phantom.racks[0].clone();
    extra.id = "hall0.rack9".into();
    phantom.racks.push(extra);
    assert_forgery_rejected(
        &fabric,
        phantom,
        "phantom rack",
        |item| matches!(item, MaterializedUnmet::PhantomRack { id } if id == "hall0.rack9"),
    );

    let mut duplicate = view;
    duplicate.racks.push(duplicate.racks[0].clone());
    assert_forgery_rejected(
        &fabric,
        duplicate,
        "duplicate rack",
        |item| matches!(item, MaterializedUnmet::DuplicateRack { id } if id == "hall0.rack0"),
    );
}

#[test]
fn duplicate_source_rack_identity_cannot_be_normalized_into_one_mintable_row() {
    // The producer refuses duplicate rack identities, so present the faithful
    // single-row view against a source that repeats the identity with a
    // different fact. Normalizing the source map must not hide the conflict.
    let (mut fabric, view) = faithful();
    let mut copy = fabric.racks[0].clone();
    copy.rack_type = "48U".into();
    fabric.racks.push(copy);
    let unmet = validate_materialized(&fabric, &view);
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            MaterializedUnmet::DuplicateSourceRack { id } if id == "hall0.rack0"
        )),
        "{unmet:?}"
    );
    // Independently, the FabricDef root refuses the duplicate identity, so no
    // materialized witness can be minted from this source at all.
    validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_rack_bundle_refinement::checked_connector_catalog(),
        unverified(&fabric, "duplicate source rack"),
    )
    .expect_err("a duplicate source rack identity must not root a trust chain");
}

#[test]
fn stable_rack_identity_cannot_hide_changed_physical_facts() {
    let (fabric, view) = faithful();
    let mutations: [(&str, fn(&mut fabric_model::materialized::MvRack)); 6] = [
        ("rack type", |rack| rack.rack_type = "48U".into()),
        ("rack row invented", |rack| rack.row = Some("row-a".into())),
        ("rack template", |rack| rack.template = None),
        ("rack hall", |rack| rack.hall_id = Some("hall9".into())),
        ("rack row position", |rack| rack.position = Some(7)),
        ("rack hall removed", |rack| rack.hall_id = None),
    ];
    for (label, mutate) in mutations {
        let mut forged = view.clone();
        mutate(&mut forged.racks[1]);
        assert_forgery_rejected(&fabric, forged, label, |item| {
            matches!(
                item,
                MaterializedUnmet::RackPhysicalMismatch { id, expected, actual }
                    if id == "hall0.rack1" && expected != actual
            )
        });
    }
}

#[test]
fn bundle_family_deletion_phantom_and_duplicate_rows_cannot_mint() {
    let (fabric, view) = faithful();

    for deleted_id in [BUNDLE, "bundle-empty"] {
        let mut deleted = view.clone();
        deleted.bundles.retain(|bundle| bundle.id != deleted_id);
        assert_forgery_rejected(
            &fabric,
            deleted,
            "deleted bundle",
            |item| matches!(item, MaterializedUnmet::MissingBundle { id } if id == deleted_id),
        );
    }

    let mut phantom = view.clone();
    let mut extra = phantom.bundles[0].clone();
    extra.id = "bundle-phantom".into();
    extra.cables.clear();
    phantom.bundles.push(extra);
    assert_forgery_rejected(
        &fabric,
        phantom,
        "phantom bundle",
        |item| matches!(item, MaterializedUnmet::PhantomBundle { id } if id == "bundle-phantom"),
    );

    let mut duplicate = view;
    duplicate.bundles.push(duplicate.bundles[0].clone());
    let duplicate_id = duplicate.bundles[0].id.clone();
    assert_forgery_rejected(
        &fabric,
        duplicate,
        "duplicate bundle",
        |item| matches!(item, MaterializedUnmet::DuplicateBundle { id } if *id == duplicate_id),
    );
}

#[test]
fn stable_bundle_identity_cannot_hide_changed_physical_facts() {
    let (fabric, view) = faithful();
    let mutations: [(&str, fn(&mut fabric_model::materialized::MvBundle)); 8] = [
        ("bundle type", |bundle| {
            bundle.bundle_type = BundleTypeDef::Logical
        }),
        ("bundle description", |bundle| bundle.description = None),
        ("bundle location", |bundle| {
            bundle.location = Some("row-z".into())
        }),
        ("bundle membership dropped", |bundle| bundle.cables.clear()),
        ("bundle phantom member", |bundle| {
            bundle.cables.push("CAB-PHANTOM".into())
        }),
        ("bundle duplicated member", |bundle| {
            let first = bundle.cables[0].clone();
            bundle.cables.push(first)
        }),
        ("bundle forged weight", |bundle| {
            bundle.weight_kg_per_m = Some(0.5);
            bundle.total_weight_kg = Some(1.5);
            bundle.weight_source = Some(MvWeightSource::CableClass);
        }),
        ("bundle forged weight source", |bundle| {
            bundle.weight_source = Some(MvWeightSource::TrunkOverride)
        }),
    ];
    for (label, mutate) in mutations {
        let mut forged = view.clone();
        let index = forged
            .bundles
            .iter()
            .position(|bundle| bundle.id == BUNDLE)
            .unwrap();
        mutate(&mut forged.bundles[index]);
        assert_forgery_rejected(&fabric, forged, label, |item| {
            matches!(
                item,
                MaterializedUnmet::BundlePhysicalMismatch { id, expected, actual }
                    if id == BUNDLE && expected != actual
            )
        });
    }
}

#[test]
fn cable_moved_out_of_its_bundle_cannot_mint() {
    let (fabric, mut view) = faithful();
    // A coherent forgery: the cable row and the bundle row agree with each
    // other, but neither agrees with the source connectors' exact bundle.
    view.cables[0].bundle = Some("bundle-empty".into());
    let cable_id = view.cables[0].id.clone();
    for bundle in &mut view.bundles {
        if bundle.id == BUNDLE {
            bundle.cables.clear();
        } else {
            bundle.cables.push(cable_id.clone());
        }
    }
    assert_forgery_rejected(&fabric, view, "coherent bundle move", |item| {
        matches!(
            item,
            MaterializedUnmet::BundlePhysicalMismatch { id, .. } if id == "bundle-empty"
        )
    });
}

#[test]
fn undeclared_cable_bundle_projects_one_exact_implicit_logical_row() {
    let mut fabric = rack_bundle_fabric();
    fabric.bundles.retain(|bundle| bundle.name != BUNDLE);
    let view = materialize(&fabric, MaterializeDefaults::default()).expect("materialize");
    let implicit = view.bundles.iter().find(|b| b.id == BUNDLE).unwrap();
    assert!(matches!(implicit.bundle_type, BundleTypeDef::Logical));
    assert_eq!(validate_materialized(&fabric, &view), Vec::new());

    let mut forged = view;
    let index = forged.bundles.iter().position(|b| b.id == BUNDLE).unwrap();
    forged.bundles[index].bundle_type = BundleTypeDef::CableTray;
    assert_forgery_rejected(
        &fabric,
        forged,
        "implicit bundle retyped",
        |item| matches!(item, MaterializedUnmet::BundlePhysicalMismatch { id, .. } if id == BUNDLE),
    );
}

#[test]
fn bundle_weight_aggregates_are_recomputed_bit_exactly_per_field() {
    let mut fabric = rack_bundle_fabric();
    fabric.cable_classes.insert(
        "lc-duplex-fiber".into(),
        fabric_model::physical::CableClassSpec {
            strands: Some(2),
            connector_type: Some("LcDuplex".into()),
            media: None,
            weight_kg_per_m: Some(0.37),
            diameter_mm: None,
            bend_radius_m: None,
            source: Some("manufacturer".into()),
        },
    );
    let view = materialize(&fabric, MaterializeDefaults::default()).expect("materialize");
    let index = view.bundles.iter().position(|b| b.id == BUNDLE).unwrap();
    assert!(
        view.bundles[index].weight_kg_per_m.is_some()
            && view.bundles[index].total_weight_kg.is_some(),
        "fixture must exercise a weighted bundle: {:?}",
        view.bundles[index]
    );
    assert_eq!(validate_materialized(&fabric, &view), Vec::new());

    let mutations: [(&str, fn(&mut fabric_model::materialized::MvBundle)); 4] = [
        ("per-metre weight only", |bundle| {
            bundle.weight_kg_per_m = bundle.weight_kg_per_m.map(|w| w + 0.01)
        }),
        ("total weight only", |bundle| {
            bundle.total_weight_kg = bundle.total_weight_kg.map(f64::next_up)
        }),
        ("weight removed", |bundle| bundle.weight_kg_per_m = None),
        ("weight source", |bundle| {
            bundle.weight_source = Some(MvWeightSource::CableOverride)
        }),
    ];
    for (label, mutate) in mutations {
        let mut forged = view.clone();
        mutate(&mut forged.bundles[index]);
        assert_forgery_rejected(&fabric, forged, label, |item| {
            matches!(
                item,
                MaterializedUnmet::BundlePhysicalMismatch { id, .. } if id == BUNDLE
            )
        });
    }
}

/// RT-ARCH-034: the public contract carries the exact rack family, including
/// the typed Hall ancestor, and a fact mutation behind a stable rack identity
/// changes the observed contract.
#[test]
fn public_contract_exposes_the_exact_rack_family() {
    let (fabric, view) = faithful();
    let expected = fabric_trust::fabric_materialized_contract(&fabric);
    let observed = fabric_trust::materialized_view_contract(&view);
    assert_eq!(expected.rack_contracts().len(), 2);
    assert_eq!(
        expected.rack_contracts()["hall0.rack1"].hall_id.as_deref(),
        Some("hall0")
    );
    assert_eq!(expected.rack_contracts(), observed.rack_contracts());
    let mut forged = view.clone();
    forged.racks[1].template = Some("forged-template".into());
    assert_ne!(
        expected.rack_contracts(),
        fabric_trust::materialized_view_contract(&forged).rack_contracts()
    );
}

/// RT-ARCH-361: the explicitly constructed and checked built-in connector
/// catalog this test binds at every FabricDef trust root.
fn checked_connector_catalog() -> fabric_model::connector_geometry::CheckedConnectorCatalog {
    fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin()
        .expect("built-in connector catalog is checked")
}
