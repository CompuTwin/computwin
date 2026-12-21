use fabric_engine::materialization::materialize;
use fabric_model::schema::{NodeKind, WiringPattern, WiringPatternName};
use fabric_model::{
    CableMedium, ComputeDef, ConnectionDef, ConnectorDef, FabricDef, GraphHierarchyNodeDef,
    PatchPanelDef, PortDef, PortDirection, PositionDef, RackDef, SwitchDef,
};
use fabric_reconcile::{Lens, ObservedTopology};
use fabric_viewer::state::AppState;

fn connector(
    id: fabric_model::connector_id::ConnectorId,
    bind_port: Option<&str>,
    mate_key: Option<&str>,
) -> ConnectorDef {
    ConnectorDef {
        authored_cable_id: None,
        id,
        connector_type: "LcDuplex".into(),
        bind_port: bind_port.map(str::to_string),
        parent: None,
        parent_index: None,
        position: None,
        mate_key: mate_key.map(str::to_string),
        bundle_name: None,
        label: None,
        label_positions: None,
        length_m: Some(1.0),
        part: None,
        medium: mate_key.map(|_| CableMedium::Fiber),
    }
}

fn connection(medium: CableMedium) -> ConnectionDef {
    ConnectionDef {
        src_path: "DC.source.p0".into(),
        dst_path: "DC.destination.p0".into(),
        positions: if medium == CableMedium::Copper { 1 } else { 2 },
        length_nm: Some(fabric_model::Length::from_cm(100).unwrap()),
        length_unknown: None,
        cable_name: Some("physical-link".into()),
        segment_cable_ids: Vec::new(),
        bundle_name: None,
        medium,
        mate_key: Some("physical-link".into()),
        polarity: None,
    }
}

fn direct_fabric() -> FabricDef {
    let mut fabric = FabricDef::default();
    let link = connection(CableMedium::Fiber);
    fabric.racks.push(RackDef {
        id: "DC.rack".into(),
        row: Some("DC.row".into()),
        position: Some(0),
        position_3d: None,
        rack_type: "standard".into(),
        template: None,
        part: None,
        rotation_udeg: None,
        orientation: None,
        envelope_mm: None,
    });
    fabric.add_compute(ComputeDef {
        name: "source".into(),
        path: "DC.source".into(),
        num_nics: 1,
        ports: vec![PortDef {
            index: 0,
            path: link.src_path.clone(),
            direction: PortDirection::Up,
        }],
        height_u: Some(1),
        ..ComputeDef::default()
    });
    fabric.add_switch(SwitchDef {
        name: "destination".into(),
        path: "DC.destination".into(),
        tier: "leaf".into(),
        num_ports: 1,
        ports: vec![PortDef {
            index: 0,
            path: link.dst_path.clone(),
            direction: PortDirection::Down,
        }],
        height_u: Some(1),
        ..SwitchDef::default()
    });
    fabric.graph_hierarchy = vec![
        GraphHierarchyNodeDef {
            local_id: "DC".into(),
            path: "DC".into(),
            parent_path: None,
            kind: NodeKind::Datacenter,
            logical_plane_ordinal: None,
            sibling_order: 0,
            traversal_order: 0,
        },
        GraphHierarchyNodeDef {
            local_id: "row".into(),
            path: "DC.row".into(),
            parent_path: Some("DC".into()),
            kind: NodeKind::Row,
            logical_plane_ordinal: None,
            sibling_order: 0,
            traversal_order: 1,
        },
        GraphHierarchyNodeDef {
            local_id: "rack".into(),
            path: "DC.rack".into(),
            parent_path: Some("DC.row".into()),
            kind: NodeKind::Rack,
            logical_plane_ordinal: None,
            sibling_order: 0,
            traversal_order: 2,
        },
        GraphHierarchyNodeDef {
            local_id: "destination".into(),
            path: "DC.destination".into(),
            parent_path: Some("DC.rack".into()),
            kind: NodeKind::Switch,
            logical_plane_ordinal: None,
            sibling_order: 0,
            traversal_order: 3,
        },
        GraphHierarchyNodeDef {
            local_id: "source".into(),
            path: "DC.source".into(),
            parent_path: Some("DC.rack".into()),
            kind: NodeKind::Compute,
            logical_plane_ordinal: None,
            sibling_order: 1,
            traversal_order: 4,
        },
    ];
    let mut source = connector(
        fabric_model::connector_id::direct(&link.src_path, &link.dst_path),
        Some(&link.src_path),
        link.mate_key.as_deref(),
    );
    source.position = Some(PositionDef {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    });
    let mut destination = connector(
        fabric_model::connector_id::direct(&link.dst_path, &link.src_path),
        Some(&link.dst_path),
        link.mate_key.as_deref(),
    );
    destination.position = Some(PositionDef {
        x: 1.0,
        y: 0.0,
        z: 0.0,
    });
    fabric.connectors = vec![source, destination];
    fabric.connections.push(link);
    fabric
}

