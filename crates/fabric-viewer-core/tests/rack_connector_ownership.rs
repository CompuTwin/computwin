//! RT-ARCH-103: connector rack ownership comes from exact materialized panel
//! and port relations, never from dot-prefixes of display paths.

use fabric_viewer_core::packed::{
    materialized_connector_rack_ownership, ConnectorRackOwnership, PackedCableIdError,
};

/// Nested/prefix-colliding witnesses: `DC.node` and `DC.node.child` live in
/// different racks, as do panels `DC.panel` and `DC.panel.child`. The NVLink
/// bank and a long lexical sibling (`DC.node.child2`) are covered too.
const FIXTURE: &str = r#"{
 "units": "m",
 "racks": [
  {
   "id": "rack-a",
   "row": null,
   "position": null,
   "rack_type": "test"
  },
  {
   "id": "rack-b",
   "row": null,
   "position": null,
   "rack_type": "test"
  },
  {
   "id": "rack-c",
   "row": null,
   "position": null,
   "rack_type": "test"
  }
 ],
 "panels": [
  {
   "id": "DC.panel",
   "rack_id": "rack-a",
   "positions": 2,
   "connector_type": "LcDuplex",
   "panel_type": "fiber",
   "label": null,
   "height_u": 1,
   "ports_front": [],
   "ports_back": []
  },
  {
   "id": "DC.panel.child",
   "rack_id": "rack-b",
   "positions": 2,
   "connector_type": "LcDuplex",
   "panel_type": "fiber",
   "label": null,
   "height_u": 1,
   "ports_front": [],
   "ports_back": []
  }
 ],
 "devices": [
  {
   "path": "DC.node",
   "name": "node",
   "device_type": "compute",
   "node_kind": "compute",
   "rack_id": "rack-a",
   "num_ports": 1,
   "height_u": 1,
   "ports": [
    {
     "path": "DC.node.p0",
     "index": 0,
     "direction": "Fabric"
    }
   ]
  },
  {
   "path": "DC.node.child",
   "name": "child",
   "device_type": "compute",
   "node_kind": "compute",
   "rack_id": "rack-b",
   "num_ports": 1,
   "height_u": 1,
   "ports": [
    {
     "path": "DC.node.child.p0",
     "index": 0,
     "direction": "Fabric"
    }
   ],
   "nvlink_ports": [
    {
     "path": "DC.node.child.nvl0",
     "index": 0,
     "direction": "Fabric"
    }
   ]
  },
  {
   "path": "DC.node.child2",
   "name": "sibling",
   "device_type": "compute",
   "node_kind": "compute",
   "rack_id": "rack-c",
   "num_ports": 1,
   "height_u": 1,
   "ports": [
    {
     "path": "DC.node.child2.p0",
     "index": 0,
     "direction": "Fabric"
    }
   ]
  }
 ],
 "connectors": [
  {
   "id": "c-node",
   "connector_type": "LcDuplex",
   "capacity": 2,
   "bind_port": "DC.node.p0"
  },
  {
   "id": "c-child",
   "connector_type": "LcDuplex",
   "capacity": 2,
   "bind_port": "DC.node.child.p0"
  },
  {
   "id": "c-child-nvl",
   "connector_type": "LcDuplex",
   "capacity": 2,
   "bind_port": "DC.node.child.nvl0"
  },
  {
   "id": "c-sibling",
   "connector_type": "LcDuplex",
   "capacity": 2,
   "bind_port": "DC.node.child2.p0"
  },
  {
   "id": "DC.panel.p1.front",
   "connector_type": "LcDuplex",
   "capacity": 2
  },
  {
   "id": "DC.panel.child.p1.front",
   "connector_type": "LcDuplex",
   "capacity": 2
  },
  {
   "id": "structural-spare",
   "connector_type": "LcDuplex",
   "capacity": 2
  }
 ],
 "cables": [
  {
   "id": "k-child",
   "connector_a": "c-child",
   "connector_b": "DC.panel.child.p1.front",
   "strand_count": 2,
   "length_m": 1,
   "mate_key": "k-child",
   "medium": "fiber"
  },
  {
   "id": "k-node",
   "connector_a": "c-node",
   "connector_b": "DC.panel.p1.front",
   "strand_count": 2,
   "length_m": 1,
   "mate_key": "k-node",
   "medium": "fiber"
  }
 ],
 "strands": [],
 "bundles": [],
 "bom": []
}"#;

