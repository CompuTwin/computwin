//! RT-ARCH-034: exact bill-of-materials, cable media/weight catalog,
//! override, assembly and device-geometry families, plus the public bundle
//! and BOM collections of `MaterializedContract`.
//!
//! Each forgery is checked through the diagnostic validator and through
//! witness minting. Baseline: the validator before this change accepted all
//! 13 BOM/catalog forgeries recorded in the slice evidence.

use fabric_engine::materialization::materialize;
use fabric_model::schema::NodeKind;
use fabric_model::{
    connector_id, BundleDef, BundleTypeDef, CableMedium, ComputeDef, ConnectionDef, ConnectorDef,
    FabricDef, GraphHierarchyNodeDef, MaterializeDefaults, MaterializedView, PartSpec, PortDef,
    PortDirection, PositionDef, Provenance, RackDef, SwitchDef, Unverified,
};
use fabric_trust::{
    fabric_materialized_contract, materialized_view_contract, validate_fabricdef_root,
    validate_materialized, validate_materialized_view, MaterializedBundleType, MaterializedUnmet,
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
fn base_fabric() -> FabricDef {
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

fn part(number: &str) -> PartSpec {
    PartSpec {
        manufacturer: "Acme".into(),
        part_number: number.into(),
        sku: None,
        vendor: None,
        model: None,
        description: None,
        uom: "ea".into(),
        qty: 1,
        tags: Vec::new(),
        unit_price: Some(10.5),
        currency: Some("USD".into()),
    }
}

fn priced_fabric() -> FabricDef {
    let mut fabric = base_fabric();
    fabric.switches[0].part = Some(part("SW-1"));
    fabric.computes[0].part = Some(part("CN-1"));
    fabric.racks[0].part = Some(part("RK-1"));
    for connector in &mut fabric.connectors {
        connector.part = Some(part("CAB-1"));
    }
    fabric.cable_classes.insert(
        "om4".into(),
        fabric_model::CableClassSpec {
            strands: Some(2),
            connector_type: Some("LcDuplex".into()),
            media: Some("om4".into()),
            weight_kg_per_m: Some(0.03),
            diameter_mm: None,
            bend_radius_m: None,
            source: None,
        },
    );
    fabric
}

fn unverified<T>(value: T, source: &str) -> Unverified<T> {
    Unverified::new(
        value,
        Provenance::with_source("bom-catalog-refinement", source),
    )
}

fn faithful() -> (FabricDef, MaterializedView) {
    let fabric = priced_fabric();
    let view = materialize(&fabric, MaterializeDefaults::default()).expect("materialize fixture");
    (fabric, view)
}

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
        &crate::materialized_bom_catalog_refinement::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let error = validate_materialized_view(&trusted_fabric, unverified(view, label))
        .expect_err("a forged BOM or catalog row must not mint a materialized witness");
    let MaterializedValidationError::Unmet(minted) = error else {
        panic!("{label}: expected unmet materialized obligation, got {error:?}");
    };
    assert!(minted.iter().any(&expected), "{label}: {minted:?}");
}

fn bom_index(view: &MaterializedView, prefix: &str) -> usize {
    view.bom
        .iter()
        .position(|row| row.id.starts_with(prefix))
        .unwrap_or_else(|| panic!("fixture BOM row {prefix}"))
}

#[test]
fn faithful_priced_projection_mints_with_exact_bom_rows() {
    let (fabric, view) = faithful();
    let ids = view
        .bom
        .iter()
        .map(|row| row.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        ids,
        [
            "rack:hall0.rack0",
            "switch:hall0.rack0.leaf-0",
            "compute:hall0.rack1.compute-0",
            "cable:direct.hall0.rack0__hall0.rack1.0000",
        ]
    );
    assert_eq!(validate_materialized(&fabric, &view), Vec::new());
    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_bom_catalog_refinement::checked_connector_catalog(),
        unverified(&fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    validate_materialized_view(&trusted_fabric, unverified(view, "faithful"))
        .expect("faithful priced projection mints");
}

#[test]
fn public_contract_exposes_exact_bundle_and_bom_collections() {
    let (fabric, view) = faithful();
    let expected = fabric_materialized_contract(&fabric);
    let observed = materialized_view_contract(&view);
    assert_eq!(expected.bundle_contracts(), observed.bundle_contracts());
    assert_eq!(expected.bom_contracts(), observed.bom_contracts());
    let tray = &expected.bundle_contracts()[BUNDLE];
    assert_eq!(tray.bundle_type, MaterializedBundleType::CableTray);
    assert_eq!(tray.cables, ["direct.hall0.rack0__hall0.rack1.0000"]);
    assert!(expected.bundle_contracts()["bundle-empty"]
        .cables
        .is_empty());
    let cable = &expected.bom_contracts()["cable:direct.hall0.rack0__hall0.rack1.0000"];
    assert_eq!(cable.category, "cable");
    assert_eq!(cable.part.part_number, "CAB-1");
    assert_eq!(
        cable.length_bits,
        Some(view.cables[0].length_m.unwrap().to_bits())
    );
    assert_eq!(
        expected.bom_contracts()["rack:hall0.rack0"]
            .part
            .part_number,
        "RK-1"
    );
    assert_eq!(expected.bom_contracts().len(), 4);
}

#[test]
fn bom_deletion_phantom_and_duplicate_rows_cannot_mint() {
    let (fabric, view) = faithful();
    for prefix in ["switch:", "rack:", "compute:", "cable:"] {
        let mut deleted = view.clone();
        let removed = deleted.bom.remove(bom_index(&deleted, prefix)).id;
        assert_forgery_rejected(
            &fabric,
            deleted,
            prefix,
            |item| matches!(item, MaterializedUnmet::MissingBomRow { id } if *id == removed),
        );
    }

    // Transceiver parts live on the transceiver contract; materialization
    // emits no transceiver BOM row, so one is phantom.
    let mut phantom = view.clone();
    let mut extra = phantom.bom[0].clone();
    extra.id = "transceiver:hall0.rack0.leaf-0.p0".into();
    extra.category = "transceiver".into();
    phantom.bom.push(extra);
    assert_forgery_rejected(
        &fabric,
        phantom,
        "phantom transceiver row",
        |item| matches!(item, MaterializedUnmet::PhantomBomRow { id } if id == "transceiver:hall0.rack0.leaf-0.p0"),
    );

    let mut assembly = view.clone();
    let mut extra = assembly.bom[0].clone();
    extra.id = "cable_assembly:ghost".into();
    extra.category = "cable_assembly".into();
    assembly.bom.push(extra);
    assert_forgery_rejected(
        &fabric,
        assembly,
        "phantom assembly row",
        |item| matches!(item, MaterializedUnmet::PhantomBomRow { id } if id == "cable_assembly:ghost"),
    );

    let mut duplicate = view;
    duplicate.bom.push(duplicate.bom[1].clone());
    assert_forgery_rejected(
        &fabric,
        duplicate,
        "duplicate row",
        |item| matches!(item, MaterializedUnmet::DuplicateBomRow { id } if id == "switch:hall0.rack0.leaf-0"),
    );
}

#[test]
fn every_bom_fact_behind_a_stable_identity_is_checked() {
    let (fabric, view) = faithful();
    type Mutation = fn(&mut fabric_model::materialized::MvBomItem);
    let cases: [(&str, &str, Mutation); 10] = [
        ("compute:", "part number", |row| {
            row.part.part_number = "CN-2".into()
        }),
        ("compute:", "manufacturer", |row| {
            row.part.manufacturer = "Other".into()
        }),
        ("compute:", "unit price", |row| {
            row.part.unit_price = Some(1.0)
        }),
        ("compute:", "currency", |row| {
            row.part.currency = Some("EUR".into())
        }),
        ("compute:", "category", |row| row.category = "switch".into()),
        ("compute:", "component", |row| {
            row.component = "elsewhere".into()
        }),
        ("switch:", "nonzero quantity", |row| row.part.qty = 2),
        ("rack:", "uom", |row| row.part.uom = "box".into()),
        ("rack:", "phantom length", |row| row.length_m = Some(1.0)),
        ("cable:", "cable length", |row| {
            row.length_m = row.length_m.map(|length| length + 1.0)
        }),
    ];
    for (prefix, label, mutate) in cases {
        let mut forged = view.clone();
        let index = bom_index(&forged, prefix);
        let id = forged.bom[index].id.clone();
        mutate(&mut forged.bom[index]);
        assert_forgery_rejected(&fabric, forged, label, |item| {
            matches!(
                item,
                MaterializedUnmet::BomRowMismatch { id: row, expected, actual }
                    if *row == id && expected != actual
            )
        });
    }
}

#[test]
fn cable_catalog_override_assembly_and_geometry_families_are_exact() {
    let (fabric, view) = faithful();
    let row_family = |family: &'static str| {
        move |item: &MaterializedUnmet| {
            matches!(
                item,
                MaterializedUnmet::MissingPhysicalRow { family: f, .. }
                    | MaterializedUnmet::PhantomPhysicalRow { family: f, .. } if *f == family
            )
        }
    };

    let mut mutated = view.clone();
    mutated
        .cable_classes
        .get_mut("om4")
        .unwrap()
        .weight_kg_per_m = Some(0.5);
    assert_forgery_rejected(
        &fabric,
        mutated,
        "class weight",
        row_family("cable_classes"),
    );

    let mut media = view.clone();
    media.cable_classes.get_mut("om4").unwrap().media = Some("om3".into());
    assert_forgery_rejected(&fabric, media, "class media", row_family("cable_classes"));

    let mut deleted = view.clone();
    deleted.cable_classes.clear();
    assert_forgery_rejected(
        &fabric,
        deleted,
        "class deleted",
        row_family("cable_classes"),
    );

    let mut cable_override = view.clone();
    cable_override
        .cable_overrides
        .push(fabric_model::CableWeightOverrideSpec {
            selector: "*".into(),
            cable_class: None,
            weight_kg_per_m: Some(1.0),
            source: None,
        });
    assert_forgery_rejected(
        &fabric,
        cable_override,
        "phantom cable override",
        row_family("cable_overrides"),
    );

    let mut trunk_override = view.clone();
    trunk_override
        .trunk_overrides
        .push(fabric_model::TrunkWeightOverrideSpec {
            selector: "*".into(),
            weight_kg_per_m: Some(1.0),
            source: None,
        });
    assert_forgery_rejected(
        &fabric,
        trunk_override,
        "phantom trunk override",
        row_family("trunk_overrides"),
    );

    let mut geometry = view;
    geometry.device_geometry.insert(
        "hall0.rack0.leaf-0".into(),
        fabric_model::device_geometry::DeviceGeometry {
            width_m: 0.4826,
            height_m: 0.04445,
            depth_m: 0.6,
            connector_z_offset_m: 0.0,
            port_span_m: 0.4,
            port_count: 1,
            port_rows: 1,
            port_columns: 1,
            port_row_pitch_m: 0.0,
            port_top_m: 0.0,
            catalog_layout: None,
        },
    );
    assert_forgery_rejected(
        &fabric,
        geometry,
        "phantom device geometry",
        row_family("device_geometry"),
    );
}

#[test]
fn only_the_diagnostic_projection_may_elide_the_complete_bom() {
    let (fabric, view) = faithful();
    let mut elided = view.clone();
    elided.bom.clear();
    // The non-minting diagnostic projection accepts complete elision.
    assert_eq!(
        fabric_trust::validate_materialized_diagnostic_projection(&fabric, &elided),
        Vec::new()
    );
    // A non-empty BOM is held to the exact contract even there.
    let mut partial = view.clone();
    partial.bom.remove(bom_index(&partial, "switch:"));
    assert!(fabric_trust::validate_materialized_diagnostic_projection(&fabric, &partial)
        .iter()
        .any(|item| matches!(item, MaterializedUnmet::MissingBomRow { id } if id == "switch:hall0.rack0.leaf-0")));
    // The authoritative path never accepts the elided BOM.
    assert_forgery_rejected(&fabric, elided, "elided BOM", |item| {
        matches!(item, MaterializedUnmet::MissingBomRow { .. })
    });
}

/// RT-ARCH-361: the explicitly constructed and checked built-in connector
/// catalog this test binds at every FabricDef trust root.
fn checked_connector_catalog() -> fabric_model::connector_geometry::CheckedConnectorCatalog {
    fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin()
        .expect("built-in connector catalog is checked")
}
