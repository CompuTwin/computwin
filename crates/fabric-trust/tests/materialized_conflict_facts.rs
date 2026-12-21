//! RT-ARCH-034: every unit-family mismatch in the `FabricDef -> MaterializedView`
//! refinement proof reports the first conflicting key with both the expected
//! (source) and the observed (view) fact, and per-row deletion or mutation of
//! internal-topology, trunk-group, cable-route and cable-assembly rows never
//! mints a validated view.

use std::collections::BTreeMap;

use fabric_engine::materialization::materialize;
use fabric_model::internal_topology::{
    DeviceLogicalForwarding, FabricBinding, InterfaceMode, InternalPhysicalRealization,
    InternalTopologyInstance, InternalTopologyView, LogicalInternalLink, LogicalLinkPhysicalIntent,
    PortForwarding, TopologyComponent, TopologyEndpoint, TopologyTemplate,
};
use fabric_model::rack_equipment::{RackEquipmentDef, RackEquipmentRole};
use fabric_model::schema::NodeKind;
use fabric_model::source_origins::{SourceDocument, SourceLocation, SourceOrigins};
use fabric_model::{
    ComputeDef, DeviceHardwareFacts, FabricDef, MaterializeDefaults, MaterializedView, PartSpec,
    PortDef, PortDirection, PositionDef, Provenance, RackDef, RackPlacement, SwitchDef, Unverified,
};
use fabric_trust::{
    validate_fabricdef_root, validate_materialized, validate_materialized_view,
    MaterializedFactConflict, MaterializedPositionContract, MaterializedRowConflict,
    MaterializedUnmet, MaterializedValidationError,
};
use serde_json::json;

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

fn port(path: &str, index: u32) -> PortDef {
    PortDef {
        index,
        path: path.into(),
        direction: PortDirection::Fabric,
    }
}

fn nvlink() -> InterfaceMode {
    InterfaceMode {
        protocol: "nvlink".into(),
        generation: Some(5),
        lanes: Some(2),
        rate_bps: Some(200_000_000_000),
        ..Default::default()
    }
}

fn position(x: f64, y: f64, z: f64) -> PositionDef {
    PositionDef { x, y, z }
}

/// One rack: an NVSwitch tray, a GPU tray with two NVLink ports and one
/// passive power shelf, with exact placements, hardware facts, provenance and
/// two logical NVLink links that carry authored cable-length intent.
fn rack_fixture() -> FabricDef {
    let mut fabric = FabricDef::new("rt034-conflict-facts");
    for (path, parent, kind) in [
        ("r0", None, NodeKind::Rack),
        ("r0.nvsw", Some("r0"), NodeKind::NvSwitch),
        ("r0.gpu0", Some("r0"), NodeKind::Compute),
        ("r0.pdu", Some("r0"), NodeKind::RackEquipment),
    ] {
        fabric.record_graph_hierarchy_node(
            path.into(),
            path.into(),
            parent.map(Into::into),
            kind.clone(),
        );
        fabric.record_hierarchy_node_kind(path.into(), kind);
    }
    fabric.finalize_graph_hierarchy().unwrap();
    fabric.add_rack(RackDef {
        id: "r0".into(),
        row: None,
        position: Some(0),
        position_3d: Some(position(1.0, 0.0, 2.0)),
        rack_type: "nvl".into(),
        template: None,
        part: None,
        rotation_udeg: None,
        orientation: None,
        envelope_mm: None,
    });
    fabric.add_switch(SwitchDef {
        name: "nvsw".into(),
        path: "r0.nvsw".into(),
        tier: "nvlink".into(),
        num_ports: 2,
        populated_ports: None,
        ports: vec![port("r0.nvsw.p0", 0), port("r0.nvsw.p1", 1)],
        location: None,
        position_3d: Some(position(1.0, 0.1, 2.0)),
        part: Some(part("NVSW-1")),
        height_u: Some(1),
    });
    fabric
        .auxiliary_switch_kinds
        .insert("r0.nvsw".into(), fabric_model::schema::NodeKind::NvSwitch);
    fabric.add_compute(ComputeDef {
        name: "gpu0".into(),
        path: "r0.gpu0".into(),
        num_nics: 0,
        ports: Vec::new(),
        num_nvlink_ports: 2,
        nvlink_ports: vec![port("r0.gpu0.nvl0", 0), port("r0.gpu0.nvl1", 1)],
        location: None,
        position_3d: Some(position(1.0, 0.2, 2.0)),
        part: Some(part("GPU-TRAY-1")),
        height_u: Some(1),
    });
    fabric.rack_equipment.push(RackEquipmentDef {
        path: "r0.pdu".into(),
        rack_path: "r0".into(),
        role: RackEquipmentRole::Power,
        height_u: 1,
        part: Some(part("PDU-1")),
        module_positions: None,
    });
    for (path, start_u) in [("r0.nvsw", 1), ("r0.gpu0", 2), ("r0.pdu", 3)] {
        fabric.device_rack_placements.insert(
            path.into(),
            RackPlacement {
                rack_path: "r0".into(),
                start_u,
                height_u: 1,
            },
        );
    }
    fabric.device_hardware_facts.insert(
        "r0.gpu0".into(),
        DeviceHardwareFacts {
            port_capacity_partitions: Vec::new(),
            specification_id: "gpu-tray".into(),
            configured_gpu_count: Some(1),
            capacity_bytes: None,
            inventory_complete: true,
            source: None,
        },
    );
    fabric.source_origins = Some(SourceOrigins {
        documents: vec![SourceDocument {
            path: "/producer/rack.v".into(),
            sha256: "a".repeat(64),
        }],
        locations: vec![SourceLocation {
            document: 0,
            span: None,
        }],
        devices: BTreeMap::from([("r0.gpu0".into(), 0), ("r0.nvsw".into(), 0)]),
        ..Default::default()
    });
    let gpu_ports = BTreeMap::from([
        ("n0".to_string(), vec![nvlink()]),
        ("n1".to_string(), vec![nvlink()]),
    ]);
    fabric.internal_topology = Some(InternalTopologyView {
        device_forwarding: vec![DeviceLogicalForwarding {
            owner_path: "r0.nvsw".into(),
            forwarding: PortForwarding::AllPorts,
            port_modes: BTreeMap::from([
                ("r0.nvsw.p0".to_string(), vec![nvlink()]),
                ("r0.nvsw.p1".to_string(), vec![nvlink()]),
            ]),
        }],
        logical_links: [("l0", "nvl0", "p0", 500), ("l1", "nvl1", "p1", 700)]
            .into_iter()
            .map(|(id, gpu, nvsw, length)| LogicalInternalLink {
                id: id.into(),
                owner_path: "r0".into(),
                from_port: format!("r0.gpu0.{gpu}"),
                to_port: format!("r0.nvsw.{nvsw}"),
                mode: nvlink(),
                physical_realization: InternalPhysicalRealization::Unknown,
                physical_intent: Some(LogicalLinkPhysicalIntent {
                    cable_length_mm: length,
                }),
            })
            .collect(),
        required_nvlink_ports: Default::default(),
        instances: vec![InternalTopologyInstance {
            owner_path: "r0.gpu0".into(),
            template: "gpu-tray".into(),
            topology: TopologyTemplate {
                components: vec![TopologyComponent {
                    forwarding: None,
                    id: "gpu".into(),
                    kind: fabric_model::internal_topology::ComponentKind::GpuPackage,
                    ports: vec!["n0".into(), "n1".into()],
                    pcie: None,
                    parent_component: None,
                    capacity_bytes: None,
                    core_count: None,
                    configured_cuda_ordinal: None,
                    placement: None,
                    no_connect: Vec::new(),
                    length_nm: None,
                    length_unknown: None,
                    specification_id: None,
                    port_modes: gpu_ports,
                }],
                resources: Vec::new(),
                links: Vec::new(),
                configured_numa: None,
            }
            .into(),
            bindings: ["0", "1"]
                .into_iter()
                .map(|n| FabricBinding {
                    endpoint: TopologyEndpoint {
                        component: "gpu".into(),
                        port: Some(format!("n{n}")),
                    },
                    fabric_port_path: format!("r0.gpu0.nvl{n}"),
                })
                .collect(),
            fabric_terminals: Vec::new(),
        }],
        fabric_links: Vec::new(),
        fabric: Default::default(),
        hierarchy: fabric.graph_hierarchy.clone(),
    });
    fabric
}

