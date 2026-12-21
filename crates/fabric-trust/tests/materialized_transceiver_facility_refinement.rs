//! RT-ARCH-034: complete transceiver facts and the identity-projected facility
//! families (facility, pathways, power domains, route policies) in the
//! `FabricDef -> MaterializedView` refinement proof.
//!
//! Every fact behind a stable transceiver identity, and every facility-family
//! row, is deleted, given a phantom, or mutated one fact at a time. Every
//! forgery must be rejected before a materialized witness can be minted.

use fabric_engine::materialization::materialize;
use fabric_model::{
    ComputeDef, FabricDef, FacilityRoom, FacilitySpec, MaterializeDefaults, MaterializedView,
    PartSpec, Pathway, PortDef, PortDirection, PowerDomainSpec, Provenance, RoutePolicySpec,
    SwitchDef, TransceiverDef, Unverified,
};
use fabric_trust::{
    validate_fabricdef_root, validate_materialized, validate_materialized_view, MaterializedUnmet,
    MaterializedValidationError,
};

fn part(number: &str) -> PartSpec {
    PartSpec {
        manufacturer: "acme".into(),
        part_number: number.into(),
        sku: None,
        vendor: None,
        model: None,
        description: None,
        uom: "ea".into(),
        qty: 1,
        tags: Vec::new(),
        unit_price: None,
        currency: None,
    }
}

fn fixture() -> FabricDef {
    let mut fabric = FabricDef::new("trust-transceiver-facility-fixture");
    fabric.add_switch(SwitchDef {
        name: "leaf-0".into(),
        path: "leaf-0".into(),
        tier: "leaf".into(),
        num_ports: 1,
        populated_ports: None,
        ports: vec![PortDef {
            index: 0,
            path: "leaf-0.p0".into(),
            direction: PortDirection::Down,
        }],
        location: None,
        position_3d: None,
        part: None,
        height_u: Some(1),
    });
    fabric.add_compute(ComputeDef {
        name: "compute-0".into(),
        path: "compute-0".into(),
        num_nics: 1,
        ports: vec![PortDef {
            index: 0,
            path: "compute-0.nic0".into(),
            direction: PortDirection::Up,
        }],
        num_nvlink_ports: 0,
        nvlink_ports: Vec::new(),
        location: None,
        position_3d: None,
        part: None,
        height_u: Some(1),
    });
    fabric.graph_hierarchy = ["leaf-0", "compute-0"]
        .into_iter()
        .enumerate()
        .map(|(order, path)| fabric_model::GraphHierarchyNodeDef {
            local_id: path.into(),
            path: path.into(),
            parent_path: None,
            kind: if order == 0 {
                fabric_model::schema::NodeKind::Switch
            } else {
                fabric_model::schema::NodeKind::Compute
            },
            logical_plane_ordinal: None,
            sibling_order: order as u32,
            traversal_order: order as u32,
        })
        .collect();
    fabric.transceivers.push(TransceiverDef {
        id: "leaf-0.xcvr0".into(),
        catalog_ref: Some("catalog/qsfp-dd-400".into()),
        form_factor: Some("QSFP-DD".into()),
        capacity_bps: 400_000_000_000,
        bind_port: "leaf-0.p0".into(),
        connector_ids: vec!["leaf-0.p0".into()],
        connector_types: vec!["Mpo8".into()],
        connector_lane_ports: Vec::new(),
        device_path: Some("leaf-0".into()),
        port_index: Some(0),
        port_label: Some("1".into()),
        part: Some(part("XCVR-400")),
    });
    fabric.facility = Some(FacilitySpec {
        rooms: vec![FacilityRoom {
            id: "room-a".into(),
            name: Some("Hall A".into()),
            bounds: None,
            height_m: Some(4.5),
        }],
        ..FacilitySpec::default()
    });
    fabric.pathways = vec![
        serde_json::from_value::<Pathway>(serde_json::json!({
            "id": "tray-1", "name": "overhead tray", "type": "cable_tray",
            "room": "room-a", "max_kg_per_m": 25.0,
        }))
        .unwrap(),
        serde_json::from_value::<Pathway>(serde_json::json!({
            "id": "tray-2", "name": "underfloor", "type": "cable_tray",
        }))
        .unwrap(),
    ];
    fabric.power_domains = vec![PowerDomainSpec {
        id: "pd-a".into(),
        name: Some("feed A".into()),
        max_kw: 12.5,
        selector: None,
        members: vec!["leaf-0".into()],
        source: None,
    }];
    fabric.route_policies = vec![
        serde_json::from_value::<RoutePolicySpec>(serde_json::json!({
            "id": "shortest", "max_length_m": 90.0, "preferred_pathways": ["tray-1"],
        }))
        .unwrap(),
    ];
    fabric
}

