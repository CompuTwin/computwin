use super::{pin, wrapped_fixture, Fixture};
use fabric_design::{
    constraints::{ConstraintProperty, ConstraintValue, ObjectKind},
    hierarchy::{HierarchyOrderDecision, HierarchyOrderProvenance},
    specification::{BoundQuantity, BoundSpecification, ComponentKind, Unit},
};
use fabric_model::{schema::NodeKind, GraphHierarchyNodeDef, RackDef, RackPlacement};
use fabric_trust::native_refinement::check_direct_inventory;
use serde_json::json;
use std::collections::BTreeMap;

fn rack_fixture() -> Fixture {
    let mut f = wrapped_fixture();
    let mut rack = f.specifications["example.server.v1"].clone();
    rack.id = "example.rack.v1".into();
    rack.kind = ComponentKind::Rack;
    rack.interfaces.clear();
    rack.terminals.clear();
    rack.modes.clear();
    rack.facts.rack_units.as_mut().unwrap().value =
        serde_json::from_value(json!({"literal":6})).unwrap();
    rack.containment.allowed_children = vec![ComponentKind::Computer, ComponentKind::Cable];
    f.specifications.insert(rack.id.clone(), rack.clone());
    f.root
        .design
        .modules
        .get_mut("wrapper")
        .unwrap()
        .attributes
        .insert("rt_spec".into(), json!(rack.id));
    f.root
        .design
        .instances
        .iter_mut()
        .find(|i| i.local_name == "group")
        .unwrap()
        .specification = Some(rack.id.clone());
    f.bindings.insert(
        "group".into(),
        BoundSpecification {
            specification: rack.clone(),
            facts: BTreeMap::from([(
                "rack_units".into(),
                BoundQuantity {
                    value: Some(6),
                    unit: Unit::RackUnits,
                },
            )]),
            modes: BTreeMap::new(),
            cable: None,
            numa: None,
            service_resources: BTreeMap::new(),
        },
    );
    f.fabric.racks.push(RackDef {
        id: "group".into(),
        row: None,
        position: None,
        position_3d: None,
        rack_type: rack.id,
        template: None,
        part: None,
        rotation_udeg: None,
        orientation: None,
        envelope_mm: None,
    });
    for node in &mut f.fabric.graph_hierarchy {
        node.parent_path = Some("group".into());
        node.traversal_order += 1;
    }
    f.fabric.graph_hierarchy.insert(
        0,
        GraphHierarchyNodeDef {
            path: "group".into(),
            local_id: "group".into(),
            parent_path: None,
            kind: NodeKind::Rack,
            logical_plane_ordinal: None,
            sibling_order: 0,
            traversal_order: 0,
        },
    );
    f.orders.insert(
        "group".into(),
        HierarchyOrderDecision {
            sibling_order: 0,
            provenance: HierarchyOrderProvenance::Selected {},
        },
    );
    f
}

fn place(f: &mut Fixture, target: &str, start: u64) {
    let orders = f.orders.clone();
    pin(f, target, start);
    f.orders = orders;
    f.constraints.obligations.last_mut().unwrap().property = ConstraintProperty::RackU;
    f.fabric.device_rack_placements.insert(
        target.into(),
        RackPlacement {
            rack_path: "group".into(),
            start_u: start.try_into().unwrap(),
            height_u: 2,
        },
    );
}

fn positioned_fixture() -> Fixture {
    let mut f = rack_fixture();
    place(&mut f, "group/left", 1);
    place(&mut f, "group/right", 5);
    f
}

#[test]
fn explicit_rack_inventory_and_boundary_placements_refine_independently() {
    let f = rack_fixture();
    check_direct_inventory(f.inputs(), &f.fabric).unwrap();
    let mut f = positioned_fixture();
    check_direct_inventory(f.inputs(), &f.fabric).unwrap();
    // Repeated identical clauses do not reserve the same device twice.
    f.constraints
        .obligations
        .push(f.constraints.obligations[0].clone());
    f.fabric.computes.reverse();
    f.fabric.graph_hierarchy.reverse();
    check_direct_inventory(f.inputs(), &f.fabric).unwrap();
}