/// Two authored cables with explicit fixed routes through one facility
/// pathway (the `fixed_physical_routes` shape, doubled).
fn route_fixture() -> FabricDef {
    let mut fabric = FabricDef::new("rt034-fixed-routes");
    let owners = ["left", "right", "left2", "right2"];
    for owner in owners {
        fabric.record_graph_hierarchy_node(owner.into(), owner.into(), None, NodeKind::Compute);
    }
    fabric.finalize_graph_hierarchy().unwrap();
    let mut value = serde_json::to_value(fabric).unwrap();
    value["connectors"] = json!([
        {"id":"a", "authored_cable_id":"cable", "connector_type":"Mpo8", "bind_port":"left/p", "position":{"x":1,"y":2,"z":1}, "mate_key":"pair", "length_m":6, "medium":"fiber"},
        {"id":"b", "authored_cable_id":"cable", "connector_type":"Mpo8", "bind_port":"right/p", "position":{"x":5,"y":2,"z":1}, "mate_key":"pair", "length_m":6, "medium":"fiber"},
        {"id":"c", "authored_cable_id":"cable2", "connector_type":"Mpo8", "bind_port":"left2/p", "position":{"x":1,"y":2,"z":1}, "mate_key":"pair2", "length_m":6, "medium":"fiber"},
        {"id":"d", "authored_cable_id":"cable2", "connector_type":"Mpo8", "bind_port":"right2/p", "position":{"x":3,"y":2,"z":1}, "mate_key":"pair2", "length_m":6, "medium":"fiber"}
    ]);
    for owner in owners {
        let node = ComputeDef {
            name: owner.into(),
            path: owner.into(),
            ports: vec![port(&format!("{owner}/p"), 0)],
            ..Default::default()
        };
        value["computes"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::to_value(node).unwrap());
    }
    value["facility"] =
        json!({"units":"m","rooms":[{"id":"room","bounds":{"min":[0,0,0],"max":[10,4,10]}}]});
    value["pathways"] = json!([{"id":"tray","name":"Tray","room":"room","segments":[
        {"id":"first","from":"a","to":"corner","polyline":[[1,2,1],[3,2,1]]},
        {"id":"second","from":"corner","to":"b","polyline":[[3,2,1],[5,2,1]]}
    ]}]);
    value["route_policies"] = json!([{"id":"fixed","objective":"manual","avoid_obstacles":true,"avoid_blocked_segments":true}]);
    value["cable_route_assignments"] = json!([
        {"cable_id":"cable","policy":"fixed","pathway_segments":["first","second"]},
        {"cable_id":"cable2","policy":"fixed","pathway_segments":["first"]}
    ]);
    serde_json::from_value(value).unwrap()
}

fn unverified<T>(value: T, source: &str) -> Unverified<T> {
    Unverified::new(
        value,
        Provenance::with_source("rt034-conflict-facts", source),
    )
}