fn fixture() -> fabric_model::MaterializedView {
    serde_json::from_str(FIXTURE).expect("ownership fixture")
}

fn owner_of(
    view: &fabric_model::MaterializedView,
    ownership: &[ConnectorRackOwnership],
    id: &str,
) -> ConnectorRackOwnership {
    let ordinal = view
        .connectors
        .iter()
        .position(|connector| connector.id.to_string() == id)
        .expect("fixture connector");
    ownership[ordinal]
}

#[test]
fn nested_prefix_paths_cannot_change_rack_ownership() {
    let view = fixture();
    let ownership = materialized_connector_rack_ownership(&view).expect("exact ownership");
    use ConnectorRackOwnership::{Rack, Unowned};
    for (id, expected) in [
        ("c-node", Rack(0)),
        ("c-child", Rack(1)),
        ("c-child-nvl", Rack(1)),
        ("c-sibling", Rack(2)),
        ("DC.panel.p1.front", Rack(0)),
        ("DC.panel.child.p1.front", Rack(1)),
        ("structural-spare", Unowned),
    ] {
        assert_eq!(owner_of(&view, &ownership, id), expected, "{id}");
    }
}

#[test]
fn opaque_display_paths_do_not_affect_ownership() {
    // Renaming device and panel paths to opaque strings leaves ownership
    // determined only by exact port and panel identity relations.
    let mut view = fixture();
    let baseline = materialized_connector_rack_ownership(&view).unwrap();
    for device in &mut view.devices {
        device.path = format!("opaque-{}", device.name);
    }
    assert_eq!(
        materialized_connector_rack_ownership(&view).unwrap(),
        baseline
    );
}

fn owner_failure(view: &fabric_model::MaterializedView) -> String {
    match materialized_connector_rack_ownership(view) {
        Ok(ownership) => panic!("corrupt ownership must fail closed, got {ownership:?}"),
        Err(error) => error.to_string(),
    }
}

#[test]
fn duplicate_exact_port_across_racks_fails_closed() {
    let mut view = fixture();
    // `DC.node.child2` now also claims `DC.node.child.p0` (rack-c vs rack-b).
    view.devices[2].ports[0].path = "DC.node.child.p0".into();
    let error = owner_failure(&view);
    assert!(error.contains("c-child"), "{error}");
    assert!(error.contains("ambiguous"), "{error}");
}

#[test]
fn contradictory_parent_and_port_owners_fail_closed() {
    let mut view = fixture();
    // `c-child` is bound to a port of `DC.node.child` (rack-b) but names the
    // prefix-related device `DC.node` (rack-a) as its parent.
    view.connectors
        .iter_mut()
        .find(|connector| connector.id.to_string() == "c-child")
        .unwrap()
        .parent = Some("DC.node".into());
    let error = owner_failure(&view);
    assert!(error.contains("c-child"), "{error}");
    assert!(error.contains("conflicting"), "{error}");
}

#[test]
fn duplicate_panel_identity_fails_closed() {
    let mut view = fixture();
    // Both panel records now claim `DC.panel`, the panel of the first cabled
    // typed face; neither record may be selected.
    view.panels[1].id = "DC.panel".into();
    let error = owner_failure(&view);
    assert!(error.contains("DC.panel.p1.front"), "{error}");
    assert!(error.contains("ambiguous exact panel"), "{error}");
}

#[test]
fn cabled_connector_without_owner_fails_closed_but_uncabled_stays_unowned() {
    let mut view = fixture();
    view.connectors
        .iter_mut()
        .find(|connector| connector.id.to_string() == "c-child")
        .map(|connector| {
            connector.parent = None;
            connector.bind_port = Some("no-such-port".into());
        })
        .unwrap();
    let error = owner_failure(&view);
    assert!(error.contains("c-child"), "{error}");
    assert!(error.contains("no exact owner"), "{error}");

    // The same missing evidence on an uncabled connector is honest absence.
    let mut view = fixture();
    view.cables.retain(|cable| cable.id != "k-child");
    view.connectors
        .iter_mut()
        .find(|connector| connector.id.to_string() == "c-child")
        .map(|connector| {
            connector.parent = None;
            connector.bind_port = Some("no-such-port".into());
        })
        .unwrap();
    let ownership = materialized_connector_rack_ownership(&view).unwrap();
    assert_eq!(
        owner_of(&view, &ownership, "c-child"),
        ConnectorRackOwnership::Unowned
    );
}