fn unverified<T>(value: T, source: &str) -> Unverified<T> {
    Unverified::new(
        value,
        Provenance::with_source("transceiver-facility-refinement", source),
    )
}

fn faithful() -> (FabricDef, MaterializedView) {
    let fabric = fixture();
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
        &crate::materialized_transceiver_facility_refinement::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let error = validate_materialized_view(&trusted_fabric, unverified(view, label))
        .expect_err("a forged physical fact must not mint a materialized witness");
    let MaterializedValidationError::Unmet(minted) = error else {
        panic!("{label}: expected unmet materialized obligation, got {error:?}");
    };
    assert!(minted.iter().any(&expected), "{label}: {minted:?}");
}

#[test]
fn faithful_transceiver_and_facility_projection_mints() {
    let (fabric, view) = faithful();
    assert_eq!(view.transceivers.len(), 1);
    assert!(view.facility.is_some());
    assert_eq!(view.pathways.len(), 2);
    assert_eq!(view.power_domains.len(), 1);
    assert_eq!(view.route_policies.len(), 1);
    assert_eq!(validate_materialized(&fabric, &view), Vec::new());
    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_transceiver_facility_refinement::checked_connector_catalog(),
        unverified(&fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    validate_materialized_view(&trusted_fabric, unverified(view, "faithful"))
        .expect("faithful projection mints");
}

#[test]
fn every_transceiver_fact_behind_a_stable_identity_is_checked() {
    let (fabric, view) = faithful();
    type Mutation = (
        &'static str,
        fn(&mut fabric_model::materialized::MvTransceiver),
    );
    let mutations: [Mutation; 8] = [
        ("catalog_ref", |tx| {
            tx.catalog_ref = Some("catalog/other".into())
        }),
        ("form_factor", |tx| tx.form_factor = Some("OSFP".into())),
        ("bind_port", |tx| tx.bind_port = "compute-0.nic0".into()),
        ("connector_lane_ports", |tx| {
            tx.connector_lane_ports = vec![vec!["leaf-0.p0".into()]]
        }),
        ("device_path", |tx| {
            tx.device_path = Some("compute-0".into())
        }),
        ("port_index", |tx| tx.port_index = Some(7)),
        ("port_label", |tx| tx.port_label = None),
        ("part", |tx| tx.part = Some(part("XCVR-FORGED"))),
    ];
    for (label, mutate) in mutations {
        let mut forged = view.clone();
        mutate(&mut forged.transceivers[0]);
        assert_forgery_rejected(&fabric, forged, label, |item| {
            matches!(
                item,
                MaterializedUnmet::TransceiverFactsMismatch { id, .. } if id == "leaf-0.xcvr0"
            )
        });
    }
}

fn family_row(family: &'static str, missing: bool) -> impl Fn(&MaterializedUnmet) -> bool {
    move |item| match item {
        MaterializedUnmet::MissingPhysicalRow { family: f, .. } => missing && *f == family,
        MaterializedUnmet::PhantomPhysicalRow { family: f, .. } => !missing && *f == family,
        _ => false,
    }
}

#[test]
fn facility_family_rows_are_exact_multisets() {
    let (fabric, view) = faithful();

    let mut deleted = view.clone();
    deleted.facility = None;
    assert_forgery_rejected(
        &fabric,
        deleted,
        "facility deleted",
        family_row("facility", true),
    );
    let mut mutated = view.clone();
    mutated.facility.as_mut().unwrap().rooms[0].height_m = Some(5.0);
    assert_forgery_rejected(
        &fabric,
        mutated,
        "facility room height",
        family_row("facility", false),
    );

    let mut deleted = view.clone();
    deleted.pathways.remove(1);
    assert_forgery_rejected(
        &fabric,
        deleted,
        "pathway deleted",
        family_row("pathways", true),
    );
    let mut phantom = view.clone();
    let mut extra = phantom.pathways[0].clone();
    extra.id = Some("tray-9".into());
    phantom.pathways.push(extra);
    assert_forgery_rejected(
        &fabric,
        phantom,
        "pathway phantom",
        family_row("pathways", false),
    );
    let mut duplicated = view.clone();
    let copy = duplicated.pathways[0].clone();
    duplicated.pathways.push(copy);
    assert_forgery_rejected(
        &fabric,
        duplicated,
        "pathway duplicate",
        family_row("pathways", false),
    );
    let mut mutated = view.clone();
    mutated.pathways[0].max_kg_per_m = Some(26.0);
    assert_forgery_rejected(
        &fabric,
        mutated,
        "pathway capacity",
        family_row("pathways", false),
    );

    let mut deleted = view.clone();
    deleted.power_domains.clear();
    assert_forgery_rejected(
        &fabric,
        deleted,
        "power domain deleted",
        family_row("power_domains", true),
    );
    let mut mutated = view.clone();
    mutated.power_domains[0].max_kw = 99.0;
    assert_forgery_rejected(
        &fabric,
        mutated,
        "power domain budget",
        family_row("power_domains", false),
    );
    let mut mutated = view.clone();
    mutated.power_domains[0].members.push("compute-0".into());
    assert_forgery_rejected(
        &fabric,
        mutated,
        "power domain members",
        family_row("power_domains", false),
    );

    let mut deleted = view.clone();
    deleted.route_policies.clear();
    assert_forgery_rejected(
        &fabric,
        deleted,
        "route policy deleted",
        family_row("route_policies", true),
    );
    let mut mutated = view.clone();
    mutated.route_policies[0].max_length_m = Some(91.0);
    assert_forgery_rejected(
        &fabric,
        mutated,
        "route policy limit",
        family_row("route_policies", false),
    );
}

/// The public contract carries the complete rack and transceiver families, so
/// expected and observed contracts are equal exactly when the views agree.
#[test]
fn public_contract_exposes_rack_and_transceiver_families() {
    let (fabric, view) = faithful();
    let expected = fabric_trust::fabric_materialized_contract(&fabric);
    let observed = fabric_trust::materialized_view_contract(&view);
    assert_eq!(expected.transceiver_contracts().len(), 1);
    assert_eq!(
        expected.transceiver_contracts(),
        observed.transceiver_contracts()
    );
    assert_eq!(
        expected.transceiver_contracts()["leaf-0.xcvr0"]
            .part
            .as_ref()
            .unwrap()
            .part_number,
        "XCVR-400"
    );
    assert_eq!(expected.rack_contracts(), observed.rack_contracts());

    let mut forged = view.clone();
    forged.transceivers[0].port_label = Some("2".into());
    assert_ne!(
        expected.transceiver_contracts(),
        fabric_trust::materialized_view_contract(&forged).transceiver_contracts()
    );
}

/// RT-ARCH-361: the explicitly constructed and checked built-in connector
/// catalog this test binds at every FabricDef trust root.
fn checked_connector_catalog() -> fabric_model::connector_geometry::CheckedConnectorCatalog {
    fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin()
        .expect("built-in connector catalog is checked")
}