fn faithful(fabric: &FabricDef) -> MaterializedView {
    let view = materialize(fabric, MaterializeDefaults::default()).expect("materialize fixture");
    assert_eq!(
        validate_materialized(fabric, &view),
        Vec::new(),
        "faithful projection"
    );
    view
}

/// Every forgery is reported by the validator and never mints a witness; the
/// matching obligation is returned for its payload to be asserted.
fn rejected(
    fabric: &FabricDef,
    view: MaterializedView,
    label: &str,
    pick: impl Fn(&MaterializedUnmet) -> bool,
) -> MaterializedUnmet {
    let unmet = validate_materialized(fabric, &view);
    let found = unmet
        .iter()
        .find(|item| pick(item))
        .unwrap_or_else(|| panic!("{label}: obligation not reported: {unmet:?}"))
        .clone();
    let trusted = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_conflict_facts::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let error = validate_materialized_view(&trusted, unverified(view, label))
        .expect_err("a forged fact must not mint a materialized witness");
    let MaterializedValidationError::Unmet(minted) = error else {
        panic!("{label}: expected unmet obligations, got {error:?}");
    };
    assert!(minted.contains(&found), "{label}: {minted:?}");
    found
}

fn device<'a>(view: &'a mut MaterializedView, path: &str) -> &'a mut fabric_model::MvDevice {
    view.devices.iter_mut().find(|d| d.path == path).unwrap()
}

fn fact<V>(
    key: &str,
    expected: Option<V>,
    observed: Option<V>,
    rows: (usize, usize),
) -> MaterializedFactConflict<V> {
    MaterializedFactConflict {
        key: key.into(),
        expected,
        observed,
        expected_rows: rows.0,
        observed_rows: rows.1,
    }
}

fn position_contract(x: f64, y: f64, z: f64) -> MaterializedPositionContract {
    position(x, y, z).into()
}

fn part_contract(number: &str) -> fabric_trust::MaterializedPartContract {
    fabric_trust::MaterializedPartContract {
        manufacturer: "acme".into(),
        part_number: number.into(),
        sku: None,
        vendor: None,
        model: None,
        description: None,
        uom: "ea".into(),
        qty: 1,
        tags: Vec::new(),
        unit_price_bits: None,
        currency: None,
    }
}

#[test]
fn faithful_fixtures_mint() {
    for fabric in [rack_fixture(), route_fixture()] {
        let view = faithful(&fabric);
        let trusted = validate_fabricdef_root(
            fabric_trust::FabricDefRootSource::Generated,
            &crate::materialized_conflict_facts::checked_connector_catalog(),
            unverified(&fabric, "fabric"),
        )
        .expect("valid FabricDef root");
        validate_materialized_view(&trusted, unverified(view, "faithful"))
            .expect("faithful projection mints");
    }
    let view = faithful(&route_fixture());
    assert_eq!(view.cable_routes.len(), 2);
}

#[test]
fn device_parts_and_positions_report_both_sides() {
    let fabric = rack_fixture();
    let view = faithful(&fabric);

    let mut forged = view.clone();
    device(&mut forged, "r0.nvsw").part = Some(part("NVSW-FORGED"));
    let found = rejected(&fabric, forged, "device part", |item| {
        matches!(item, MaterializedUnmet::DevicePartsMismatch { .. })
    });
    let MaterializedUnmet::DevicePartsMismatch { conflict } = found else {
        unreachable!()
    };
    assert_eq!(
        *conflict,
        fact(
            "r0.nvsw",
            Some(Some(part_contract("NVSW-1"))),
            Some(Some(part_contract("NVSW-FORGED"))),
            (1, 1),
        )
    );

    let mut forged = view.clone();
    forged.devices.retain(|d| d.path != "r0.gpu0");
    let found = rejected(&fabric, forged, "device deleted", |item| {
        matches!(item, MaterializedUnmet::DevicePartsMismatch { .. })
    });
    let MaterializedUnmet::DevicePartsMismatch { conflict } = found else {
        unreachable!()
    };
    assert_eq!(
        *conflict,
        fact(
            "r0.gpu0",
            Some(Some(part_contract("GPU-TRAY-1"))),
            None,
            (1, 0)
        )
    );

    let mut forged = view.clone();
    device(&mut forged, "r0.gpu0").position = Some(position(1.0, 0.25, 2.0));
    let found = rejected(&fabric, forged, "device position", |item| {
        matches!(item, MaterializedUnmet::DevicePositionsMismatch { .. })
    });
    let MaterializedUnmet::DevicePositionsMismatch { conflict } = found else {
        unreachable!()
    };
    assert_eq!(
        *conflict,
        fact(
            "r0.gpu0",
            Some(Some(position_contract(1.0, 0.2, 2.0))),
            Some(Some(position_contract(1.0, 0.25, 2.0))),
            (1, 1),
        )
    );

    let mut forged = view;
    let mut phantom = forged.devices[0].clone();
    phantom.path = "r0.phantom".into();
    forged.devices.push(phantom);
    let found = rejected(&fabric, forged, "phantom device", |item| {
        matches!(item, MaterializedUnmet::DevicePositionsMismatch { .. })
    });
    let MaterializedUnmet::DevicePositionsMismatch { conflict } = found else {
        unreachable!()
    };
    assert_eq!(conflict.key, "r0.phantom");
    assert_eq!((conflict.expected, conflict.expected_rows), (None, 0));
    assert!(conflict.observed.is_some());
}