#[test]
fn unknown_rack_and_missing_endpoint_records_fail_closed() {
    let mut view = fixture();
    view.devices[1].rack_id = Some("rack-missing".into());
    let error = owner_failure(&view);
    assert!(error.contains("rack-missing"), "{error}");

    let mut view = fixture();
    view.connectors
        .retain(|connector| connector.id.to_string() != "DC.panel.child.p1.front");
    assert!(matches!(
        materialized_connector_rack_ownership(&view),
        Err(PackedCableIdError::CableContract { .. })
    ));
}

#[test]
fn unplaced_device_owner_is_distinct_from_missing_owner() {
    let mut view = fixture();
    view.devices[0].rack_id = None;
    let ownership = materialized_connector_rack_ownership(&view).unwrap();
    assert_eq!(
        owner_of(&view, &ownership, "c-node"),
        ConnectorRackOwnership::UnplacedOwner
    );
}

/// RT-ARCH-803: a connector bound to a fabric terminal (the end of a cord on a part that is no
/// device) is in the rack that carries the terminal's owner, as a device port is in its device's
/// rack; with no rack above its owner it is unplaced, never unowned.
#[test]
fn a_terminal_end_is_owned_by_the_rack_that_carries_its_owner() {
    use fabric_model::internal_topology::{
        ComponentKind, InternalTopologyInstance, InternalTopologyView, TopologyComponent,
        TopologyEndpoint, TopologyTemplate,
    };
    use fabric_model::{schema::NodeKind, GraphHierarchyNodeDef};

    fn row(path: &str, parent: Option<&str>, kind: NodeKind, order: u32) -> GraphHierarchyNodeDef {
        GraphHierarchyNodeDef {
            local_id: path.into(),
            path: path.into(),
            parent_path: parent.map(str::to_string),
            kind,
            logical_plane_ordinal: None,
            sibling_order: order,
            traversal_order: order,
        }
    }
    fn instance(owner: &str, part: &str, port: &str) -> InternalTopologyInstance {
        InternalTopologyInstance {
            owner_path: owner.into(),
            template: "t".into(),
            topology: TopologyTemplate {
                components: vec![TopologyComponent {
                    forwarding: None,
                    id: part.into(),
                    kind: ComponentKind::Component,
                    ports: vec![port.into()],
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
                    port_modes: Default::default(),
                }],
                resources: Vec::new(),
                links: Vec::new(),
                configured_numa: None,
            }
            .into(),
            bindings: Vec::new(),
            fabric_terminals: vec![TopologyEndpoint {
                component: part.into(),
                port: Some(port.into()),
            }],
        }
    }

    let mut view = fixture();
    // A PDU in the rack `rack-b`, and a UPS carried by the site `DC`, which no rack carries.
    view.internal_topology = Some(InternalTopologyView {
        instances: vec![
            instance("rack-b", "pdu", "feed"),
            instance("DC", "ups", "out"),
        ],
        hierarchy: vec![
            row("DC", None, NodeKind::Datacenter, 0),
            row("rack-b", Some("DC"), NodeKind::Rack, 1),
        ],
        ..Default::default()
    });
    let connector = |id: &str, port: &str| {
        serde_json::from_value(serde_json::json!({
            "id": id, "connector_type": "IecC13", "capacity": 3, "bind_port": port
        }))
        .unwrap()
    };
    view.connectors.push(connector("c-feed", "rack-b/pdu/feed"));
    view.connectors.push(connector("c-ups", "DC/ups/out"));
    view.cables.push(
        serde_json::from_value(serde_json::json!({
            "id": "cord", "connector_a": "c-ups", "connector_b": "c-feed", "strand_count": 3,
            "length_m": 2, "mate_key": "cord", "medium": "copper"
        }))
        .unwrap(),
    );
    let ownership = materialized_connector_rack_ownership(&view).expect("exact ownership");
    assert_eq!(
        owner_of(&view, &ownership, "c-feed"),
        ConnectorRackOwnership::Rack(1),
        "the PDU is in rack-b"
    );
    assert_eq!(
        owner_of(&view, &ownership, "c-ups"),
        ConnectorRackOwnership::UnplacedOwner,
        "no rack carries the UPS"
    );
    // The existing ends are where they were.
    assert_eq!(
        owner_of(&view, &ownership, "c-node"),
        ConnectorRackOwnership::Rack(0)
    );
}