#[test]
fn rack_units_reject_forged_output_and_coherent_invalid_authored_spans() {
    for mutation in 0..15 {
        let mut f = positioned_fixture();
        check_direct_inventory(f.inputs(), &f.fabric).unwrap();
        let left = "group/left";
        let right = "group/right";
        match mutation {
            0 => {
                f.fabric
                    .device_rack_placements
                    .get_mut(left)
                    .unwrap()
                    .start_u = 2
            }
            1 => {
                f.fabric
                    .device_rack_placements
                    .get_mut(left)
                    .unwrap()
                    .height_u = 1
            }
            2 => {
                f.fabric
                    .device_rack_placements
                    .get_mut(left)
                    .unwrap()
                    .rack_path = "other".into()
            }
            3 => {
                f.fabric.device_rack_placements.remove(left);
            }
            4 => {
                f.fabric.device_rack_placements.insert(
                    "extra".into(),
                    f.fabric.device_rack_placements[left].clone(),
                );
            }
            5 => f.constraints.obligations[0].kind = ObjectKind::Pin,
            6 => f.constraints.obligations[0].value = ConstraintValue::Text("1".into()),
            7 => f.constraints.obligations[0].is_default = true,
            8 => f.constraints.obligations[0].origins.clear(),
            9 | 10 | 11 => {
                let start = match mutation {
                    9 => 0,
                    10 => 6,
                    _ => 2,
                };
                f.constraints.obligations[1].value = ConstraintValue::Unsigned(start);
                f.fabric
                    .device_rack_placements
                    .get_mut(right)
                    .unwrap()
                    .start_u = start as u32;
            }
            12 => {
                let mut conflict = f.constraints.obligations[0].clone();
                conflict.value = ConstraintValue::Unsigned(3);
                f.constraints.obligations.push(conflict);
            }
            13 => f.fabric.racks[0].rack_type = "forged-type".into(),
            14 => f.fabric.racks[0].row = Some("invented-row".into()),
            _ => unreachable!(),
        }
        assert!(
            check_direct_inventory(f.inputs(), &f.fabric).is_err(),
            "accepted rack mutation {mutation}"
        );
    }
}

#[test]
fn rack_containment_checks_both_parent_and_child_permissions() {
    for parent_side in [true, false] {
        let mut f = positioned_fixture();
        check_direct_inventory(f.inputs(), &f.fabric).unwrap();
        let id = if parent_side {
            "example.rack.v1"
        } else {
            "example.server.v1"
        };
        let spec = f.specifications.get_mut(id).unwrap();
        if parent_side {
            spec.containment.allowed_children = vec![ComponentKind::Cable];
        } else {
            spec.containment.allowed_parents = vec![ComponentKind::Switch];
        }
        for bound in f.bindings.values_mut().filter(|b| b.specification.id == id) {
            bound.specification = spec.clone();
        }
        let error = check_direct_inventory(f.inputs(), &f.fabric)
            .unwrap_err()
            .to_string();
        assert!(error.contains("containment"), "{error}");
    }
}

#[test]
fn unknown_rack_capacity_stays_unknown_but_cannot_authorize_placement() {
    let mut f = rack_fixture();
    let rack = f.specifications.get_mut("example.rack.v1").unwrap();
    rack.facts.rack_units.as_mut().unwrap().value =
        serde_json::from_value(json!({"unknown":"not supplied"})).unwrap();
    let bound = f.bindings.get_mut("group").unwrap();
    bound.specification = rack.clone();
    bound.facts.get_mut("rack_units").unwrap().value = None;
    check_direct_inventory(f.inputs(), &f.fabric).unwrap();
    place(&mut f, "group/left", 1);
    let error = check_direct_inventory(f.inputs(), &f.fabric)
        .unwrap_err()
        .to_string();
    assert!(error.contains("rack_units"), "{error}");
}

#[test]
fn ordinary_wrapper_cannot_supply_rack_ownership() {
    let mut f = wrapped_fixture();
    check_direct_inventory(f.inputs(), &f.fabric).unwrap();
    place(&mut f, "group/left", 1);
    let error = check_direct_inventory(f.inputs(), &f.fabric)
        .unwrap_err()
        .to_string();
    assert!(error.contains("explicit physical rack ancestor"), "{error}");
}