fn app_state_error(fabric: FabricDef) -> String {
    match AppState::from_fabric(fabric) {
        Ok(_) => panic!("viewer state unexpectedly accepted invalid physical metadata"),
        Err(error) => format!("{error:#}"),
    }
}

/// RT-ARCH-145: compute port-bank indices are taken from the current native
/// producer instead of being written by hand. Native Verilog lowering
/// (RT-ARCH-138) numbers `ports` and `nvlink_ports` as independent 0-based
/// banks; this returns the `PortDef.index` sequence of each bank for the first
/// compute of a canonical native NVLink project that has both banks.
fn native_compute_bank_indices() -> &'static (Vec<u32>, Vec<u32>) {
    static BANKS: std::sync::OnceLock<(Vec<u32>, Vec<u32>)> = std::sync::OnceLock::new();
    BANKS.get_or_init(|| {
        let design = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/designs/nvl72-one-rack/design.v");
        let archive = tempfile::tempdir().unwrap();
        fabric_engine::model_store::physical::build_archive(
            &design,
            archive.path(),
            fabric_model::optical::ConstraintMode::Strict,
            false,
        )
        .unwrap_or_else(|error| panic!("native NVLink producer must compile: {error:#}"));
        let (_seal, db) =
            fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
        let fabric = fabric_engine::model_store::physical::load_primary(&db)
            .unwrap()
            .fabric()
            .unwrap();
        let compute = fabric
            .computes
            .iter()
            .find(|compute| !compute.ports.is_empty() && !compute.nvlink_ports.is_empty())
            .expect("native producer emits a compute with interface and NVLink banks");
        (
            compute.ports.iter().map(|port| port.index).collect(),
            compute.nvlink_ports.iter().map(|port| port.index).collect(),
        )
    })
}

