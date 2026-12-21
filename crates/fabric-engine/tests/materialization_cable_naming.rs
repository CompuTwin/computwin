//! Cable naming over constructed materialized views (RT-ARCH-050).
//!
//! Moved verbatim from `fabric-dsl/src/cable_naming.rs` unit tests by
//! RT-ARCH-066: these tests construct a `MaterializedView`, and construction
//! is owned by `fabric_engine::materialization`, which `fabric-dsl`'s own unit
//! tests cannot call.

use fabric_model::cable_naming::stamp_cable_names;
use fabric_model::{CableMedium, ConnectorDef, FabricDef, MaterializeDefaults, MaterializedView};

fn conn(id: &str, bind_port: Option<&str>, mate_key: Option<&str>) -> ConnectorDef {
    ConnectorDef {
        authored_cable_id: None,
        id: id.into(),
        connector_type: "Mpo12".into(),
        bind_port: bind_port.map(str::to_string),
        parent: None,
        parent_index: None,
        position: None,
        mate_key: mate_key.map(str::to_string),
        bundle_name: None,
        label: None,
        label_positions: None,
        length_m: mate_key.map(|_| 1.0),
        part: None,
        medium: mate_key.map(|_| CableMedium::Fiber),
    }
}

fn connection(src: &str, dst: &str) -> fabric_model::ConnectionDef {
    fabric_model::ConnectionDef {
        src_path: src.into(),
        dst_path: dst.into(),
        positions: 12,
        length_nm: Some(fabric_model::Length::from_cm(100).unwrap()),
        length_unknown: None,
        cable_name: None,
        bundle_name: None,
        medium: CableMedium::Fiber,
        mate_key: None,
        polarity: None,
        segment_cable_ids: Vec::new(),
    }
}

