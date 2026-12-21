//! Shared fixtures for artifact-set and costed-BOM integration tests.
#![allow(dead_code)]

use fabric_engine::materialization::materialize;
use fabric_model::connector_id;
use fabric_model::schema::NodeKind;
use fabric_model::{
    CableMedium, ComputeDef, ConnectionDef, ConnectorDef, FabricDef, GraphHierarchyNodeDef,
    MaterializeDefaults, PartSpec, PatchPanelDef, PortDef, PortDirection, Provenance, RackDef,
    RackEquipmentDef, RackEquipmentRole, SwitchDef, Unverified,
};
use fabric_trust::{validate_fabricdef_root, validate_materialized_view, Validated};

/// Exact authored price fixture adapter.
pub fn price(text: &str, currency: &str) -> anyhow::Result<fabric_artifacts::Money> {
    Ok(fabric_artifacts::Money::parse_with_code(text, currency)?)
}

pub fn part(part_number: &str) -> PartSpec {
    PartSpec {
        manufacturer: "RackTwin".to_string(),
        part_number: part_number.to_string(),
        sku: None,
        vendor: None,
        model: None,
        description: None,
        uom: "ea".to_string(),
        qty: 1,
        tags: Vec::new(),
        unit_price: None,
        currency: None,
    }
}

fn add_direct_cable(
    fabric: &mut FabricDef,
    a: &str,
    b: &str,
    cable: &str,
    medium: CableMedium,
    connector_type: &str,
) {
    fabric.add_connection(ConnectionDef {
        src_path: a.into(),
        dst_path: b.into(),
        positions: 2,
        length_nm: Some(fabric_model::Length::from_cm(350).unwrap()),
        length_unknown: None,
        cable_name: Some(cable.into()),
        segment_cable_ids: Vec::new(),
        bundle_name: None,
        medium,
        mate_key: None,
        polarity: None,
    });
    for (bind, peer) in [(a, b), (b, a)] {
        fabric.add_connector(ConnectorDef {
            authored_cable_id: None,
            id: connector_id::direct(bind, peer),
            connector_type: connector_type.into(),
            bind_port: Some(bind.into()),
            parent: None,
            parent_index: None,
            position: None,
            mate_key: Some(cable.into()),
            bundle_name: None,
            label: None,
            label_positions: None,
            length_m: Some(3.5),
            part: None,
            medium: Some(medium),
        });
    }
}

/// One leaf with two downlinks: node0 over fiber and node1 over copper DAC.
/// Both links share connector type, strands and length, so only the exact
/// medium distinguishes their physical contracts.
pub fn mixed_media_fabric() -> FabricDef {
    let mut fabric = FabricDef::new("artifact-set-fixture");
    fabric.add_switch(SwitchDef {
        name: "leaf0".into(),
        path: "dc.leaf0".into(),
        tier: "leaf".into(),
        num_ports: 2,
        populated_ports: None,
        ports: (0..2)
            .map(|index| PortDef {
                index,
                path: format!("dc.leaf0.p{index}"),
                direction: PortDirection::Down,
            })
            .collect(),
        location: None,
        position_3d: None,
        part: Some(part("LEAF-SWITCH")),
        height_u: Some(1),
    });
    for index in 0..2 {
        fabric.add_compute(ComputeDef {
            name: format!("node{index}"),
            path: format!("dc.node{index}"),
            num_nics: 1,
            ports: vec![PortDef {
                index: 0,
                path: format!("dc.node{index}.nic0"),
                direction: PortDirection::Up,
            }],
            num_nvlink_ports: 0,
            nvlink_ports: Vec::new(),
            location: None,
            position_3d: None,
            part: Some(part("GPU-NODE")),
            height_u: Some(1),
        });
    }
    add_direct_cable(
        &mut fabric,
        "dc.node0.nic0",
        "dc.leaf0.p0",
        "CAB-FIBER-1",
        CableMedium::Fiber,
        "LcDuplex",
    );
    add_direct_cable(
        &mut fabric,
        "dc.node1.nic0",
        "dc.leaf0.p1",
        "CAB-DAC-1",
        CableMedium::Copper,
        "LcDuplex",
    );
    let mut order = 0u32;
    let mut hierarchy = Vec::new();
    for switch in &fabric.switches {
        hierarchy.push((switch.name.clone(), switch.path.clone(), NodeKind::Switch));
    }
    for compute in &fabric.computes {
        hierarchy.push((
            compute.name.clone(),
            compute.path.clone(),
            NodeKind::Compute,
        ));
    }
    for (local_id, path, kind) in hierarchy {
        fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
            local_id,
            path,
            parent_path: None,
            kind,
            logical_plane_ordinal: None,
            sibling_order: order,
            traversal_order: order,
        });
        order += 1;
    }
    fabric
}