#[test]
fn device_ports_hardware_facts_and_rack_placements_report_both_sides() {
    let fabric = rack_fixture();
    let view = faithful(&fabric);

    let mut forged = view.clone();
    device(&mut forged, "r0.gpu0").nvlink_ports[1].path = "r0.gpu0.nvl9".into();
    let found = rejected(&fabric, forged, "device port", |item| {
        matches!(item, MaterializedUnmet::DevicePortsMismatch { .. })
    });
    let MaterializedUnmet::DevicePortsMismatch {
        path,
        expected,
        actual,
    } = found
    else {
        unreachable!()
    };
    assert_eq!(path, "r0.gpu0");
    assert_eq!(expected.nvlink[1].path, "r0.gpu0.nvl1");
    assert_eq!(actual.nvlink[1].path, "r0.gpu0.nvl9");

    let mut forged = view.clone();
    let expected_facts = fabric.device_hardware_facts["r0.gpu0"].clone();
    let mut observed_facts = expected_facts.clone();
    observed_facts.configured_gpu_count = Some(2);
    device(&mut forged, "r0.gpu0").hardware_facts = Some(observed_facts.clone());
    let found = rejected(&fabric, forged, "hardware facts", |item| {
        matches!(item, MaterializedUnmet::DeviceHardwareFactsMismatch { .. })
    });
    let MaterializedUnmet::DeviceHardwareFactsMismatch { conflict } = found else {
        unreachable!()
    };
    assert_eq!(
        *conflict,
        fact(
            "r0.gpu0",
            Some(expected_facts.clone()),
            Some(observed_facts),
            (1, 1)
        )
    );

    let mut forged = view.clone();
    device(&mut forged, "r0.gpu0").hardware_facts = None;
    let found = rejected(&fabric, forged, "hardware facts deleted", |item| {
        matches!(item, MaterializedUnmet::DeviceHardwareFactsMismatch { .. })
    });
    let MaterializedUnmet::DeviceHardwareFactsMismatch { conflict } = found else {
        unreachable!()
    };
    assert_eq!(
        *conflict,
        fact("r0.gpu0", Some(expected_facts), None, (1, 0))
    );

    let mut forged = view;
    let placement = forged.device_rack_placements.get_mut("r0.pdu").unwrap();
    placement.start_u = 4;
    let found = rejected(&fabric, forged, "rack placement", |item| {
        matches!(item, MaterializedUnmet::DeviceRackPlacementsMismatch { .. })
    });
    let MaterializedUnmet::DeviceRackPlacementsMismatch { conflict } = found else {
        unreachable!()
    };
    let placement = |start_u| RackPlacement {
        rack_path: "r0".into(),
        start_u,
        height_u: 1,
    };
    assert_eq!(
        *conflict,
        fact("r0.pdu", Some(placement(3)), Some(placement(4)), (1, 1))
    );
}

#[test]
fn rack_rows_positions_and_equipment_report_both_sides() {
    let fabric = rack_fixture();
    let view = faithful(&fabric);

    let mut forged = view.clone();
    forged.racks[0].row = Some("row-x".into());
    let found = rejected(&fabric, forged, "rack row", |item| {
        matches!(item, MaterializedUnmet::RackRowsMismatch { .. })
    });
    let MaterializedUnmet::RackRowsMismatch { conflict } = found else {
        unreachable!()
    };
    assert_eq!(
        *conflict,
        fact("r0", Some(None), Some(Some("row-x".to_string())), (1, 1))
    );

    let mut forged = view.clone();
    forged.racks[0].position_3d = Some(position(1.0, 0.0, 3.0));
    let found = rejected(&fabric, forged, "rack position", |item| {
        matches!(item, MaterializedUnmet::RackPositionsMismatch { .. })
    });
    let MaterializedUnmet::RackPositionsMismatch { conflict } = found else {
        unreachable!()
    };
    assert_eq!(
        *conflict,
        fact(
            "r0",
            Some(Some(position_contract(1.0, 0.0, 2.0))),
            Some(Some(position_contract(1.0, 0.0, 3.0))),
            (1, 1),
        )
    );

    let mut forged = view.clone();
    forged.rack_equipment[0].role = RackEquipmentRole::Cooling;
    let found = rejected(&fabric, forged, "rack equipment role", |item| {
        matches!(item, MaterializedUnmet::RackEquipmentMismatch { .. })
    });
    let MaterializedUnmet::RackEquipmentMismatch { conflict } = found else {
        unreachable!()
    };
    assert_eq!(
        (conflict.family, conflict.key.as_str()),
        ("rack_equipment", "r0.pdu")
    );
    assert_eq!(conflict.expected.len(), 1);
    assert_eq!(conflict.observed.len(), 1);
    assert!(conflict.expected[0].contains("\"power\""), "{conflict:?}");
    assert!(conflict.observed[0].contains("\"cooling\""), "{conflict:?}");

    let mut forged = view;
    forged.rack_equipment.clear();
    let found = rejected(&fabric, forged, "rack equipment deleted", |item| {
        matches!(item, MaterializedUnmet::RackEquipmentMismatch { .. })
    });
    let MaterializedUnmet::RackEquipmentMismatch { conflict } = found else {
        unreachable!()
    };
    assert_eq!(conflict.key, "r0.pdu");
    assert_eq!((conflict.expected.len(), conflict.observed.len()), (1, 0));
}