// Independent typed physical fixture: three racks, two two-GPU computes and
// two NVSwitches per rack, two links per GPU/switch pair. These illustrative
// cable mechanics test reload; they make no claims about a vendor assembly.
// Compute port indices follow the native producer (see above).
fn physical_nvlink_fabric() -> FabricDef {
    let (native_interface_indices, native_nvlink_indices) = native_compute_bank_indices();
    assert!(!native_interface_indices.is_empty());
    assert!(native_nvlink_indices.len() >= 8);
    let mut fabric = FabricDef::default();
    let mut add_node = |path: &str, parent: Option<&str>, kind: NodeKind| {
        let order = fabric.graph_hierarchy.len() as u32;
        fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
            local_id: path.rsplit('/').next().unwrap().into(),
            path: path.into(),
            parent_path: parent.map(str::to_owned),
            kind,
            logical_plane_ordinal: None,
            sibling_order: order,
            traversal_order: order,
        });
    };
    add_node("DC", None, NodeKind::Datacenter);
    add_node("DC/row", Some("DC"), NodeKind::Row);
    for rack in 0..3 {
        let owner = format!("DC/row/rack{rack}");
        add_node(&owner, Some("DC/row"), NodeKind::Rack);
        for compute in 0..2 {
            add_node(
                &format!("{owner}/compute{compute}"),
                Some(&owner),
                NodeKind::Compute,
            );
        }
        for switch in 0..2 {
            add_node(
                &format!("{owner}/switch{switch}"),
                Some(&owner),
                NodeKind::NvSwitch,
            );
        }
    }
    add_node("DC/row/rack0/leaf", Some("DC/row/rack0"), NodeKind::Switch);
    let port = |index, path| PortDef {
        index,
        path,
        direction: PortDirection::Fabric,
    };
    fabric.add_switch(SwitchDef {
        name: "leaf".into(),
        path: "DC/row/rack0/leaf".into(),
        tier: "leaf".into(),
        num_ports: 6,
        height_u: Some(1),
        ports: (0..6)
            .map(|i| port(i, format!("DC/row/rack0/leaf/p{i}")))
            .collect(),
        ..SwitchDef::default()
    });
    for rack in 0..3 {
        let owner = format!("DC/row/rack{rack}");
        fabric.racks.push(RackDef {
            id: owner.clone(),
            row: Some("DC/row".into()),
            position: Some(rack),
            position_3d: None,
            rack_type: "illustrative".into(),
            template: None,
            part: None,
            rotation_udeg: None,
            orientation: None,
            envelope_mm: None,
        });
        for compute in 0..2 {
            let path = format!("{owner}/compute{compute}");
            fabric.add_compute(ComputeDef {
                name: format!("compute{compute}"),
                path: path.clone(),
                num_nics: 1,
                ports: vec![port(native_interface_indices[0], format!("{path}/nic0"))],
                num_nvlink_ports: 8,
                nvlink_ports: (0..8)
                    .map(|i| port(native_nvlink_indices[i], format!("{path}/nvlink{i}")))
                    .collect(),
                height_u: Some(1),
                ..ComputeDef::default()
            });
            fabric.connections.push(ConnectionDef {
                src_path: format!("{path}/nic0"),
                dst_path: format!("DC/row/rack0/leaf/p{}", rack * 2 + compute),
                positions: 2,
                length_nm: Some(fabric_model::Length::from_cm(200).unwrap()),
                length_unknown: None,
                medium: CableMedium::Fiber,
                ..connection(CableMedium::Fiber)
            });
            for gpu in 0..2 {
                for switch in 0..2 {
                    for lane in 0..2 {
                        fabric.connections.push(ConnectionDef {
                            src_path: format!("{path}/nvlink{}", gpu * 4 + switch * 2 + lane),
                            dst_path: format!(
                                "{owner}/switch{switch}/p{}",
                                compute * 4 + gpu * 2 + lane
                            ),
                            positions: 1,
                            length_nm: Some(fabric_model::Length::from_cm(37).unwrap()),
                            length_unknown: None,
                            medium: CableMedium::Copper,
                            ..connection(CableMedium::Copper)
                        });
                    }
                }
            }
        }
        for switch in 0..2 {
            let path = format!("{owner}/switch{switch}");
            fabric
                .auxiliary_switch_kinds
                .insert(path.clone(), NodeKind::NvSwitch);
            fabric.add_switch(SwitchDef {
                name: format!("switch{switch}"),
                path: path.clone(),
                tier: "nvlink".into(),
                num_ports: 8,
                height_u: Some(1),
                ports: (0..8).map(|i| port(i, format!("{path}/p{i}"))).collect(),
                ..SwitchDef::default()
            });
        }
    }
    for (ordinal, link) in fabric.connections.iter_mut().enumerate() {
        let key = format!("illustrative-cable-{ordinal}");
        link.cable_name = Some(key.clone());
        link.mate_key = Some(key.clone());
        for (endpoint, peer) in [
            (&link.src_path, &link.dst_path),
            (&link.dst_path, &link.src_path),
        ] {
            let mut end = connector(
                fabric_model::connector_id::direct(endpoint, peer),
                Some(endpoint),
                Some(&key),
            );
            end.connector_type = if link.medium == CableMedium::Copper {
                "Simplex"
            } else {
                "LcDuplex"
            }
            .into();
            end.medium = Some(link.medium);
            end.length_m = Some(link.length_nm.unwrap().meters());
            fabric.connectors.push(end);
        }
    }
    assert_eq!(fabric.computes.len(), 6);
    assert_eq!(fabric.auxiliary_switch_kinds.len(), 6);
    assert_eq!(
        fabric
            .connections
            .iter()
            .filter(|c| c.medium == CableMedium::Copper)
            .count(),
        48
    );
    assert_eq!(fabric.connections.len(), 54);
    fabric
}