pub fn trusted(fabric: FabricDef) -> Validated<fabric_model::MaterializedView> {
    let view = materialize(&fabric, MaterializeDefaults::default()).expect("materialize");
    let root = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &checked_connector_catalog(),
        Unverified::new(
            fabric,
            Provenance::with_source("artifact-set-test", "fabric"),
        ),
    )
    .expect("valid root");
    validate_materialized_view(
        &root,
        Unverified::new(view, Provenance::with_source("artifact-set-test", "view")),
    )
    .expect("validated view")
}

pub fn panel_fabric(panel_ids: &[&str]) -> FabricDef {
    let mut fabric = FabricDef::new("opaque-panel-identity-fixture");
    for (index, panel_id) in panel_ids.iter().enumerate() {
        let rack_id = format!("opaque-rack-{index}");
        fabric.add_rack(RackDef {
            id: rack_id.clone(),
            row: None,
            position: None,
            position_3d: None,
            rack_type: "standard".into(),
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
            id: (*panel_id).into(),
            rack_id: rack_id.clone(),
            positions: 1,
            connector_type: "LcDuplex".into(),
            panel_type: "patch".into(),
            label: None,
            position_3d: None,
            height_u: Some(1),
            tray: None,
            part: None,
            modules: Vec::new(),
            accessories: Vec::new(),
            template: None,
            wiring: None,
            front_connector: None,
            back_connector: None,
            back_positions: None,
        });
        fabric.record_graph_hierarchy_node(rack_id.clone(), rack_id.clone(), None, NodeKind::Rack);
        fabric.record_graph_hierarchy_node(
            (*panel_id).into(),
            (*panel_id).into(),
            Some(rack_id),
            NodeKind::PatchPanel,
        );
    }
    fabric
        .finalize_graph_hierarchy()
        .expect("finalize panel fixture hierarchy");
    fabric
}

/// [`mixed_media_fabric`] inside rack `dc.rack0` with exact rack-U
/// placements: leaf0 at U1, node0 at U3 and node1 at U5.
pub fn placed_mixed_media_fabric() -> FabricDef {
    let mut fabric = mixed_media_fabric();
    fabric.add_rack(RackDef {
        id: "dc.rack0".into(),
        row: None,
        position: None,
        position_3d: None,
        rack_type: "standard".into(),
        template: None,
        part: None,
        rotation_udeg: None,
        orientation: None,
        envelope_mm: None,
    });
    let devices: Vec<(String, String, NodeKind)> = fabric
        .graph_hierarchy
        .drain(..)
        .map(|node| (node.local_id, node.path, node.kind))
        .collect();
    fabric.record_graph_hierarchy_node("rack0".into(), "dc.rack0".into(), None, NodeKind::Rack);
    for (local_id, path, kind) in devices {
        fabric.record_graph_hierarchy_node(local_id, path, Some("dc.rack0".into()), kind);
    }
    fabric
        .finalize_graph_hierarchy()
        .expect("finalize placed mixed-media fixture hierarchy");
    for (device, start_u) in [("dc.leaf0", 1), ("dc.node0", 3), ("dc.node1", 5)] {
        fabric.device_rack_placements.insert(
            device.into(),
            fabric_model::RackPlacement {
                rack_path: "dc.rack0".into(),
                start_u,
                height_u: 1,
            },
        );
    }
    fabric
}

/// [`mixed_media_fabric`] with both links over fiber, CAB-FIBER-1 in bundle
/// `TRAY-1` and the other link in no bundle: the two cables differ only in
/// facts the schedule projection omits.
pub fn bundle_only_difference_fabric() -> FabricDef {
    let mut fabric = mixed_media_fabric();
    for connection in &mut fabric.connections {
        connection.medium = CableMedium::Fiber;
        if connection.cable_name.as_deref() == Some("CAB-FIBER-1") {
            connection.bundle_name = Some("TRAY-1".into());
        }
    }
    for connector in &mut fabric.connectors {
        connector.medium = Some(CableMedium::Fiber);
        if connector.mate_key.as_deref() == Some("CAB-FIBER-1") {
            connector.bundle_name = Some("TRAY-1".into());
        }
    }
    fabric
}