#[test]
fn source_origins_report_the_first_differing_member_on_both_sides() {
    let fabric = rack_fixture();
    let view = faithful(&fabric);
    let origins = |view: &mut MaterializedView| view.source_origins.as_mut().unwrap().clone();

    let mut forged = view.clone();
    forged.source_origins.as_mut().unwrap().documents[0].sha256 = "b".repeat(64);
    let found = rejected(&fabric, forged, "document digest", |item| {
        matches!(item, MaterializedUnmet::SourceOriginsMismatch { .. })
    });
    let MaterializedUnmet::SourceOriginsMismatch { conflict } = found else {
        unreachable!()
    };
    assert_eq!(conflict.key, "documents[0]");
    assert!(conflict
        .expected
        .as_deref()
        .unwrap()
        .contains(&"a".repeat(64)));
    assert!(conflict
        .observed
        .as_deref()
        .unwrap()
        .contains(&"b".repeat(64)));

    let mut forged = view.clone();
    forged
        .source_origins
        .as_mut()
        .unwrap()
        .devices
        .remove("r0.nvsw");
    let found = rejected(&fabric, forged, "device origin deleted", |item| {
        matches!(item, MaterializedUnmet::SourceOriginsMismatch { .. })
    });
    let MaterializedUnmet::SourceOriginsMismatch { conflict } = found else {
        unreachable!()
    };
    assert_eq!(
        *conflict,
        fact("devices[r0.nvsw]", Some("0".into()), None, (1, 0))
    );

    let mut forged = view;
    let expected_origins = origins(&mut forged);
    forged.source_origins = None;
    let found = rejected(&fabric, forged, "origins deleted", |item| {
        matches!(item, MaterializedUnmet::SourceOriginsMismatch { .. })
    });
    let MaterializedUnmet::SourceOriginsMismatch { conflict } = found else {
        unreachable!()
    };
    assert_eq!(conflict.key, "source_origins");
    assert_eq!(
        conflict.expected,
        Some(serde_json::to_string(&expected_origins).unwrap())
    );
    assert_eq!(conflict.observed, None);
}

#[test]
fn internal_topology_rows_report_both_sides_and_never_mint() {
    let fabric = rack_fixture();
    let view = faithful(&fabric);
    let expected_forwarding =
        fabric.internal_topology.as_ref().unwrap().device_forwarding[0].clone();

    let mut forged = view.clone();
    topology(&mut forged).device_forwarding[0]
        .port_modes
        .get_mut("r0.nvsw.p1")
        .unwrap()[0]
        .lanes = Some(4);
    let observed_forwarding = topology(&mut forged).device_forwarding[0].clone();
    let found = rejected(&fabric, forged, "forwarding mode", |item| {
        matches!(
            item,
            MaterializedUnmet::DeviceLogicalForwardingMismatch { .. }
        )
    });
    let MaterializedUnmet::DeviceLogicalForwardingMismatch { conflict } = found else {
        unreachable!()
    };
    assert_eq!(
        *conflict,
        fact(
            "r0.nvsw",
            Some(expected_forwarding.clone()),
            Some(observed_forwarding),
            (1, 1)
        )
    );

    let mut forged = view.clone();
    topology(&mut forged).device_forwarding.clear();
    let found = rejected(&fabric, forged, "forwarding row deleted", |item| {
        matches!(
            item,
            MaterializedUnmet::DeviceLogicalForwardingMismatch { .. }
        )
    });
    let MaterializedUnmet::DeviceLogicalForwardingMismatch { conflict } = found else {
        unreachable!()
    };
    assert_eq!(
        *conflict,
        fact("r0.nvsw", Some(expected_forwarding), None, (1, 0))
    );

    let intent = |cable_length_mm| Some(LogicalLinkPhysicalIntent { cable_length_mm });
    let mut forged = view.clone();
    topology(&mut forged)
        .logical_links
        .get_mut(1)
        .unwrap()
        .physical_intent = intent(900);
    let found = rejected(&fabric, forged, "link intent", |item| {
        matches!(
            item,
            MaterializedUnmet::LogicalLinkPhysicalIntentMismatch { .. }
        )
    });
    let MaterializedUnmet::LogicalLinkPhysicalIntentMismatch { conflict } = found else {
        unreachable!()
    };
    assert_eq!(
        *conflict,
        fact("l1", Some(intent(700)), Some(intent(900)), (1, 1))
    );

    // Each logical-link row deleted alone.
    for (index, id, length) in [(0, "l0", 500), (1, "l1", 700)] {
        let mut forged = view.clone();
        topology(&mut forged).logical_links.remove(index);
        let found = rejected(&fabric, forged, id, |item| {
            matches!(
                item,
                MaterializedUnmet::LogicalLinkPhysicalIntentMismatch { .. }
            )
        });
        let MaterializedUnmet::LogicalLinkPhysicalIntentMismatch { conflict } = found else {
            unreachable!()
        };
        assert_eq!(*conflict, fact(id, Some(intent(length)), None, (1, 0)));
    }

    // Every other internal-topology row is bound by identity: each mutation
    // and each deletion reports the row's family, key and both sides.
    type Forge = fn(&mut InternalTopologyView);
    let forgeries: [(&str, &str, &str, (usize, usize), Forge); 7] = [
        (
            "internal_topology.logical_links",
            "l0",
            "to_port",
            (1, 1),
            |t| t.logical_links.get_mut(0).unwrap().to_port = "r0.nvsw.p1".into(),
        ),
        (
            "internal_topology.logical_links",
            "l1",
            "owner_path",
            (1, 1),
            |t| t.logical_links.get_mut(1).unwrap().mode.generation = Some(4),
        ),
        (
            "internal_topology.instances",
            "r0.gpu0",
            "bindings",
            (1, 1),
            |t| {
                t.instances[0].bindings.pop();
            },
        ),
        (
            "internal_topology.instances",
            "r0.gpu0",
            "template",
            (1, 0),
            |t| t.instances.clear(),
        ),
        (
            "internal_topology.hierarchy",
            "r0.pdu",
            "kind",
            (1, 0),
            |t| t.hierarchy.retain(|node| node.path != "r0.pdu"),
        ),
        (
            "internal_topology.required_nvlink_ports",
            "r0.gpu0.nvl0",
            "",
            (0, 1),
            |t| {
                t.required_nvlink_ports.insert("r0.gpu0.nvl0".into());
            },
        ),
        ("internal_topology.fabric", "", "resources", (1, 1), |t| {
            t.fabric
                .resources
                .push(fabric_model::internal_topology::ServiceResource {
                    id: "invented".into(),
                    capacity_bytes_per_second: None,
                })
        }),
    ];
    for (family, key, field, sides, forge) in forgeries {
        let mut forged = view.clone();
        forge(topology(&mut forged));
        let found = rejected(&fabric, forged, family, |item| {
            matches!(
                item,
                MaterializedUnmet::InternalTopologyMismatch { conflict }
                    if conflict.family == family && conflict.key == key
            )
        });
        let MaterializedUnmet::InternalTopologyMismatch { conflict } = found else {
            unreachable!()
        };
        assert_eq!(
            (conflict.expected.len(), conflict.observed.len()),
            sides,
            "{family} {key}: {conflict:?}"
        );
        assert_ne!(conflict.expected, conflict.observed);
        for row in conflict.expected.iter().chain(&conflict.observed) {
            assert!(row.contains(field), "{family} {key}: {row}");
        }
    }

    let mut forged = view;
    forged.internal_topology = None;
    let found = rejected(&fabric, forged, "topology deleted", |item| {
        matches!(
            item,
            MaterializedUnmet::InternalTopologyMismatch { conflict }
                if conflict.family == "internal_topology.logical_links" && conflict.key == "l0"
        )
    });
    let MaterializedUnmet::InternalTopologyMismatch { conflict } = found else {
        unreachable!()
    };
    assert_eq!((conflict.expected.len(), conflict.observed.len()), (1, 0));
}