#[test]
fn stamp_cable_names_populates_direct_connections() {
    use fabric_engine::materialization::materialize;
    use fabric_model::ConnectionDef;

    let mut fabric = FabricDef::default();
    fabric.connectors = vec![
        conn(
            "c.rack0.leaf0/p0.to.rack1.spine0/p0",
            Some("rack0.leaf0/p0"),
            Some("mk1"),
        ),
        conn(
            "c.rack1.spine0/p0.to.rack0.leaf0/p0",
            Some("rack1.spine0/p0"),
            Some("mk1"),
        ),
    ];
    fabric.connections = vec![ConnectionDef {
        src_path: "rack0.leaf0/p0".into(),
        dst_path: "rack1.spine0/p0".into(),
        positions: 12,
        length_nm: Some(fabric_model::Length::from_cm(600).unwrap()),
        length_unknown: None,
        cable_name: None,
        bundle_name: None,
        medium: CableMedium::Fiber,
        mate_key: None,
        polarity: None,
        segment_cable_ids: Vec::new(),
    }];
    // Set explicit positions so length inference works.
    fabric.connectors[0].position = Some(fabric_model::PositionDef::default());
    fabric.connectors[1].position = Some(fabric_model::PositionDef {
        x: 5.0,
        y: 0.0,
        z: 0.0,
    });
    // We need devices in the FabricDef so materialize() picks up rack_ids.
    fabric.switches = vec![
        fabric_model::SwitchDef {
            path: "rack0.leaf0".into(),
            name: "leaf0".into(),
            tier: "leaf".into(),
            num_ports: 1,
            populated_ports: None,
            position_3d: None,
            height_u: Some(1),
            ports: vec![fabric_model::PortDef {
                index: 0,
                path: "rack0.leaf0/p0".into(),
                direction: fabric_model::PortDirection::Up,
            }],
            part: None,
            location: None,
        },
        fabric_model::SwitchDef {
            path: "rack1.spine0".into(),
            name: "spine0".into(),
            tier: "spine".into(),
            num_ports: 1,
            populated_ports: None,
            position_3d: None,
            height_u: Some(1),
            ports: vec![fabric_model::PortDef {
                index: 0,
                path: "rack1.spine0/p0".into(),
                direction: fabric_model::PortDirection::Down,
            }],
            part: None,
            location: None,
        },
    ];
    fabric.racks = vec![
        fabric_model::RackDef {
            id: "rack0".into(),
            row: None,
            position: None,
            position_3d: None,
            rack_type: "compute".into(),
            template: None,
            part: None,
            rotation_udeg: None,
            orientation: None,
            envelope_mm: None,
        },
        fabric_model::RackDef {
            id: "rack1".into(),
            row: None,
            position: None,
            position_3d: None,
            rack_type: "compute".into(),
            template: None,
            part: None,
            rotation_udeg: None,
            orientation: None,
            envelope_mm: None,
        },
    ];
    let row = |local_id: &str,
               path: &str,
               parent_path: Option<&str>,
               kind: fabric_model::schema::NodeKind,
               traversal_order: u32| fabric_model::GraphHierarchyNodeDef {
        local_id: local_id.into(),
        path: path.into(),
        parent_path: parent_path.map(str::to_string),
        kind,
        logical_plane_ordinal: None,
        sibling_order: 0,
        traversal_order,
    };
    fabric.graph_hierarchy = vec![
        row(
            "rack0",
            "rack0",
            None,
            fabric_model::schema::NodeKind::Rack,
            0,
        ),
        row(
            "leaf0",
            "rack0.leaf0",
            Some("rack0"),
            fabric_model::schema::NodeKind::Switch,
            1,
        ),
        row(
            "rack1",
            "rack1",
            None,
            fabric_model::schema::NodeKind::Rack,
            2,
        ),
        row(
            "spine0",
            "rack1.spine0",
            Some("rack1"),
            fabric_model::schema::NodeKind::Switch,
            3,
        ),
    ];

    let mv = materialize(&fabric, MaterializeDefaults::default()).unwrap();
    assert_eq!(mv.cables.len(), 1);
    let expected_id = mv.cables[0].id.clone();
    assert!(
        expected_id.starts_with("direct.rack0__rack1.")
            || expected_id.starts_with("trunk.rack0__rack1.")
            || expected_id.starts_with("patch."),
        "unexpected id format: {}",
        expected_id
    );

    stamp_cable_names(&mut fabric, &mv).unwrap();
    assert_eq!(fabric.connections[0].cable_name, None);
    assert_eq!(fabric.connections[0].segment_cable_ids, vec![expected_id]);
}

/// Two-rack direct fiber fabric whose cables are `(src, dst, mate_key)`.
fn rt050_fabric(cables: &[(&str, &str, &str)]) -> FabricDef {
    use fabric_model::{GraphHierarchyNodeDef, PortDef, PortDirection, RackDef, SwitchDef};
    let switch = |path: &str, tier: &str, direction: PortDirection| SwitchDef {
        path: path.into(),
        name: path.rsplit('.').next().unwrap().into(),
        tier: tier.into(),
        num_ports: 3,
        populated_ports: None,
        position_3d: None,
        height_u: Some(1),
        ports: (0..3)
            .map(|index| PortDef {
                index,
                path: format!("{path}/p{index}"),
                direction,
            })
            .collect(),
        part: None,
        location: None,
    };
    let rack = |id: &str| RackDef {
        id: id.into(),
        row: None,
        position: None,
        position_3d: None,
        rack_type: "compute".into(),
        template: None,
        part: None,
        rotation_udeg: None,
        orientation: None,
        envelope_mm: None,
    };
    let row =
        |local_id: &str, path: &str, parent: Option<&str>, kind, order| GraphHierarchyNodeDef {
            local_id: local_id.into(),
            path: path.into(),
            parent_path: parent.map(str::to_string),
            kind,
            logical_plane_ordinal: None,
            sibling_order: 0,
            traversal_order: order,
        };
    let mut fabric = FabricDef::default();
    fabric.switches = vec![
        switch("rack0.leaf0", "leaf", PortDirection::Up),
        switch("rack1.spine0", "spine", PortDirection::Down),
    ];
    fabric.racks = vec![rack("rack0"), rack("rack1")];
    fabric.graph_hierarchy = vec![
        row(
            "rack0",
            "rack0",
            None,
            fabric_model::schema::NodeKind::Rack,
            0,
        ),
        row(
            "leaf0",
            "rack0.leaf0",
            Some("rack0"),
            fabric_model::schema::NodeKind::Switch,
            1,
        ),
        row(
            "rack1",
            "rack1",
            None,
            fabric_model::schema::NodeKind::Rack,
            2,
        ),
        row(
            "spine0",
            "rack1.spine0",
            Some("rack1"),
            fabric_model::schema::NodeKind::Switch,
            3,
        ),
    ];
    for (src, dst, mate_key) in cables {
        fabric.connectors.push(conn(
            &format!("c.{src}.to.{dst}"),
            Some(src),
            Some(mate_key),
        ));
        fabric.connectors.push(conn(
            &format!("c.{dst}.to.{src}"),
            Some(dst),
            Some(mate_key),
        ));
        fabric.connections.push(connection(src, dst));
    }
    fabric
}