/// One rack (`dc.rack0`, rack type `standard`) holding two part-less 1U
/// power shelves and one 2U cooling unit with part `CDU-1`.
pub fn rack_equipment_fabric() -> FabricDef {
    let mut fabric = FabricDef::new("rack-equipment-fixture");
    fabric.add_rack(RackDef {
        id: "dc.rack0".into(),
        row: None,
        position: None,
        position_3d: None,
        rack_type: "standard".into(),
        template: None,
        part: None,
        rotation_udeg: None,
        orientation: None,
        envelope_mm: None,
    });
    fabric.record_graph_hierarchy_node("rack0".into(), "dc.rack0".into(), None, NodeKind::Rack);
    for (local, role, height_u, part_number) in [
        ("power0", RackEquipmentRole::Power, 1, None),
        ("power1", RackEquipmentRole::Power, 1, None),
        ("cooling0", RackEquipmentRole::Cooling, 2, Some("CDU-1")),
    ] {
        let path = format!("dc.rack0.{local}");
        fabric.rack_equipment.push(RackEquipmentDef {
            path: path.clone(),
            rack_path: "dc.rack0".into(),
            role,
            height_u,
            part: part_number.map(part),
            module_positions: None,
        });
        fabric.record_graph_hierarchy_node(
            local.into(),
            path,
            Some("dc.rack0".into()),
            NodeKind::RackEquipment,
        );
    }
    fabric
        .finalize_graph_hierarchy()
        .expect("finalize rack equipment fixture hierarchy");
    fabric
}

/// Three part-less, unconnected switch-class devices whose tiers are `leaf`,
/// `gpu` and `nvlink` and whose hierarchy kinds are `Switch`, `Gpu` and
/// `NvSwitch`; the GPU and NVSwitch carry their auxiliary switch kinds, and
/// the NVSwitch has no ports.
pub fn device_kind_fabric() -> FabricDef {
    let mut fabric = FabricDef::new("device-kind-fixture");
    let devices = [
        ("leaf0", "leaf", NodeKind::Switch),
        ("gpu0", "gpu", NodeKind::Gpu),
        ("nvsw0", "nvlink", NodeKind::NvSwitch),
    ];
    for &(name, tier, _) in &devices {
        // An NVLink-tier port is owned through internal topology bindings,
        // which this BOM fixture does not model, so the NVSwitch has none.
        let ports = if tier == "nvlink" {
            Vec::new()
        } else {
            vec![PortDef {
                index: 0,
                path: format!("dc.{name}.p0"),
                direction: PortDirection::Down,
            }]
        };
        fabric.add_switch(SwitchDef {
            name: name.into(),
            path: format!("dc.{name}"),
            tier: tier.into(),
            num_ports: ports.len() as u32,
            populated_ports: None,
            ports,
            location: None,
            position_3d: None,
            part: None,
            height_u: Some(1),
        });
    }
    for (order, (name, _, kind)) in devices.into_iter().enumerate() {
        // Producers record GPU and NVSwitch hierarchy kinds together with
        // their sparse auxiliary switch kind (`record_hierarchy_node_kind`);
        // the NVLink envelope and the reserved `nvlink` tier read that typed
        // marker.
        if matches!(kind, NodeKind::Gpu | NodeKind::NvSwitch) {
            fabric
                .auxiliary_switch_kinds
                .insert(format!("dc.{name}"), kind.clone());
        }
        fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
            local_id: name.into(),
            path: format!("dc.{name}"),
            parent_path: None,
            kind,
            logical_plane_ordinal: None,
            sibling_order: order as u32,
            traversal_order: order as u32,
        });
    }
    fabric
}

/// Read a CSV file into header-keyed rows.
pub fn csv_maps(path: &std::path::Path) -> Vec<std::collections::BTreeMap<String, String>> {
    csv_maps_from_bytes(&std::fs::read(path).expect("read CSV"))
}

/// Parse CSV bytes into header-keyed rows.
pub fn csv_maps_from_bytes(bytes: &[u8]) -> Vec<std::collections::BTreeMap<String, String>> {
    let mut reader = csv::Reader::from_reader(bytes);
    let headers = reader.headers().expect("CSV header").clone();
    reader
        .records()
        .map(|record| {
            let record = record.expect("CSV record");
            headers
                .iter()
                .zip(record.iter())
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
                .collect()
        })
        .collect()
}

/// The CSV header of a file.
pub fn csv_header(path: &std::path::Path) -> Vec<String> {
    let mut reader = csv::Reader::from_path(path).expect("open CSV");
    reader
        .headers()
        .expect("CSV header")
        .iter()
        .map(ToOwned::to_owned)
        .collect()
}

/// The `bom.csv` v3 columns.
pub const BOM_V3_COLUMNS: [&str; 20] = [
    "category",
    "description",
    "specification",
    "part_status",
    "manufacturer",
    "part_number",
    "model",
    "vendor",
    "sku",
    "uom",
    "role",
    "connector_a",
    "connector_b",
    "medium",
    "strands",
    "length_m",
    "form_factor",
    "capacity_gbps",
    "height_u",
    "quantity",
];

/// RT-ARCH-361: the explicitly constructed and checked built-in connector
/// catalog this test binds at every FabricDef trust root.
fn checked_connector_catalog() -> fabric_model::connector_geometry::CheckedConnectorCatalog {
    fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin()
        .expect("built-in connector catalog is checked")
}