fn topology(view: &mut MaterializedView) -> &mut InternalTopologyView {
    view.internal_topology.as_mut().unwrap()
}

fn route_conflicts(unmet: &[MaterializedUnmet]) -> Vec<MaterializedRowConflict> {
    unmet
        .iter()
        .filter_map(|item| match item {
            MaterializedUnmet::CableRouteMismatch { conflict } => Some((**conflict).clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn cable_routes_are_keyed_by_cable_and_report_both_sides() {
    let fabric = route_fixture();
    let view = faithful(&fabric);

    // Producer order is not a fact.
    let mut reordered = view.clone();
    reordered.cable_routes.reverse();
    assert_eq!(validate_materialized(&fabric, &reordered), Vec::new());

    let mut forged = view.clone();
    let index = forged
        .cable_routes
        .iter()
        .position(|route| route.cable_id == "cable2")
        .unwrap();
    forged.cable_routes[index].length_m = Some(3.0);
    let found = rejected(&fabric, forged.clone(), "route length", |item| {
        matches!(item, MaterializedUnmet::CableRouteMismatch { .. })
    });
    let MaterializedUnmet::CableRouteMismatch { conflict } = found else {
        unreachable!()
    };
    assert_eq!(
        (conflict.family, conflict.key.as_str()),
        ("cable_routes", "cable2")
    );
    assert_eq!(conflict.expected.len(), 1);
    assert_eq!(conflict.observed.len(), 1);
    assert!(
        conflict.expected[0].contains("\"length_m\":2.0"),
        "{conflict:?}"
    );
    assert!(
        conflict.observed[0].contains("\"length_m\":3.0"),
        "{conflict:?}"
    );
    assert_eq!(
        route_conflicts(&validate_materialized(&fabric, &forged)).len(),
        1
    );

    for cable in ["cable", "cable2"] {
        let mut forged = view.clone();
        forged.cable_routes.retain(|route| route.cable_id != cable);
        rejected(&fabric, forged.clone(), cable, |item| {
            matches!(item, MaterializedUnmet::CableRouteMismatch { .. })
        });
        let conflicts = route_conflicts(&validate_materialized(&fabric, &forged));
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].key, cable);
        assert_eq!(
            (conflicts[0].expected.len(), conflicts[0].observed.len()),
            (1, 0)
        );
    }

    let mut forged = view.clone();
    let mut phantom = forged.cable_routes[0].clone();
    phantom.cable_id = "invented".into();
    forged.cable_routes.push(phantom);
    let found = rejected(&fabric, forged, "phantom route", |item| {
        matches!(item, MaterializedUnmet::CableRouteMismatch { .. })
    });
    let MaterializedUnmet::CableRouteMismatch { conflict } = found else {
        unreachable!()
    };
    assert_eq!(conflict.key, "invented");
    assert_eq!((conflict.expected.len(), conflict.observed.len()), (0, 1));

    let mut forged = view;
    forged.pathways[0].segments[1].polyline[1][0] = 6.0;
    let found = rejected(&fabric, forged, "pathway geometry", |item| {
        matches!(item, MaterializedUnmet::PhysicalContextMismatch { .. })
    });
    let MaterializedUnmet::PhysicalContextMismatch { conflict } = found else {
        unreachable!()
    };
    assert_eq!(
        (conflict.family, conflict.key.as_str()),
        ("pathways", "tray")
    );
    assert!(
        conflict.expected[0].contains("[5.0,2.0,1.0]"),
        "{conflict:?}"
    );
    assert!(
        conflict.observed[0].contains("[6.0,2.0,1.0]"),
        "{conflict:?}"
    );
}

/// MPO12 to six LC duplex legs, four of them mated (the RT-ARCH-105 fanout),
/// carried by four logical connections through the single assembly segment.
fn assembly_fixture() -> FabricDef {
    use fabric_model::cable_assembly::{
        AssemblyPosition, AssemblyStrand, AssemblyTerminalRole as Role, AssemblyTermination,
        CableAssemblyDef, CableAssemblyTerminal, CABLE_ASSEMBLY_SCHEMA_VERSION,
    };
    let mut fabric = FabricDef::new("rt034-cable-assembly");
    fabric.record_graph_hierarchy_node("sw".into(), "sw".into(), None, NodeKind::Switch);
    for j in 0..4 {
        let host = format!("host{j}");
        fabric.record_graph_hierarchy_node(host.clone(), host, None, NodeKind::Compute);
    }
    fabric.finalize_graph_hierarchy().unwrap();
    fabric.add_switch(SwitchDef {
        name: "sw".into(),
        path: "sw".into(),
        tier: "leaf".into(),
        num_ports: 4,
        populated_ports: None,
        ports: (0..4).map(|j| port(&format!("sw/l{j}"), j)).collect(),
        location: None,
        position_3d: None,
        part: None,
        height_u: Some(1),
    });
    for j in 0..4 {
        fabric.add_compute(ComputeDef {
            name: format!("host{j}"),
            path: format!("host{j}"),
            num_nics: 1,
            ports: vec![port(&format!("host{j}/nic"), 0)],
            height_u: Some(1),
            ..Default::default()
        });
    }
    let terminal =
        |id: &str, role, connector: &str, positions, termination| CableAssemblyTerminal {
            id: id.into(),
            role,
            connector_type: Some(connector.into()),
            positions,
            termination,
        };
    let mut terminals = vec![terminal(
        "common",
        Role::Common,
        "Mpo12",
        12,
        AssemblyTermination::Mated {
            bind_port: "sw/l0".into(),
            lane_ports: (0..4).map(|j| format!("sw/l{j}")).collect(),
        },
    )];
    let mut strands = Vec::new();
    for leg in 0..6u16 {
        let id = format!("leg{leg}");
        let (tx, rx) = if leg < 4 {
            (leg, leg + 8)
        } else {
            (leg, leg + 2)
        };
        terminals.push(terminal(
            &id,
            Role::Branch,
            "LcDuplex",
            2,
            if leg < 4 {
                AssemblyTermination::Mated {
                    bind_port: format!("host{leg}/nic"),
                    lane_ports: vec![format!("host{leg}/nic")],
                }
            } else {
                AssemblyTermination::Unmated {}
            },
        ));
        strands.push((tx, id.clone(), 0));
        strands.push((rx, id, 1));
    }
    strands.sort();
    fabric.cable_assemblies = vec![CableAssemblyDef {
        schema_version: CABLE_ASSEMBLY_SCHEMA_VERSION,
        id: "fanout".into(),
        part: Some(part("MPO12-6LC")),
        medium: fabric_model::CableMedium::Fiber,
        length_nm: Some(fabric_model::Length::from_cm(500).unwrap()),
        terminals,
        strands: strands
            .into_iter()
            .map(|(position, terminal, leg_position)| AssemblyStrand {
                a: AssemblyPosition {
                    terminal: "common".into(),
                    position,
                },
                b: AssemblyPosition {
                    terminal,
                    position: leg_position,
                },
            })
            .collect(),
        members: Vec::new(),
    }];
    fabric.connections = (0..4)
        .map(|j| fabric_model::ConnectionDef {
            src_path: format!("sw/l{j}"),
            dst_path: format!("host{j}/nic"),
            positions: 2,
            length_nm: Some(fabric_model::Length::from_cm(500).unwrap()),
            length_unknown: None,
            cable_name: None,
            segment_cable_ids: vec!["fanout".into()],
            bundle_name: None,
            medium: fabric_model::CableMedium::Fiber,
            mate_key: None,
            polarity: None,
        })
        .collect();
    fabric
}

/// RT-ARCH-034 boxes 1/4 for an authored cable assembly, on the in-memory
/// `materialize` path. The streaming writer currently drops assemblies
/// (RT-ARCH-256); its source test follows that fix.
#[test]
fn authored_cable_assembly_rows_never_mint_after_deletion_or_mutation() {
    let fabric = assembly_fixture();
    let view = faithful(&fabric);
    assert_eq!(view.cable_assemblies.len(), 1);
    let assembly_row = |item: &MaterializedUnmet| match item {
        MaterializedUnmet::MissingPhysicalRow { family, .. }
        | MaterializedUnmet::PhantomPhysicalRow { family, .. } => *family == "cable_assemblies",
        _ => false,
    };
    type Forge = fn(&mut MaterializedView);
    let forgeries: [(&str, Forge); 6] = [
        ("deleted", |v| v.cable_assemblies.clear()),
        ("phantom", |v| {
            let mut extra = v.cable_assemblies[0].clone();
            extra.id = "invented".into();
            v.cable_assemblies.push(extra)
        }),
        ("length", |v| {
            v.cable_assemblies[0].length_nm = fabric_model::Length::from_cm(600)
        }),
        ("part", |v| {
            v.cable_assemblies[0].part = Some(part("FORGED"))
        }),
        ("strand map", |v| {
            let strands = &mut v.cable_assemblies[0].strands;
            let b = strands[0].b.clone();
            strands[0].b = strands[1].b.clone();
            strands[1].b = b;
        }),
        ("termination", |v| {
            v.cable_assemblies[0].terminals[5].termination =
                fabric_model::cable_assembly::AssemblyTermination::Unterminated {}
        }),
    ];
    for (label, forge) in forgeries {
        let mut forged = view.clone();
        forge(&mut forged);
        rejected(&fabric, forged, label, assembly_row);
    }
}

fn trunk_fixture() -> FabricDef {
    use fabric_model::{
        CableClassSpec, CableMedium, CableWeightOverrideSpec, ConnectorDef, PatchPanelDef, Pathway,
        PathwaySegment, SplitPolicy, TrunkWeightOverrideSpec,
    };
    let mut fabric = FabricDef::new("rt034-trunk-rows");
    fabric.cable_classes = BTreeMap::from([(
        "mpo8".to_string(),
        CableClassSpec {
            strands: Some(8),
            connector_type: Some("Mpo8".into()),
            media: Some("fiber".into()),
            weight_kg_per_m: Some(0.38),
            source: Some("vendor".into()),
            ..Default::default()
        },
    )]);
    fabric.cable_overrides.push(CableWeightOverrideSpec {
        selector: "trunk.*".into(),
        cable_class: Some("mpo8".into()),
        ..Default::default()
    });
    fabric.trunk_overrides.push(TrunkWeightOverrideSpec {
        selector: "trunk:leaf0->rack0".into(),
        weight_kg_per_m: Some(2.0),
        source: Some("measured".into()),
    });
    fabric.pathways.push(Pathway {
        id: Some("compute-to-leaf".into()),
        name: "Compute to leaf".into(),
        pathway_type: "tray".into(),
        description: None,
        room: None,
        max_kg_per_m: Some(40.0),
        max_fill_ratio: None,
        segments: vec![PathwaySegment {
            id: Some("main".into()),
            polyline: vec![[0.0, 2.0, 0.0], [4.0, 2.0, 0.0]],
            max_bundle_kg_per_m: Some(1.0),
            split_policy: Some(SplitPolicy::Auto),
            ..Default::default()
        }],
    });
    for (id, x) in [("rack0", 0.0), ("leaf0", 4.0)] {
        fabric.add_rack(RackDef {
            id: id.into(),
            row: None,
            position: Some(0),
            position_3d: Some(position(x, 0.0, 0.0)),
            rack_type: "compute".into(),
            template: None,
            part: None,
            rotation_udeg: None,
            orientation: None,
            envelope_mm: None,
        });
        fabric.add_panel(PatchPanelDef {
            front_ports: None,
            back_ports: None,
            geometry: None,
            row_layout: None,
            id: format!("{id}.pp"),
            rack_id: id.into(),
            positions: 4,
            connector_type: "Mpo8".into(),
            panel_type: "MPO8".into(),
            label: None,
            position_3d: None,
            height_u: Some(1),
            tray: None,
            part: None,
            modules: vec![],
            accessories: vec![],
            template: None,
            wiring: None,
            front_connector: None,
            back_connector: None,
            back_positions: None,
        });
        for i in 0..4 {
            fabric.add_connector(ConnectorDef {
                authored_cable_id: None,
                id: format!("{id}.pp.p{i}.front").into(),
                connector_type: "Mpo8".into(),
                bind_port: None,
                parent: None,
                parent_index: None,
                position: Some(position(x, 2.0, i as f64 * 0.02)),
                mate_key: Some(format!("trunk.{i}")),
                bundle_name: None,
                label: None,
                label_positions: None,
                length_m: Some(4.0),
                part: None,
                medium: Some(CableMedium::Fiber),
            });
        }
    }
    fabric
}

/// RT-ARCH-034 boxes 1/4: each trunk-group row deleted alone, and each fact of
/// each row mutated alone, is rejected.
#[test]
fn each_trunk_group_row_is_bound_by_deletion_and_mutation() {
    let fabric = trunk_fixture();
    let view = materialize(&fabric, MaterializeDefaults::default()).expect("materialize");
    let trunk = |unmet: &[MaterializedUnmet]| {
        unmet
            .iter()
            .any(|item| matches!(item, MaterializedUnmet::TrunkGroupProjectionInvalid { .. }))
    };
    assert!(!trunk(&validate_materialized(&fabric, &view)));
    assert_eq!(view.trunk_groups.len(), 2, "the override splits the trunk");
    type Forge = fn(&mut fabric_model::materialized::MvTrunkGroup);
    let mutations: [(&str, Forge); 9] = [
        ("id", |g| g.id.push_str("-forged")),
        ("rack direction", |g| {
            std::mem::swap(&mut g.source_rack_id, &mut g.dest_rack_id)
        }),
        ("cables", |g| drop(g.cables.pop())),
        ("cable count", |g| g.cable_count += 1),
        ("linear mass", |g| g.weight_kg_per_m += 0.25),
        ("total mass", |g| g.total_weight_kg += 1.0),
        ("limit", |g| g.max_bundle_kg_per_m = Some(9.0)),
        ("split index", |g| g.split_index += 1),
        ("violation", |g| g.violations.push("invented".into())),
    ];
    let trunk_unmet = |item: &MaterializedUnmet| {
        matches!(item, MaterializedUnmet::TrunkGroupProjectionInvalid { .. })
    };
    for index in 0..view.trunk_groups.len() {
        let mut deleted = view.clone();
        deleted.trunk_groups.remove(index);
        rejected(
            &fabric,
            deleted,
            &format!("row {index} deleted"),
            trunk_unmet,
        );
        for (label, forge) in mutations {
            let mut forged = view.clone();
            forge(&mut forged.trunk_groups[index]);
            rejected(
                &fabric,
                forged,
                &format!("row {index} {label}"),
                trunk_unmet,
            );
        }
    }
}

/// RT-ARCH-361: the explicitly constructed and checked built-in connector
/// catalog this test binds at every FabricDef trust root.
fn checked_connector_catalog() -> fabric_model::connector_geometry::CheckedConnectorCatalog {
    fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin()
        .expect("built-in connector catalog is checked")
}