#[test]
fn unknown_device_height_cannot_authorize_placement() {
    let mut f = rack_fixture();
    let spec = f.specifications.get_mut("example.server.v1").unwrap();
    spec.facts.rack_units.as_mut().unwrap().value =
        serde_json::from_value(json!({"unknown":"not supplied"})).unwrap();
    for path in ["group/left", "group/right"] {
        let bound = f.bindings.get_mut(path).unwrap();
        bound.specification = spec.clone();
        bound.facts.get_mut("rack_units").unwrap().value = None;
    }
    for device in &mut f.fabric.computes {
        device.height_u = None;
    }
    check_direct_inventory(f.inputs(), &f.fabric).unwrap();
    place(&mut f, "group/left", 1);
    let error = check_direct_inventory(f.inputs(), &f.fabric)
        .unwrap_err()
        .to_string();
    assert!(error.contains("rack_units"), "{error}");
}

#[test]
fn rack_placement_arithmetic_cannot_wrap() {
    let mut f = positioned_fixture();
    f.constraints.obligations[0].value = ConstraintValue::Unsigned(u64::MAX);
    let error = check_direct_inventory(f.inputs(), &f.fabric)
        .unwrap_err()
        .to_string();
    assert!(error.contains("arithmetic overflow"), "{error}");
}

#[test]
fn rack_hdl_ports_must_match_the_captured_specification() {
    let mut f = rack_fixture();
    check_direct_inventory(f.inputs(), &f.fabric).unwrap();
    f.root
        .design
        .modules
        .get_mut("wrapper")
        .unwrap()
        .ports
        .insert(
            "unbound".into(),
            serde_json::from_value(json!({"direction":"inout","bits":[99]})).unwrap(),
        );
    let error = check_direct_inventory(f.inputs(), &f.fabric)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("physical interface inventory mismatch"),
        "{error}"
    );
}