/// `connector_a -> public cable id` from batch materialization.
fn rt050_ids(fabric: &FabricDef) -> std::collections::BTreeMap<String, String> {
    use fabric_engine::materialization::materialize;
    let by_pair = |view: &MaterializedView| {
        view.cables
            .iter()
            .map(|cable| {
                let mut pair = [cable.connector_a.to_string(), cable.connector_b.to_string()];
                pair.sort();
                (pair.join(" | "), cable.id.clone())
            })
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let batch = materialize(fabric, MaterializeDefaults::default()).unwrap();
    let ids = by_pair(&batch);
    ids
}

#[test]
fn rt_arch_050_mate_key_rename_preserves_kind_and_id() {
    let original = rt050_ids(&rt050_fabric(&[(
        "rack0.leaf0/p0",
        "rack1.spine0/p0",
        "direct.v2.opaque",
    )]));
    // Respelling only the opaque pairing key, even to a misleading trunk
    // prefix, must not turn a bound-to-bound device cable into a trunk.
    let renamed = rt050_ids(&rt050_fabric(&[(
        "rack0.leaf0/p0",
        "rack1.spine0/p0",
        "trunk.misleading",
    )]));
    assert_eq!(
        original.values().collect::<Vec<_>>(),
        vec!["direct.rack0__rack1.0000"]
    );
    assert_eq!(renamed, original);
}

#[test]
fn rt_arch_050_mate_key_rename_does_not_renumber_existing_cables() {
    let before = rt050_ids(&rt050_fabric(&[
        ("rack0.leaf0/p0", "rack1.spine0/p0", "mk_a"),
        ("rack0.leaf0/p1", "rack1.spine0/p1", "mk_b"),
    ]));
    // Same exact connector pairs; only the first key is respelled so it
    // sorts after its sibling.
    let after = rt050_ids(&rt050_fabric(&[
        ("rack0.leaf0/p0", "rack1.spine0/p0", "zz_respelled"),
        ("rack0.leaf0/p1", "rack1.spine0/p1", "mk_b"),
    ]));
    assert_eq!(before.len(), 2);
    assert_eq!(after, before);
}

#[test]
#[ignore = "RT-ARCH-050 remaining: generated ids still carry a group-local ordinal; \
            insertion stability needs a versioned non-ordinal public id scheme"]
fn rt_arch_050_unrelated_insertion_does_not_renumber_existing_cables() {
    let before = rt050_ids(&rt050_fabric(&[(
        "rack0.leaf0/p1",
        "rack1.spine0/p1",
        "mk_b",
    )]));
    let after = rt050_ids(&rt050_fabric(&[
        ("rack0.leaf0/p1", "rack1.spine0/p1", "mk_b"),
        ("rack0.leaf0/p0", "rack1.spine0/p0", "mk_a"),
    ]));
    for (pair, id) in &before {
        assert_eq!(after.get(pair), Some(id), "existing cable identity churned");
    }
}