#[test]
fn app_state_rejects_an_invalid_connector_index_during_construction() {
    let mut fabric = direct_fabric();
    fabric.connectors[1].bind_port = fabric.connectors[0].bind_port.clone();

    let error = match AppState::from_fabric(fabric) {
        Ok(_) => panic!("viewer state must not cache an invalid connector index"),
        Err(error) => format!("{error:#}"),
    };
    assert!(error.contains("connector index is invalid"), "{error}");
    assert!(error.contains("duplicate bind_port"), "{error}");
}

#[test]
fn app_state_rejects_non_nvlink_connection_without_connectors() {
    let mut fabric = FabricDef::default();
    fabric.connections.push(connection(CableMedium::Fiber));

    let error = app_state_error(fabric);
    assert!(
        error.contains("physical route validation failed"),
        "{error}"
    );
    assert!(error.contains("DC.source.p0"), "{error}");
}

#[test]
fn observed_state_constructor_rejects_non_nvlink_connection_without_connectors() {
    let mut fabric = FabricDef::default();
    fabric.connections.push(connection(CableMedium::Fiber));
    let observed: ObservedTopology = serde_json::from_str(
        r#"{"name":"empty-observation","gathered_at":"2026-07-09T00:00:00Z","devices":[],"links":[]}"#,
    )
    .expect("parse empty observed topology");

    let error = match AppState::from_fabric_with_observed(fabric, &observed, Lens::Mixed) {
        Ok(_) => panic!("observed viewer state accepted missing physical coverage"),
        Err(error) => format!("{error:#}"),
    };
    assert!(
        error.contains("physical route validation failed"),
        "{error}"
    );
}

#[test]
fn app_state_rejects_incomplete_panel_connector_route() {
    use fabric_model::connector_id::PanelSide;

    let mut fabric = direct_fabric();
    let link = fabric.connections[0].clone();
    let panel_id = "DC.panel0";
    fabric.panels.push(PatchPanelDef {
        front_ports: None,
        back_ports: None,
        geometry: None,
        row_layout: None,
        id: panel_id.into(),
        rack_id: "DC.rack".into(),
        positions: 1,
        connector_type: "LcDuplex".into(),
        panel_type: "test".into(),
        label: None,
        position_3d: None,
        height_u: Some(1),
        tray: None,
        part: None,
        modules: Vec::new(),
        accessories: Vec::new(),
        template: None,
        wiring: Some(WiringPattern::Named(WiringPatternName::StraightThrough)),
        front_connector: None,
        back_connector: None,
        back_positions: Some(1),
    });
    fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
        local_id: "panel0".into(),
        path: panel_id.into(),
        parent_path: Some("DC.rack".into()),
        kind: NodeKind::PatchPanel,
        logical_plane_ordinal: None,
        sibling_order: 2,
        traversal_order: 5,
    });
    fabric.connectors = vec![
        connector(
            fabric_model::connector_id::direct(&link.src_path, panel_id),
            Some(&link.src_path),
            Some("source-patch"),
        ),
        connector(
            fabric_model::connector_id::panel_face(panel_id, 0, PanelSide::Front),
            None,
            Some("source-patch"),
        ),
    ];

    let error = app_state_error(fabric);
    assert!(
        error.contains("physical route validation failed"),
        "{error}"
    );
    assert!(error.contains("DC.panel0"), "{error}");
}

#[test]
fn app_state_accepts_complete_direct_connector_route() {
    AppState::from_fabric(direct_fabric()).expect("complete direct connector route must validate");
}

#[test]
fn native_exact_packed_lookup_matches_materialized_public_id() {
    let state = AppState::from_fabric(direct_fabric()).expect("valid direct viewer state");
    let cable_id = state.materialized().cables[0].id.clone();
    let unknown = "same-suffix-but-unknown42".to_string();
    let response =
        fabric_viewer::api::resolve_cable_positions(&state, &[cable_id.clone(), unknown.clone()])
            .expect("valid packed state");

    assert_eq!(response.cables.len(), 1);
    assert_eq!(response.cables[0].cable_id, cable_id);
    assert_eq!(response.cables[0].cable_index, 0);
    assert_eq!(response.not_found, vec![unknown]);
}