fn nested_rack_fixture() -> Fixture {
    use fabric_design::identity::PathSegment;
    let mut f = rack_fixture();
    let outer = f.specifications.get_mut("example.rack.v1").unwrap();
    outer.containment.allowed_children.push(ComponentKind::Rack);
    f.bindings.get_mut("group").unwrap().specification = outer.clone();
    let mut inner = outer.clone();
    inner.id = "example.inner.v1".into();
    inner.facts.rack_units.as_mut().unwrap().value =
        serde_json::from_value(json!({"literal":2})).unwrap();
    // Only the nearest specified parent's permissions constrain each child:
    // the outer rack permits racks, while the inner rack permits the devices.
    outer.containment.allowed_children = vec![ComponentKind::Rack];
    f.bindings.get_mut("group").unwrap().specification = outer.clone();
    f.specifications.insert(inner.id.clone(), inner.clone());
    let mut bound = f.bindings["group"].clone();
    bound.specification = inner;
    bound.facts.get_mut("rack_units").unwrap().value = Some(2);
    let mut module = f.root.design.modules["wrapper"].clone();
    module
        .attributes
        .insert("rt_spec".into(), json!("example.inner.v1"));
    f.root.design.modules.insert("inner".into(), module);
    f.root.design.modules.get_mut("wrapper").unwrap().cells = serde_json::from_value(json!({
        "inner":{"type":"inner", "attributes":{"src":"design.v:11"}}
    }))
    .unwrap();
    let mut declaration = f.root.design.declarations["wrapper"].clone();
    declaration.name = "inner".into();
    f.root
        .design
        .declarations
        .insert("inner".into(), declaration);
    f.root.design.declarations.get_mut("wrapper").unwrap().cells = serde_json::from_value(json!([
        {"name":"inner","source":"design.v:11","scopes":[]}
    ]))
    .unwrap();
    for instance in f.root.design.instances.iter_mut().skip(1) {
        instance.path.0.insert(
            1,
            PathSegment::Instance {
                name: "inner".into(),
            },
        );
        instance.parent.0.push(PathSegment::Instance {
            name: "inner".into(),
        });
    }
    f.root.design.instances.insert(1, serde_json::from_value(json!({
        "path":[{"kind":"instance","name":"group"},{"kind":"instance","name":"inner"}],
        "parent":[{"kind":"instance","name":"group"}], "local_name":"inner",
        "module_type":"inner", "original_module":"inner", "specification":"example.inner.v1", "source":"design.v:11"
    })).unwrap());
    for name in ["left", "right", "cable"] {
        let binding = f.bindings.remove(&format!("group/{name}")).unwrap();
        f.bindings.insert(format!("group/inner/{name}"), binding);
    }
    f.bindings.insert("group/inner".into(), bound);
    let cable = f.cables.remove("group/cable").unwrap();
    f.cables.insert("group/inner/cable".into(), cable);
    for name in ["left", "right"] {
        let facts = f
            .fabric
            .device_hardware_facts
            .remove(&format!("group/{name}"))
            .unwrap();
        f.fabric
            .device_hardware_facts
            .insert(format!("group/inner/{name}"), facts);
    }
    for device in &mut f.fabric.computes {
        device.path = format!("group/inner/{}", device.name);
        device.ports[0].path = format!("{}/nic0", device.path);
    }
    f.fabric.connections[0].src_path = "group/inner/left/nic0".into();
    f.fabric.connections[0].dst_path = "group/inner/right/nic0".into();
    f.fabric.connections[0].cable_name = Some("group/inner/cable".into());
    f.fabric.connections[0].segment_cable_ids = vec!["group/inner/cable".into()];
    for (connector, (terminal, endpoint)) in f
        .fabric
        .connectors
        .iter_mut()
        .zip([("a", "left"), ("b", "right")])
    {
        connector.id = fabric_model::connector_id::ConnectorId::Opaque(
            format!("group/inner/cable/{terminal}").into(),
        );
        connector.bind_port = Some(format!("group/inner/{endpoint}/nic0"));
        connector.mate_key = Some("group/inner/cable".into());
        connector.authored_cable_id = Some("group/inner/cable".into());
    }
    let mut rack = f.fabric.racks[0].clone();
    rack.id = "group/inner".into();
    rack.rack_type = "example.inner.v1".into();
    f.fabric.racks.push(rack);
    for node in f.fabric.graph_hierarchy.iter_mut().skip(1) {
        let order = f.orders.remove(&node.path).unwrap();
        node.path = format!("group/inner/{}", node.local_id);
        node.parent_path = Some("group/inner".into());
        node.traversal_order += 1;
        f.orders.insert(node.path.clone(), order);
    }
    let mut node = f.fabric.graph_hierarchy[0].clone();
    node.path = "group/inner".into();
    node.local_id = "inner".into();
    node.parent_path = Some("group".into());
    node.traversal_order = 1;
    f.fabric.graph_hierarchy.insert(1, node);
    f.orders
        .insert("group/inner".into(), f.orders["group"].clone());
    place(&mut f, "group/inner/left", 1);
    f.fabric
        .device_rack_placements
        .get_mut("group/inner/left")
        .unwrap()
        .rack_path = "group/inner".into();
    f
}

#[test]
fn nested_rack_capacity_and_ownership_use_the_nearest_explicit_rack() {
    let mut f = nested_rack_fixture();
    check_direct_inventory(f.inputs(), &f.fabric).unwrap();
    f.fabric
        .device_rack_placements
        .get_mut("group/inner/left")
        .unwrap()
        .rack_path = "group".into();
    assert!(check_direct_inventory(f.inputs(), &f.fabric).is_err());
    let mut f = nested_rack_fixture();
    f.constraints.obligations[0].value = ConstraintValue::Unsigned(2);
    f.fabric
        .device_rack_placements
        .get_mut("group/inner/left")
        .unwrap()
        .start_u = 2;
    let error = check_direct_inventory(f.inputs(), &f.fabric)
        .unwrap_err()
        .to_string();
    assert!(error.contains("exceeds captured rack capacity"), "{error}");
}