#[test]
fn materialized_reload_rejects_duplicate_public_cable_ids() {
    let mut materialized =
        materialize(&direct_fabric(), Default::default()).expect("materialize valid pair");
    materialized.cables.push(materialized.cables[0].clone());

    let error = AppState::from_materialized_view(materialized)
        .err()
        .expect("duplicate public cable IDs must fail state validation");
    assert!(
        format!("{error:#}").contains("duplicate materialized public cable identity"),
        "{error:#}"
    );
}

#[test]
fn app_state_rejects_connectorless_nvlink_connection() {
    let mut fabric = FabricDef::default();
    for (path, kind) in [
        ("DC.source", NodeKind::Gpu),
        ("DC.destination", NodeKind::NvSwitch),
    ] {
        fabric
            .auxiliary_switch_kinds
            .insert(path.into(), kind.clone());
        let ordinal = fabric.graph_hierarchy.len() as u32;
        fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
            local_id: path.into(),
            path: path.into(),
            parent_path: None,
            kind,
            logical_plane_ordinal: None,
            sibling_order: ordinal,
            traversal_order: ordinal,
        });
        fabric.add_switch(SwitchDef {
            name: path.rsplit('.').next().unwrap().into(),
            path: path.into(),
            tier: "nvlink".into(),
            num_ports: 1,
            height_u: Some(1),
            ports: vec![PortDef {
                index: 0,
                path: format!("{path}.p0"),
                direction: PortDirection::Fabric,
            }],
            ..SwitchDef::default()
        });
    }
    fabric.connections.push(connection(CableMedium::Copper));

    let error = app_state_error(fabric);
    assert!(
        error.contains(
            "physical route validation failed for connection 'DC.source.p0 -> DC.destination.p0'"
        ),
        "{error}"
    );
    assert!(
        error.contains("NVLink physical refinement is invalid"),
        "{error}"
    );
    assert!(
        error.contains("missing canonical source connector for 'DC.source.p0'"),
        "{error}"
    );
}

#[test]
fn materialized_reload_accepts_exact_physical_nvlink_fabric() {
    let fabric = physical_nvlink_fabric();
    AppState::from_fabric(fabric.clone()).expect("source-backed NVLink fabric must validate");

    let materialized = materialize(&fabric, Default::default()).expect("materialize NVLink fabric");
    let before = serde_json::to_value(&materialized).unwrap();
    let reloaded = AppState::from_materialized_view(materialized)
        .expect("materialized-only NVLink fabric must preserve exact physical evidence");
    assert_eq!(
        serde_json::to_value(reloaded.materialized()).unwrap(),
        before
    );
    assert_eq!(reloaded.materialized().cables.len(), 54);
    for original in &fabric.computes {
        let restored = reloaded
            .fabric()
            .computes
            .iter()
            .find(|compute| compute.path == original.path)
            .unwrap();
        assert_eq!(
            serde_json::to_value(&restored.ports).unwrap(),
            serde_json::to_value(&original.ports).unwrap()
        );
        assert_eq!(
            serde_json::to_value(&restored.nvlink_ports).unwrap(),
            serde_json::to_value(&original.nvlink_ports).unwrap()
        );
    }
}

/// RT-ARCH-145 negative control: the bank-local NVLink index check must still
/// reject the pre-RT-ARCH-138 offset convention (NVLink after the interface
/// bank) and a single out-of-order record, naming the exact record.
// The producer path: a native Verilog design with an NVLink domain must yield
// NVLink evidence the viewer reloads exactly.
fn expanded_nvlink_fabric() -> FabricDef {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &root.join("examples/designs/nvl72-one-rack/design.v"),
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .expect("compile native NVLink viewer design");
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let fabric = fabric_engine::model_store::physical::load_primary(&db)
        .unwrap()
        .fabric()
        .unwrap();
    // Native NVLink is carried by the typed internal topology and per-compute
    // port banks, not by physical connection rows.
    assert!(
        fabric.internal_topology.is_some(),
        "fixture must exercise typed NVLink connectivity"
    );
    fabric
}

#[test]
fn materialized_reload_accepts_exact_expanded_nvlink_fabric() {
    let fabric = expanded_nvlink_fabric();
    AppState::from_fabric(fabric.clone()).expect("source-backed NVLink fabric must validate");

    let materialized = materialize(&fabric, Default::default()).expect("materialize NVLink fabric");
    let before = serde_json::to_value(&materialized).unwrap();
    let state = AppState::from_materialized_view(materialized)
        .expect("materialized-only NVLink fabric must preserve exact physical evidence");
    assert_eq!(serde_json::to_value(state.materialized()).unwrap(), before);
    let reloaded = state.fabric();
    let computes = |fabric: &FabricDef| -> Vec<ComputeDef> {
        fabric
            .computes
            .iter()
            .chain(fabric.groups.iter().flat_map(|group| group.computes.iter()))
            .cloned()
            .collect()
    };
    let original = computes(&fabric);
    assert!(
        original
            .iter()
            .any(|compute| !compute.nvlink_ports.is_empty()),
        "expanded fixture must carry an NVLink port bank"
    );
    for compute in &original {
        let restored = computes(reloaded)
            .into_iter()
            .find(|candidate| candidate.path == compute.path)
            .unwrap_or_else(|| panic!("reload dropped compute {}", compute.path));
        assert_eq!(
            serde_json::to_value(&restored.ports).unwrap(),
            serde_json::to_value(&compute.ports).unwrap(),
            "{}",
            compute.path
        );
        assert_eq!(
            serde_json::to_value(&restored.nvlink_ports).unwrap(),
            serde_json::to_value(&compute.nvlink_ports).unwrap(),
            "{}",
            compute.path
        );
    }
}

#[test]
fn materialized_reload_rejects_wrong_nvlink_port_index() {
    let fabric = physical_nvlink_fabric();
    let pristine = materialize(&fabric, Default::default()).expect("materialize NVLink fabric");
    let compute = pristine
        .devices
        .iter()
        .position(|device| !device.ports.is_empty() && !device.nvlink_ports.is_empty())
        .expect("fixture materializes a compute with both port banks");
    let path = pristine.devices[compute].path.clone();
    let interface_count = u32::try_from(pristine.devices[compute].ports.len()).unwrap();
    assert!(interface_count > 0);

    let mut offset = pristine.clone();
    for (ordinal, port) in offset.devices[compute].nvlink_ports.iter_mut().enumerate() {
        port.index = interface_count + u32::try_from(ordinal).unwrap();
    }
    let mut swapped = pristine.clone();
    swapped.devices[compute].nvlink_ports[3].index = 4;
    for (materialized, record, index) in [(offset, 0, interface_count), (swapped, 3, 4)] {
        let error = AppState::from_materialized_view(materialized)
            .err()
            .expect("a wrong NVLink PortDef index must fail closed");
        let error = format!("{error:#}");
        assert!(
            error.contains(&format!(
                "materialized device '{path}' NVLink port record {record} has index {index}, expected {record}"
            )),
            "{error}"
        );
    }
}

/// RT-ARCH-146: the wrong-index NVLink fabrics a direct load must refuse.
/// Returns `(name, fabric, compute path, record, index)` for the
/// pre-RT-ARCH-138 offset bank (`num_nics + ordinal`) and for one record out
/// of order (record 3 numbered 4).
fn wrong_nvlink_index_fabrics() -> Vec<(&'static str, FabricDef, String, usize, u32)> {
    let pristine = physical_nvlink_fabric();
    let compute = pristine
        .computes
        .iter()
        .position(|compute| !compute.ports.is_empty() && !compute.nvlink_ports.is_empty())
        .expect("fixture has a compute with both port banks");
    let path = pristine.computes[compute].path.clone();
    let interface_count = u32::try_from(pristine.computes[compute].ports.len()).unwrap();
    assert!(interface_count > 0);

    let mut offset = pristine.clone();
    for (ordinal, port) in offset.computes[compute].nvlink_ports.iter_mut().enumerate() {
        port.index = interface_count + u32::try_from(ordinal).unwrap();
    }
    let mut out_of_order = pristine;
    out_of_order.computes[compute].nvlink_ports[3].index = 4;
    vec![
        ("offset", offset, path.clone(), 0, interface_count),
        ("out-of-order", out_of_order, path, 3, 4),
    ]
}

fn assert_wrong_nvlink_index_error(
    error: anyhow::Error,
    case: &str,
    path: &str,
    record: usize,
    index: u32,
) {
    let error = format!("{error:#}");
    assert!(
        error.contains(&format!(
            "device '{path}' NVLink port record {record} has index {index}, expected {record}"
        )),
        "{case}: {error}"
    );
}

/// RT-ARCH-146: `AppState::from_fabric` must apply the same bank-local
/// NVLink index rule as the materialized reload.
#[test]
fn direct_load_rejects_offset_nvlink_port_index() {
    let (case, fabric, path, record, index) = wrong_nvlink_index_fabrics().remove(0);
    assert_eq!(case, "offset");
    let error = AppState::from_fabric(fabric)
        .err()
        .expect("direct load must reject the pre-RT-ARCH-138 NVLink offset");
    assert_wrong_nvlink_index_error(error, case, &path, record, index);
}

#[test]
fn direct_load_rejects_out_of_order_nvlink_port_index() {
    let (case, fabric, path, record, index) = wrong_nvlink_index_fabrics().remove(1);
    assert_eq!(case, "out-of-order");
    let error = AppState::from_fabric(fabric)
        .err()
        .expect("direct load must reject an out-of-order NVLink index");
    assert_wrong_nvlink_index_error(error, case, &path, record, index);
}

/// RT-ARCH-146: the desired-plus-observed constructor is also a direct load.
#[test]
fn observed_direct_load_rejects_wrong_nvlink_port_index() {
    let observed: ObservedTopology = serde_json::from_str(
        r#"{"name":"empty-observation","gathered_at":"2026-07-09T00:00:00Z","devices":[],"links":[]}"#,
    )
    .expect("parse empty observed topology");
    AppState::from_fabric_with_observed(physical_nvlink_fabric(), &observed, Lens::Mixed)
        .expect("observed load accepts the producer-numbered NVLink fabric");
    for (case, fabric, path, record, index) in wrong_nvlink_index_fabrics() {
        let error = AppState::from_fabric_with_observed(fabric, &observed, Lens::Mixed)
            .err()
            .unwrap_or_else(|| panic!("{case}: observed load must reject a wrong NVLink index"));
        assert_wrong_nvlink_index_error(error, case, &path, record, index);
    }
}

#[test]
fn materialized_reload_rejects_nvlink_without_exact_nvswitch_type() {
    let fabric = physical_nvlink_fabric();
    let mut materialized =
        materialize(&fabric, Default::default()).expect("materialize NVLink fabric");
    let nvswitch = materialized
        .devices
        .iter_mut()
        .find(|device| device.node_kind == NodeKind::NvSwitch)
        .expect("fixture materializes a typed NVSwitch");
    nvswitch.node_kind = NodeKind::Switch;

    for reversed in [false, true] {
        let mut candidate = materialized.clone();
        if reversed {
            for cable in &mut candidate.cables {
                std::mem::swap(&mut cable.connector_a, &mut cable.connector_b);
            }
        }
        let error = AppState::from_materialized_view(candidate)
            .err()
            .expect("materialized NVLink cable must retain exact typed NVSwitch ownership");
        let error = format!("{error:#}");
        assert!(
            error.contains("NVLink physical refinement is invalid"),
            "{error}"
        );
        assert!(error.contains("is not a typed NVLink endpoint"), "{error}");
    }
}

#[test]
fn materialized_reload_rejects_mated_faces_with_different_strand_counts() {
    let mut materialized =
        materialize(&direct_fabric(), Default::default()).expect("materialize valid pair");
    materialized.connectors[1].connector_type = "Mpo8".into();
    materialized.connectors[1].capacity = 8;

    let error = match AppState::from_materialized_view(materialized) {
        Ok(_) => panic!("direct reload must reject unequal mated face capacities"),
        Err(error) => format!("{error:#}"),
    };
    assert!(error.contains("connector index is invalid"), "{error}");
    assert!(error.contains("strand capacities differ"), "{error}");
    assert!(error.contains("2 vs 8"), "{error}");
}
