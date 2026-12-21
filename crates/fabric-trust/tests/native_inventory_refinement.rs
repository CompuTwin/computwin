use fabric_design::{
    constraints::{ConfiguredCable, ConstraintSet},
    hierarchy::{HierarchyOrderDecision, HierarchyOrderProvenance},
    project::Manifest,
    root::{StructuralRoot, ROOT_FORMAT},
    specification::{BoundSpecification, ComponentSpecification, SpecificationRegistry},
};
use fabric_model::{ComputeDef, ConnectionDef, FabricDef, PortDef, PortDirection};
use fabric_trust::native_refinement::{check_direct_inventory, NativeInventoryInputs};
use serde_json::json;
use std::collections::BTreeMap;

#[path = "native_inventory_refinement/racks.rs"]
mod racks;

struct Fixture {
    root: StructuralRoot,
    manifest: Manifest,
    specifications: BTreeMap<String, ComponentSpecification>,
    constraints: ConstraintSet,
    bindings: BTreeMap<String, BoundSpecification>,
    cables: BTreeMap<String, ConfiguredCable>,
    fabric: FabricDef,
    orders: BTreeMap<String, HierarchyOrderDecision>,
}
impl Fixture {
    fn inputs(&self) -> NativeInventoryInputs<'_> {
        NativeInventoryInputs {
            root: &self.root,
            manifest: &self.manifest,
            specifications: &self.specifications,
            constraints: &self.constraints,
            observed_bindings: &self.bindings,
            observed_cables: &self.cables,
            observed_order: &self.orders,
        }
    }
    fn new() -> Self {
        let mut specifications = SpecificationRegistry::from_json(include_str!(
            "../../../tests/fixtures/verilog/direct/devices.json"
        ))
        .unwrap()
        .components;
        // A real typed module parameter, without string coercion or guessed arithmetic.
        specifications
            .get_mut("example.server.v1")
            .unwrap()
            .facts
            .rack_units
            .as_mut()
            .unwrap()
            .value = serde_json::from_value(json!({"parameter":"HEIGHT"})).unwrap();
        let instances = [("left","server","example.server.v1",3),("right","server","example.server.v1",4),("cable","fiber","example.fiber.v1",5)]
            .into_iter().map(|(name,module,spec,line)|json!({"path":[{"kind":"instance","name":name}],"parent":[],"local_name":name,"module_type":module,"original_module":module,"specification":spec,"source":format!("design.v:{line}")})).collect::<Vec<_>>();
        let root = StructuralRoot::decode(&serde_json::to_vec(&json!({"format":ROOT_FORMAT,"design":{
            "top":"design",
            "modules":{
                "design":{"cells":{
                    "left":{"type":"server","attributes":{"src":"design.v:3"},"connections":{"uplink":[1]}},
                    "right":{"type":"server","attributes":{"src":"design.v:4"},"connections":{"uplink":[2]}},
                    "cable":{"type":"fiber","attributes":{"src":"design.v:5"},"connections":{"a":[1],"b":[2]}}
                }},
                "server":{"attributes":{"rt_spec":"example.server.v1"},"typed_parameters":{"HEIGHT":2},"ports":{"uplink":{"direction":"inout","bits":[7]}}},
                "fiber":{"attributes":{"rt_spec":"example.fiber.v1"},"ports":{"a":{"direction":"inout","bits":[5]},"b":{"direction":"inout","bits":[6]}}}
            },
            "declarations":{
                "design":{"name":"design","blackbox":false,"source":"design.v:1","parameters":[],"cells":[
                    {"name":"left","source":"design.v:3","scopes":[]},{"name":"right","source":"design.v:4","scopes":[]},{"name":"cable","source":"design.v:5","scopes":[]}]},
                "server":{"name":"server","blackbox":true,"source":"design.v:2","parameters":["HEIGHT"],"cells":[]},
                "fiber":{"name":"fiber","blackbox":true,"source":"design.v:2","parameters":[],"cells":[]}
            },"instances":instances,
            "evidence":{"profile":"refinement.fixture.v1","tool_version":"captured test root","inputs":[],"parameters":{}}
        }})).unwrap()).unwrap();
        let manifest: Manifest = serde_json::from_str(include_str!(
            "../../../tests/fixtures/verilog/direct/design.json"
        ))
        .unwrap();
        let constraints: ConstraintSet = serde_json::from_value(
            json!({"profile":"fixture","tcl_version":"fixture","obligations":[]}),
        )
        .unwrap();
        let mut bindings = BTreeMap::new();
        let mut fabric = FabricDef::new("design");
        for path in ["left", "right"] {
            let spec = &specifications["example.server.v1"];
            bindings.insert(path.into(),serde_json::from_value(json!({
                "specification":spec,"facts":{"rack_units":{"value":2,"unit":"rack_units"}},
                "modes":{"eth100":{"protocol":"ethernet","generation":null,"rate_bps":100000000000u64,"lanes":1}},"cable":null,"numa":null
            })).unwrap());
            fabric.computes.push(ComputeDef {
                name: path.into(),
                path: path.into(),
                num_nics: 1,
                ports: vec![PortDef {
                    index: 0,
                    path: format!("{path}/nic0"),
                    direction: PortDirection::Fabric,
                }],
                height_u: Some(2),
                ..Default::default()
            });
            fabric.device_hardware_facts.insert(path.into(),serde_json::from_value(json!({
                "specification_id":spec.id,"configured_gpu_count":null,"capacity_bytes":null,"inventory_complete":false,"source":spec.source
            })).unwrap());
        }
        bindings.insert("cable".into(),serde_json::from_value(json!({
            "specification":specifications["example.fiber.v1"],"facts":{"length":{"value":1000,"unit":"millimeters"}},
            "modes":{"eth100":{"protocol":"ethernet","generation":null,"rate_bps":100000000000u64,"lanes":1}},
            "cable":{"medium":"fiber","positions":2,"fiber_strands":2},"numa":null
        })).unwrap());
        fabric.connections.push(ConnectionDef {
            src_path: "left/nic0".into(),
            dst_path: "right/nic0".into(),
            positions: 2,
            length_nm: Some(fabric_model::Length::from_cm(100).unwrap()),
            length_unknown: None,
            cable_name: Some("cable".into()),
            segment_cable_ids: vec!["cable".into()],
            bundle_name: None,
            medium: fabric_model::CableMedium::Fiber,
            mate_key: None,
            polarity: None,
        });
        for (terminal, endpoint) in [("a", "left/nic0"), ("b", "right/nic0")] {
            fabric.connectors.push(serde_json::from_value(json!({
                "id":format!("cable/{terminal}"),"connector_type":"LcDuplex","bind_port":endpoint,
                "mate_key":"cable","authored_cable_id":"cable","length_m":1.0,"medium":"fiber"
            })).unwrap());
        }
        // Literal independent hierarchy oracle for this two-device source fixture.
        fabric.graph_hierarchy = ["left", "right"]
            .into_iter()
            .enumerate()
            .map(|(i, path)| fabric_model::GraphHierarchyNodeDef {
                path: path.into(),
                local_id: path.into(),
                parent_path: None,
                kind: fabric_model::schema::NodeKind::Compute,
                logical_plane_ordinal: None,
                sibling_order: i as u32,
                traversal_order: i as u32,
            })
            .collect();
        let cables = BTreeMap::from([(
            "cable".into(),
            ConfiguredCable {
                mode: "eth100".into(),
                rate_bps: Some(100_000_000_000),
                length_nm: Some(1_000_000_000),
            },
        )]);
        let orders = fabric
            .graph_hierarchy
            .iter()
            .map(|n| {
                (
                    n.path.clone(),
                    HierarchyOrderDecision {
                        sibling_order: n.sibling_order,
                        provenance: HierarchyOrderProvenance::Selected {},
                    },
                )
            })
            .collect();
        Self {
            orders,
            root,
            manifest,
            specifications,
            constraints,
            bindings,
            cables,
            fabric,
        }
    }
}

#[test]
fn coherent_height_claim_and_model_mutation_cannot_replace_captured_parameter() {
    let mut f = Fixture::new();
    check_direct_inventory(f.inputs(), &f.fabric).unwrap();
    f.fabric.computes[0].height_u = Some(3);
    f.bindings
        .get_mut("left")
        .unwrap()
        .facts
        .get_mut("rack_units")
        .unwrap()
        .value = Some(3);
    // These internally consistent output objects are still valid native roots.
    f.fabric.validate_required_reachability_domains().unwrap();
    f.fabric.nvlink_projection().unwrap();
    assert!(
        check_direct_inventory(f.inputs(), &f.fabric).is_err(),
        "accepted coherently forged height instead of captured HEIGHT=2"
    );
}

#[test]
fn exact_inventory_and_named_incidence_reject_output_mutations() {
    for mutation in 0..7 {
        let mut f = Fixture::new();
        match mutation {
            0 => {
                f.fabric.computes.pop();
            }
            1 => {
                f.fabric.computes.push(f.fabric.computes[0].clone());
            }
            2 => {
                f.fabric.computes[0].ports[0].index = 12;
            }
            3 => {
                f.fabric.connections.clear();
                f.fabric.connectors.clear();
                f.cables.clear();
            }
            4 => {
                // A coherent reversal retains the undirected graph but changes exact authored cable-end binding.
                let connection = &mut f.fabric.connections[0];
                std::mem::swap(&mut connection.src_path, &mut connection.dst_path);
                let (a, b) = f.fabric.connectors.split_at_mut(1);
                std::mem::swap(&mut a[0].bind_port, &mut b[0].bind_port);
            }
            5 => {
                f.bindings.remove("right");
            }
            6 => {
                f.bindings
                    .insert("extra".into(), f.bindings["left"].clone());
            }
            _ => unreachable!(),
        }
        assert!(
            check_direct_inventory(f.inputs(), &f.fabric).is_err(),
            "accepted inventory mutation {mutation}"
        );
    }
}

#[test]
fn source_unknown_height_is_preserved_and_never_replaced_by_zero() {
    let mut f = Fixture::new();
    f.specifications
        .get_mut("example.server.v1")
        .unwrap()
        .facts
        .rack_units
        .as_mut()
        .unwrap()
        .value = serde_json::from_value(json!({"unknown":"not supplied"})).unwrap();
    for name in ["left", "right"] {
        let binding = f.bindings.get_mut(name).unwrap();
        binding.specification = f.specifications["example.server.v1"].clone();
        binding.facts.get_mut("rack_units").unwrap().value = None;
    }
    for device in &mut f.fabric.computes {
        device.height_u = None;
    }
    check_direct_inventory(f.inputs(), &f.fabric).unwrap();
    f.fabric.computes[0].height_u = Some(0);
    assert!(check_direct_inventory(f.inputs(), &f.fabric).is_err());
}

#[test]
fn sparse_indices_roles_and_explicit_part_labels_have_exact_identity() {
    let mut f = Fixture::new();
    let specification = f.specifications.get_mut("example.server.v1").unwrap();
    specification.terminals[0].logical_index = Some(12);
    specification.terminals[0].topology_direction =
        Some(fabric_design::specification::TopologyDirection::Up);
    specification.part_number = Some("explicit part".into());
    specification.part_model = Some("explicit label".into());
    for name in ["left", "right"] {
        f.bindings.get_mut(name).unwrap().specification = specification.clone();
    }
    for device in &mut f.fabric.computes {
        // RT-ARCH-138: the sparse logical index orders the bank; the persisted
        // `PortDef.index` is the 0-based ordinal within it.
        device.ports[0].index = 0;
        device.ports[0].direction = PortDirection::Up;
        device.part = Some(
            serde_json::from_value(json!({
                "manufacturer":"","part_number":"explicit part","model":"explicit label",
                "uom":"each","qty":1,"tags":[]
            }))
            .unwrap(),
        );
    }
    check_direct_inventory(f.inputs(), &f.fabric).unwrap();
    let mut raw_logical_index = f.fabric.clone();
    raw_logical_index.computes[0].ports[0].index = 12;
    assert!(check_direct_inventory(f.inputs(), &raw_logical_index).is_err());
    f.fabric.computes[0].part.as_mut().unwrap().model = Some("inferred label".into());
    assert!(check_direct_inventory(f.inputs(), &f.fabric).is_err());
}

#[test]
fn correlated_modes_cannot_be_replaced_by_scalar_cross_product() {
    let mut f = Fixture::new();
    let specification = f.specifications.get_mut("example.server.v1").unwrap();
    specification.modes = serde_json::from_value(json!([
        {"id":"a","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":4}},
        {"id":"b","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}}
    ])).unwrap();
    specification.terminals[0].modes = vec!["a".into(), "b".into()];
    for name in ["left", "right"] {
        let bound = f.bindings.get_mut(name).unwrap();
        bound.specification = specification.clone();
        bound.modes = serde_json::from_value(json!({
            "a":{"protocol":"ethernet","generation":null,"rate_bps":100000000000u64,"lanes":4},
            "b":{"protocol":"ethernet","generation":null,"rate_bps":200000000000u64,"lanes":1}
        }))
        .unwrap();
    }
    let error = check_direct_inventory(f.inputs(), &f.fabric)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("complete correlated endpoint mode"),
        "{error}"
    );
    // A real whole tuple is admissible, even when endpoint mode names differ from cable mode names.
    f.specifications.get_mut("example.server.v1").unwrap().modes[0].lanes =
        Some(serde_json::from_value(json!({"literal":1})).unwrap());
    for name in ["left", "right"] {
        let bound = f.bindings.get_mut(name).unwrap();
        bound.specification = f.specifications["example.server.v1"].clone();
        bound.modes.get_mut("a").unwrap().lanes = Some(1);
    }
    check_direct_inventory(f.inputs(), &f.fabric).unwrap();
}

#[test]
fn a_part_with_a_terminal_template_is_refused_like_any_uncovered_capability() {
    // RT-ARCH-744: a run of terminals is expanded at binding; the native refinement does not
    // cover it and keeps refusing.
    let mut f = Fixture::new();
    let server = f.specifications.get_mut("example.server.v1").unwrap();
    for terminal in &mut server.terminals {
        terminal.logical_index = None;
    }
    server.interfaces.insert(
        "run".into(),
        serde_json::from_value(json!({"direction": "inout", "granularity": "link",
            "binding": {"kind": "template", "template": "t"}}))
        .unwrap(),
    );
    f.specifications
        .get_mut("example.server.v1")
        .unwrap()
        .terminal_templates = serde_json::from_value(json!([{
        "id": "t", "ports": {"parameter": "HEIGHT"}, "modes": ["eth100"]
    }]))
    .unwrap();
    let error = check_direct_inventory(f.inputs(), &f.fabric)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("unsupported refinement coverage: component capabilities"),
        "{error}"
    );
}

#[test]
fn a_part_with_a_lane_face_template_and_cages_is_refused_before_and_after_expansion() {
    // RT-ARCH-814 step 4b.3i-templates: a run of lane faces with cages and optics is outside the
    // native refinement as authored (a template) and as expanded (lane groups, partitions and
    // installed transceivers); coverage is not extended.
    let mut f = Fixture::new();
    let server = f.specifications.get_mut("example.server.v1").unwrap();
    for terminal in &mut server.terminals {
        terminal.logical_index = None;
    }
    server.interfaces.insert(
        "run".into(),
        serde_json::from_value(json!({"direction": "inout", "granularity": "lane",
            "binding": {"kind": "template", "template": "t"}}))
        .unwrap(),
    );
    server.terminal_templates = serde_json::from_value(json!([{
        "id": "t", "ports": {"parameter": "PORTS"}, "modes": ["eth100"], "connector": "Mpo12",
        "faces": {"per_port": 2, "lanes": 4},
        "cage": {"id": "cage", "form_factor": "OSFP", "capacity_bps": 800_000_000_000u64,
                 "slice_capacity_bps": 100_000_000_000u64,
                 "lane_mapping_unknown": "unknown",
                 "transceiver": {"id": "xcvr", "catalog_ref": "x"}}
    }]))
    .unwrap();
    let authored = f.specifications["example.server.v1"].clone();
    let refused = |f: &Fixture| {
        check_direct_inventory(f.inputs(), &f.fabric)
            .unwrap_err()
            .to_string()
    };
    let error = refused(&f);
    assert!(
        error.contains("unsupported refinement coverage: component capabilities"),
        "{error}"
    );
    // The expanded form, which is what a bound part holds, is refused for its lane groups,
    // partitions and optics.
    let parameters = std::collections::BTreeMap::from([(
        "PORTS".to_owned(),
        fabric_design::specification::ParameterValue::Integer(2),
    )]);
    let expanded = authored
        .expand_terminal_templates(Some(&parameters))
        .unwrap();
    assert!(!expanded.lane_groups.is_empty() && !expanded.transceivers.is_empty());
    f.specifications
        .insert("example.server.v1".into(), expanded);
    let error = refused(&f);
    assert!(
        error.contains("unsupported refinement coverage: component capabilities"),
        "{error}"
    );
}

#[test]
fn forged_bound_rate_and_unsupported_source_features_fail_closed() {
    let mut f = Fixture::new();
    f.bindings
        .get_mut("cable")
        .unwrap()
        .modes
        .get_mut("eth100")
        .unwrap()
        .rate_bps = Some(400_000_000_000);
    f.cables.get_mut("cable").unwrap().rate_bps = Some(400_000_000_000);
    let error = check_direct_inventory(f.inputs(), &f.fabric)
        .unwrap_err()
        .to_string();
    assert!(error.contains("claims differ"), "{error}");
    let mut f = Fixture::new();
    f.manifest.objectives.push("minimize_cable_length".into());
    let error = check_direct_inventory(f.inputs(), &f.fabric)
        .unwrap_err()
        .to_string();
    assert!(error.contains("unsupported refinement coverage"), "{error}");
    let mut f = Fixture::new();
    f.specifications
        .get_mut("example.server.v1")
        .unwrap()
        .facts
        .power =
        Some(serde_json::from_value(json!({"unit":"milliwatts","value":{"literal":10}})).unwrap());
    f.specifications
        .get_mut("example.server.v1")
        .unwrap()
        .facts
        .power_basis = Some(fabric_design::specification::PowerBasis::Rated);
    let error = check_direct_inventory(f.inputs(), &f.fabric)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("unsupported refinement coverage: component facts"),
        "{error}"
    );
}

#[test]
fn optional_fixed_ports_remain_inventory_without_invented_cables() {
    let mut f = Fixture::new();
    let specification = f.specifications.get_mut("example.server.v1").unwrap();
    let mut spare = specification.terminals[0].clone();
    spare.id = "spare".into();
    spare.logical_index = Some(40);
    specification.terminals.push(spare);
    specification.interfaces.insert("spare".into(),serde_json::from_value(json!({"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["spare"]},"required":false})).unwrap());
    f.root
        .design
        .modules
        .get_mut("server")
        .unwrap()
        .ports
        .insert(
            "spare".into(),
            serde_json::from_value(json!({"direction":"inout","bits":[8]})).unwrap(),
        );
    for name in ["left", "right"] {
        f.bindings.get_mut(name).unwrap().specification = specification.clone();
    }
    for device in &mut f.fabric.computes {
        device.num_nics = 2;
        // RT-ARCH-138: logical index 40 sorts after the uplink; bank ordinal 1.
        device.ports.push(PortDef {
            index: 1,
            path: format!("{}/spare", device.path),
            direction: PortDirection::Fabric,
        });
    }
    check_direct_inventory(f.inputs(), &f.fabric).unwrap();
    assert_eq!(f.fabric.connections.len(), 1);
}

#[test]
fn explicit_switch_role_is_preserved_without_inferring_hardware() {
    use fabric_design::specification::{ComponentKind, SwitchTier};
    let mut f = Fixture::new();
    let mut specification = f.specifications["example.server.v1"].clone();
    specification.id = "example.switch.v1".into();
    specification.kind = ComponentKind::Switch;
    specification.switch_tier = Some(SwitchTier::Leaf);
    f.specifications
        .insert(specification.id.clone(), specification.clone());
    let mut module = f.root.design.modules["server"].clone();
    module
        .attributes
        .insert("rt_spec".into(), json!(specification.id));
    f.root.design.modules.insert("switch".into(), module);
    let mut declaration = f.root.design.declarations["server"].clone();
    declaration.name = "switch".into();
    f.root
        .design
        .declarations
        .insert("switch".into(), declaration);
    f.root
        .design
        .modules
        .get_mut("design")
        .unwrap()
        .cells
        .get_mut("right")
        .unwrap()
        .module_type = "switch".into();
    let instance = f
        .root
        .design
        .instances
        .iter_mut()
        .find(|i| i.local_name == "right")
        .unwrap();
    instance.module_type = "switch".into();
    instance.original_module = "switch".into();
    instance.specification = Some(specification.id.clone());
    f.bindings.get_mut("right").unwrap().specification = specification.clone();
    f.fabric
        .device_hardware_facts
        .get_mut("right")
        .unwrap()
        .specification_id = specification.id;
    let device = f.fabric.computes.remove(1);
    f.fabric.graph_hierarchy[1].kind = fabric_model::schema::NodeKind::Switch;
    f.fabric.switches.push(fabric_model::SwitchDef {
        name: device.name,
        path: device.path,
        tier: "leaf".into(),
        num_ports: 1,
        ports: device.ports,
        height_u: device.height_u,
        ..Default::default()
    });
    check_direct_inventory(f.inputs(), &f.fabric).unwrap();
    f.fabric.switches[0].tier = "spine".into();
    assert!(check_direct_inventory(f.inputs(), &f.fabric).is_err());
}

#[test]
fn coherent_hierarchy_parent_forgery_must_not_replace_captured_ownership() {
    use fabric_model::{schema::NodeKind, GraphHierarchyNodeDef, MateScopeIndex};
    let mut f = Fixture::new();
    // Independent literal oracle: the source fixture declares two sibling devices at the root.
    f.fabric.graph_hierarchy = ["left", "right"]
        .into_iter()
        .enumerate()
        .map(|(i, path)| GraphHierarchyNodeDef {
            path: path.into(),
            local_id: path.into(),
            parent_path: None,
            kind: NodeKind::Compute,
            logical_plane_ordinal: None,
            sibling_order: i as u32,
            traversal_order: i as u32,
        })
        .collect();
    f.root.validate().unwrap();
    MateScopeIndex::build(&f.fabric).unwrap();
    check_direct_inventory(f.inputs(), &f.fabric).unwrap();
    // Both root and model remain structurally valid, but the source never nested right in left.
    f.fabric.graph_hierarchy[1].parent_path = Some("left".into());
    f.fabric.graph_hierarchy[1].sibling_order = 0;
    MateScopeIndex::build(&f.fabric).unwrap();
    assert!(
        check_direct_inventory(f.inputs(), &f.fabric).is_err(),
        "accepted coherent wrong-parent hierarchy instead of captured sibling ownership"
    );
}

#[test]
fn exact_hierarchy_rows_reject_missing_extra_duplicate_kind_and_local_identity() {
    for mutation in 0..5 {
        let mut f = Fixture::new();
        match mutation {
            0 => {
                f.fabric.graph_hierarchy.pop();
            }
            1 => {
                let mut extra = f.fabric.graph_hierarchy[0].clone();
                extra.path = "invented".into();
                extra.local_id = "invented".into();
                extra.sibling_order = 2;
                extra.traversal_order = 2;
                f.fabric.graph_hierarchy.push(extra);
            }
            2 => {
                f.fabric
                    .graph_hierarchy
                    .push(f.fabric.graph_hierarchy[0].clone());
            }
            3 => {
                f.fabric.graph_hierarchy[0].kind = fabric_model::schema::NodeKind::Switch;
            }
            4 => {
                f.fabric.graph_hierarchy[0].local_id = "invented local identity".into();
            }
            _ => unreachable!(),
        }
        assert!(
            check_direct_inventory(f.inputs(), &f.fabric).is_err(),
            "accepted hierarchy mutation {mutation}"
        );
    }
}

#[test]
fn hierarchy_storage_and_valid_selected_orders_do_not_create_physical_meaning() {
    let mut f = Fixture::new();
    f.root.design.instances.reverse();
    f.fabric.graph_hierarchy.reverse();
    check_direct_inventory(f.inputs(), &f.fabric).unwrap();
    // Any coherent unpinned choice is admissible; the validator does not rerun the selector.
    for (i, node) in f.fabric.graph_hierarchy.iter_mut().enumerate() {
        node.sibling_order = i as u32;
        node.traversal_order = i as u32;
        f.orders.get_mut(&node.path).unwrap().sibling_order = i as u32;
    }
    fabric_model::MateScopeIndex::build(&f.fabric).unwrap();
    check_direct_inventory(f.inputs(), &f.fabric).unwrap();
}

#[test]
fn literal_identifier_punctuation_cannot_invent_hierarchy_ancestry() {
    use fabric_design::identity::{HierarchyPath, PathSegment};
    let mut f = Fixture::new();
    let literal = "left.part/slot[7]";
    let canonical = "left%2Epart%2Fslot%5B7%5D";
    let design = f.root.design.modules.get_mut("design").unwrap();
    let cell = design.cells.remove("left").unwrap();
    design.cells.insert(literal.into(), cell);
    f.root
        .design
        .declarations
        .get_mut("design")
        .unwrap()
        .cells
        .iter_mut()
        .find(|c| c.name == "left")
        .unwrap()
        .name = literal.into();
    let instance = f
        .root
        .design
        .instances
        .iter_mut()
        .find(|i| i.local_name == "left")
        .unwrap();
    instance.local_name = literal.into();
    instance.path = HierarchyPath(vec![PathSegment::Instance {
        name: literal.into(),
    }]);
    let bound = f.bindings.remove("left").unwrap();
    f.bindings.insert(canonical.into(), bound);
    let facts = f.fabric.device_hardware_facts.remove("left").unwrap();
    f.fabric
        .device_hardware_facts
        .insert(canonical.into(), facts);
    let device = &mut f.fabric.computes[0];
    device.name = literal.into();
    device.path = canonical.into();
    device.ports[0].path = format!("{canonical}/nic0");
    f.fabric.connections[0].src_path = format!("{canonical}/nic0");
    f.fabric.connectors[0].bind_port = Some(format!("{canonical}/nic0"));
    let order = f.orders.remove("left").unwrap();
    f.orders.insert(canonical.into(), order);
    f.fabric.graph_hierarchy[0].path = canonical.into();
    f.fabric.graph_hierarchy[0].local_id = literal.into();
    check_direct_inventory(f.inputs(), &f.fabric).unwrap();
    assert_eq!(f.fabric.graph_hierarchy[0].parent_path, None);
}

fn wrapped_fixture() -> Fixture {
    use fabric_design::identity::{HierarchyPath, PathSegment};
    let mut f = Fixture::new();
    let segment = PathSegment::Instance {
        name: "group".into(),
    };
    let group = HierarchyPath(vec![segment.clone()]);
    let wrapper = f.root.design.modules["design"].clone();
    f.root.design.modules.insert("wrapper".into(), wrapper);
    f.root.design.modules.insert(
        "design".into(),
        serde_json::from_value(
            json!({"cells":{"group":{"type":"wrapper","attributes":{"src":"design.v:10"}}}}),
        )
        .unwrap(),
    );
    let mut declaration = f.root.design.declarations["design"].clone();
    declaration.name = "wrapper".into();
    f.root
        .design
        .declarations
        .insert("wrapper".into(), declaration);
    f.root.design.declarations.get_mut("design").unwrap().cells =
        serde_json::from_value(json!([{"name":"group","source":"design.v:10","scopes":[]}]))
            .unwrap();
    for instance in &mut f.root.design.instances {
        instance.path.0.insert(0, segment.clone());
        instance.parent = group.clone();
    }
    f.root.design.instances.insert(0,serde_json::from_value(json!({"path":[{"kind":"instance","name":"group"}],"parent":[],"local_name":"group","module_type":"wrapper","original_module":"wrapper","specification":null,"source":"design.v:10"})).unwrap());
    f.bindings = std::mem::take(&mut f.bindings)
        .into_iter()
        .map(|(path, value)| (format!("group/{path}"), value))
        .collect();
    f.cables = std::mem::take(&mut f.cables)
        .into_iter()
        .map(|(path, value)| (format!("group/{path}"), value))
        .collect();
    f.fabric.device_hardware_facts = std::mem::take(&mut f.fabric.device_hardware_facts)
        .into_iter()
        .map(|(path, value)| (format!("group/{path}"), value))
        .collect();
    for device in &mut f.fabric.computes {
        device.path = format!("group/{}", device.path);
        for port in &mut device.ports {
            port.path = format!("group/{}", port.path);
        }
    }
    for node in &mut f.fabric.graph_hierarchy {
        node.path = format!("group/{}", node.path);
    }
    f.orders = f
        .orders
        .into_iter()
        .map(|(path, value)| (format!("group/{path}"), value))
        .collect();
    for connection in &mut f.fabric.connections {
        connection.src_path = format!("group/{}", connection.src_path);
        connection.dst_path = format!("group/{}", connection.dst_path);
        connection.cable_name = Some("group/cable".into());
        connection.segment_cable_ids = vec!["group/cable".into()];
    }
    for connector in &mut f.fabric.connectors {
        connector.id = fabric_model::connector_id::ConnectorId::Opaque(
            format!("group/{}", connector.id).into(),
        );
        connector.bind_port = Some(format!("group/{}", connector.bind_port.as_ref().unwrap()));
        connector.mate_key = Some("group/cable".into());
        connector.authored_cable_id = Some("group/cable".into());
    }
    f
}

#[test]
fn ordinary_hdl_wrapper_is_not_an_inferred_physical_parent() {
    let f = wrapped_fixture();
    check_direct_inventory(f.inputs(), &f.fabric).unwrap();
    assert!(f
        .fabric
        .graph_hierarchy
        .iter()
        .all(|n| n.parent_path.is_none()));
    assert!(!f.fabric.graph_hierarchy.iter().any(|n| n.path == "group"));
}

#[test]
fn explicitly_modeled_owner_is_the_exact_nearest_typed_parent() {
    let mut f = wrapped_fixture();
    let mut parent = f.specifications["example.server.v1"].clone();
    parent.id = "example.parent.v1".into();
    parent.interfaces.clear();
    parent.terminals.clear();
    parent.modes.clear();
    parent.facts = Default::default();
    f.specifications.insert(parent.id.clone(), parent.clone());
    f.root
        .design
        .modules
        .get_mut("wrapper")
        .unwrap()
        .attributes
        .insert("rt_spec".into(), json!(parent.id));
    f.root
        .design
        .instances
        .iter_mut()
        .find(|i| i.local_name == "group")
        .unwrap()
        .specification = Some(parent.id.clone());
    f.bindings.insert(
        "group".into(),
        BoundSpecification {
            specification: parent.clone(),
            facts: BTreeMap::new(),
            modes: BTreeMap::new(),
            cable: None,
            numa: None,
            service_resources: BTreeMap::new(),
        },
    );
    f.fabric.computes.push(ComputeDef {
        name: "group".into(),
        path: "group".into(),
        num_nics: 0,
        ports: vec![],
        ..Default::default()
    });
    let mut facts = f.fabric.device_hardware_facts["group/left"].clone();
    facts.specification_id = parent.id;
    f.fabric.device_hardware_facts.insert("group".into(), facts);
    for node in &mut f.fabric.graph_hierarchy {
        node.parent_path = Some("group".into());
        node.traversal_order += 1;
    }
    f.orders.insert(
        "group".into(),
        HierarchyOrderDecision {
            sibling_order: 0,
            provenance: HierarchyOrderProvenance::Selected {},
        },
    );
    f.fabric.graph_hierarchy.insert(
        0,
        fabric_model::GraphHierarchyNodeDef {
            path: "group".into(),
            local_id: "group".into(),
            parent_path: None,
            kind: fabric_model::schema::NodeKind::Compute,
            logical_plane_ordinal: None,
            sibling_order: 0,
            traversal_order: 0,
        },
    );
    check_direct_inventory(f.inputs(), &f.fabric).unwrap();
    let right = f
        .fabric
        .graph_hierarchy
        .iter_mut()
        .find(|n| n.path == "group/right")
        .unwrap();
    right.parent_path = None; // Still internally consistent, but omits its explicit modeled owner.
    fabric_model::MateScopeIndex::build(&f.fabric).unwrap();
    assert!(check_direct_inventory(f.inputs(), &f.fabric).is_err());
}

#[test]
fn direct_source_cannot_acquire_an_unchecked_internal_topology_projection() {
    let mut f = Fixture::new();
    f.fabric.internal_topology = Some(Default::default());
    let error = check_direct_inventory(f.inputs(), &f.fabric)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("unexpected internal topology projection"),
        "{error}"
    );
}

fn pin(f: &mut Fixture, target: &str, slot: u64) {
    use fabric_design::constraints::{
        ConstraintObligation, ConstraintOrigin, ConstraintProperty, ConstraintValue, ObjectKind,
    };
    let file = "order.tcl".to_owned();
    let digest = "0".repeat(64); // Shape-only captured fixture; no replay/authentication claim.
    f.manifest.constraints = vec![file.clone()];
    f.constraints
        .source_documents
        .insert(file.clone(), digest.clone());
    if f.root.design.evidence.inputs.is_empty() {
        f.root
            .design
            .evidence
            .inputs
            .push(fabric_design::project::InputDigest {
                path: file.clone().into(),
                sha256: digest,
            });
    }
    let clause = ConstraintObligation {
        target: target.into(),
        kind: ObjectKind::Cell,
        property: ConstraintProperty::SiblingOrder,
        value: ConstraintValue::Unsigned(slot),
        origins: vec![ConstraintOrigin {
            file,
            line: Some(1),
        }],
        is_default: false,
        scope: None,
    };
    if let Some(order) = f.orders.get_mut(target) {
        order.provenance = HierarchyOrderProvenance::Authored {
            obligation_id: clause.id(),
        };
        order.sibling_order = slot.try_into().unwrap();
    }
    f.constraints.obligations.push(clause);
}
fn reverse_root_choices(f: &mut Fixture) {
    for node in &mut f.fabric.graph_hierarchy {
        node.sibling_order = 1 - node.sibling_order;
        node.traversal_order = 1 - node.traversal_order;
        f.orders.get_mut(&node.path).unwrap().sibling_order = node.sibling_order;
    }
}

fn physical_pin(f: &mut Fixture, target: &str, terminal: &str, top: bool) {
    use fabric_design::constraints::{ConstraintProperty, ConstraintValue, ObjectKind};
    pin(f, target, 0);
    let clause = f.constraints.obligations.last_mut().unwrap();
    clause.property = ConstraintProperty::PhysicalPort;
    clause.kind = if top {
        ObjectKind::Port
    } else {
        ObjectKind::Pin
    };
    clause.value = ConstraintValue::Text(terminal.into());
}

fn physical_vector_fixture() -> Fixture {
    let mut f = Fixture::new();
    let spec = f.specifications.get_mut("example.server.v1").unwrap();
    let mut spare = spec.terminals[0].clone();
    spare.id = "spare".into();
    spare.logical_index = Some(40);
    spec.terminals.push(spare);
    spec.interfaces.insert(
        "uplink".into(),
        serde_json::from_value(json!({
            "direction":"inout", "granularity":"link", "required":false,
            "binding":{"kind":"fixed","terminals":["nic0","spare"]}
        }))
        .unwrap(),
    );
    f.root
        .design
        .modules
        .get_mut("server")
        .unwrap()
        .ports
        .insert(
            "uplink".into(),
            serde_json::from_value(json!({
                "direction":"inout","bits":[7,8],"offset":-2,"upto":1
            }))
            .unwrap(),
        );
    for (name, wires) in [("left", vec![1, 3]), ("right", vec![2, 4])] {
        f.root
            .design
            .modules
            .get_mut("design")
            .unwrap()
            .cells
            .get_mut(name)
            .unwrap()
            .connections
            .insert(
                "uplink".into(),
                serde_json::from_value(json!(wires)).unwrap(),
            );
        f.bindings.get_mut(name).unwrap().specification = spec.clone();
    }
    for device in &mut f.fabric.computes {
        device.num_nics = 2;
        device.ports.push(PortDef {
            index: 1,
            path: format!("{}/spare", device.path),
            direction: PortDirection::Fabric,
        });
    }
    f
}

#[test]
fn fixed_physical_port_constraints_check_scalar_vector_and_top_aliases() {
    for (vector, target, terminal, top) in [
        (false, "left/uplink", "nic0", false),
        (false, "right/uplink[0]", "nic0", false),
        (false, "cable/a", "a", false),
        (false, "exposed%2Fport", "nic0", true),
        (false, "exposed%2Fport[0]", "nic0", true),
        (true, "left/uplink[-1]", "nic0", false),
        (true, "left/uplink[-2]", "spare", false),
        (true, "exposed%2Fport[7]", "nic0", true),
        (true, "exposed%2Fport[8]", "spare", true),
    ] {
        let mut f = if vector {
            physical_vector_fixture()
        } else {
            Fixture::new()
        };
        f.root
            .design
            .modules
            .get_mut("design")
            .unwrap()
            .ports
            .insert(
                "exposed/port".into(),
                serde_json::from_value(json!({
                    "direction":"inout", "bits":if vector {vec![1,3]} else {vec![1]},
                    "offset":if vector {7} else {0}
                }))
                .unwrap(),
            );
        check_direct_inventory(f.inputs(), &f.fabric).unwrap();
        physical_pin(&mut f, target, terminal, top);
        check_direct_inventory(f.inputs(), &f.fabric)
            .unwrap_or_else(|e| panic!("{target} => {terminal}: {e:#}"));
    }
}

#[test]
fn physical_port_indices_preserve_descending_hdl_vector_order_and_sibling_pins() {
    let mut f = physical_vector_fixture();
    f.root
        .design
        .modules
        .get_mut("server")
        .unwrap()
        .ports
        .get_mut("uplink")
        .unwrap()
        .upto = 0;
    pin(&mut f, "left", 0);
    check_direct_inventory(f.inputs(), &f.fabric).unwrap();
    physical_pin(&mut f, "left/uplink[-2]", "nic0", false);
    physical_pin(&mut f, "left/uplink[-1]", "spare", false);
    check_direct_inventory(f.inputs(), &f.fabric).unwrap();
    f.root
        .design
        .modules
        .get_mut("server")
        .unwrap()
        .ports
        .get_mut("uplink")
        .unwrap()
        .upto = 1;
    let error = check_direct_inventory(f.inputs(), &f.fabric)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("disagrees with captured fixed terminal"),
        "{error}"
    );
}

#[test]
fn fixed_physical_port_constraints_reject_wrong_targets_values_and_output() {
    for mutation in 0..10 {
        let mut f = physical_vector_fixture();
        physical_pin(&mut f, "left/uplink[-1]", "nic0", false);
        check_direct_inventory(f.inputs(), &f.fabric).unwrap();
        let clause = &mut f.constraints.obligations[0];
        use fabric_design::constraints::{ConstraintValue, ObjectKind};
        match mutation {
            0 => clause.value = ConstraintValue::Text("spare".into()),
            1 => clause.target = "left/uplink".into(),
            2 => clause.target = "left/uplink[0]".into(),
            3 => clause.target = "missing/uplink[-1]".into(),
            4 => clause.kind = ObjectKind::Cell,
            5 => clause.value = ConstraintValue::Unsigned(0),
            6 => clause.is_default = true,
            7 => clause.origins.clear(),
            8 => f.fabric.computes[0].ports[0].path = "left/spare".into(),
            9 => {
                let mut conflict = clause.clone();
                conflict.value = ConstraintValue::Text("spare".into());
                f.constraints.obligations.push(conflict);
            }
            _ => unreachable!(),
        }
        assert!(
            check_direct_inventory(f.inputs(), &f.fabric).is_err(),
            "accepted physical-port mutation {mutation}"
        );
    }
}

#[test]
fn top_physical_port_requires_exactly_one_device_owner_and_one_bit() {
    for wires in [vec![1, 2], vec![99], vec![1]] {
        let mut f = Fixture::new();
        f.root
            .design
            .modules
            .get_mut("design")
            .unwrap()
            .ports
            .insert(
                "exposed".into(),
                serde_json::from_value(json!({
                    "direction":"inout","bits":wires
                }))
                .unwrap(),
            );
        physical_pin(&mut f, "left/uplink", "nic0", false);
        check_direct_inventory(f.inputs(), &f.fabric).unwrap();
        physical_pin(&mut f, "exposed", "nic0", true);
        if wires == vec![1] {
            // A second electronic owner aliases the same HDL wire. Cable ends
            // alone must not count as extra electronic owners (positive above).
            f.root
                .design
                .modules
                .get_mut("design")
                .unwrap()
                .cells
                .get_mut("right")
                .unwrap()
                .connections
                .insert("uplink".into(), serde_json::from_value(json!([1])).unwrap());
        }
        assert!(check_direct_inventory(f.inputs(), &f.fabric).is_err());
    }
}

#[test]
fn authored_root_and_wrapper_child_pins_preserve_exact_provenance() {
    for mut f in [Fixture::new(), wrapped_fixture()] {
        let target = f.fabric.graph_hierarchy[1].path.clone();
        reverse_root_choices(&mut f);
        pin(&mut f, &target, 0);
        check_direct_inventory(f.inputs(), &f.fabric).unwrap();
        f.root.design.instances.reverse();
        f.root
            .design
            .declarations
            .get_mut("design")
            .unwrap()
            .cells
            .reverse();
        f.fabric.graph_hierarchy.reverse();
        check_direct_inventory(f.inputs(), &f.fabric).unwrap();
        reverse_root_choices(&mut f);
        fabric_model::MateScopeIndex::build(&f.fabric).unwrap();
        assert!(
            check_direct_inventory(f.inputs(), &f.fabric).is_err(),
            "coherent pinned reorder escaped source pin"
        );
    }
}

#[test]
fn order_witness_coverage_provenance_and_independent_order_mutations_reject() {
    for mutation in 0..7 {
        let mut f = Fixture::new();
        check_direct_inventory(f.inputs(), &f.fabric).unwrap();
        match mutation {
            0 => {
                f.orders.remove("left");
            }
            1 => {
                f.orders.insert("foreign".into(), f.orders["left"].clone());
            }
            2 => {
                f.orders.get_mut("left").unwrap().provenance = HierarchyOrderProvenance::Authored {
                    obligation_id: "forged".into(),
                };
            }
            3 => {
                for n in &mut f.fabric.graph_hierarchy {
                    n.sibling_order = 1 - n.sibling_order;
                    f.orders.get_mut(&n.path).unwrap().sibling_order = n.sibling_order;
                }
            }
            4 => {
                for n in &mut f.fabric.graph_hierarchy {
                    n.traversal_order = 1 - n.traversal_order;
                }
            }
            5 => {
                f.fabric.graph_hierarchy[1].sibling_order = 0;
                f.orders.get_mut("right").unwrap().sibling_order = 0;
            }
            6 => {
                f.fabric.graph_hierarchy[1].sibling_order = 2;
                f.orders.get_mut("right").unwrap().sibling_order = 2;
            }
            _ => unreachable!(),
        }
        assert!(
            check_direct_inventory(f.inputs(), &f.fabric).is_err(),
            "accepted order mutation {mutation}"
        );
    }
}

#[test]
fn missing_or_relabelled_pin_and_unmodeled_targets_cannot_be_admitted() {
    for mutation in 0..6 {
        let mut f = Fixture::new();
        pin(&mut f, "left", 0);
        check_direct_inventory(f.inputs(), &f.fabric).unwrap();
        match mutation {
            0 => {
                f.orders.get_mut("left").unwrap().provenance = HierarchyOrderProvenance::Selected {}
            }
            1 => {
                f.orders.get_mut("left").unwrap().provenance = HierarchyOrderProvenance::Authored {
                    obligation_id: "forged".into(),
                }
            }
            2 => pin(&mut f, "right", 0),
            3 => pin(&mut f, "cable", 0),
            4 => {
                f.constraints.obligations[0].is_default = true;
            }
            5 => {
                f.constraints.obligations[0].origins.clear();
            }
            _ => unreachable!(),
        }
        assert!(
            check_direct_inventory(f.inputs(), &f.fabric).is_err(),
            "accepted authored pin mutation {mutation}"
        );
    }
    let mut f = wrapped_fixture();
    pin(&mut f, "group", 0);
    assert!(check_direct_inventory(f.inputs(), &f.fabric).is_err());
}

#[test]
fn resolved_zero_unselected_mode_quantities_reject() {
    use fabric_design::project::ParameterValue;
    let mut accepted = Vec::new();
    for field in ["rate_bps", "lanes"] {
        let mut f = Fixture::new();
        let positive = if field == "rate_bps" {
            400_000_000_000
        } else {
            4
        };
        f.root
            .design
            .declarations
            .get_mut("server")
            .unwrap()
            .parameters
            .insert("OPTIONAL_VALUE".into());
        f.root
            .design
            .modules
            .get_mut("server")
            .unwrap()
            .typed_parameters
            .insert("OPTIONAL_VALUE".into(), ParameterValue::Integer(positive));
        let mut mode = json!({"id":"optional400", "protocol":"ethernet", "rate_bps":{"literal":400_000_000_000_u64}, "lanes":{"literal":4}});
        mode[field] = json!({"parameter":"OPTIONAL_VALUE"});
        let spec = f.specifications.get_mut("example.server.v1").unwrap();
        spec.modes.push(serde_json::from_value(mode).unwrap());
        spec.terminals[0].modes.push("optional400".into());
        let source = spec.clone();
        for name in ["left", "right"] {
            let bound = f.bindings.get_mut(name).unwrap();
            bound.specification = source.clone();
            bound.modes.insert(
                "optional400".into(),
                serde_json::from_value(
                    json!({"protocol":"ethernet","rate_bps":400_000_000_000_u64,"lanes":4}),
                )
                .unwrap(),
            );
        }
        f.root.validate().unwrap();
        let registry = SpecificationRegistry {
            components: f.specifications.clone(),
            connectors: Default::default(),
        };
        let module = &f.root.design.modules["server"];
        let ports = module
            .ports
            .iter()
            .map(|(name, port)| {
                (
                    name.clone(),
                    fabric_design::specification::HdlPort {
                        direction: serde_json::from_value(json!(port.direction)).unwrap(),
                        width: port.bits.len(),
                    },
                )
            })
            .collect();
        registry
            .bind("example.server.v1", &ports, &module.typed_parameters)
            .unwrap();
        check_direct_inventory(f.inputs(), &f.fabric).unwrap();

        f.root
            .design
            .modules
            .get_mut("server")
            .unwrap()
            .typed_parameters
            .insert("OPTIONAL_VALUE".into(), ParameterValue::Integer(0));
        for name in ["left", "right"] {
            let bound = f
                .bindings
                .get_mut(name)
                .unwrap()
                .modes
                .get_mut("optional400")
                .unwrap();
            if field == "rate_bps" {
                bound.rate_bps = Some(0);
            } else {
                bound.lanes = Some(0);
            }
        }
        f.root.validate().unwrap();
        source.validate().unwrap();
        let module = &f.root.design.modules["server"];
        let producer_error = registry
            .bind("example.server.v1", &ports, &module.typed_parameters)
            .unwrap_err()
            .to_string();
        assert!(
            producer_error.contains("must be positive"),
            "{producer_error}"
        );
        if check_direct_inventory(f.inputs(), &f.fabric).is_ok() {
            accepted.push(field);
        }
        // Neither absent nor explicitly unknown capability is a known zero.
        for unknown in [None, Some(json!({"unknown":"not supplied"}))] {
            let spec = f.specifications.get_mut("example.server.v1").unwrap();
            let mode = spec
                .modes
                .iter_mut()
                .find(|m| m.id == "optional400")
                .unwrap();
            let value = unknown.map(|value| serde_json::from_value(value).unwrap());
            if field == "rate_bps" {
                mode.rate_bps = value;
            } else {
                mode.lanes = value;
            }
            let source = spec.clone();
            for name in ["left", "right"] {
                let bound = f.bindings.get_mut(name).unwrap();
                bound.specification = source.clone();
                let mode = bound.modes.get_mut("optional400").unwrap();
                if field == "rate_bps" {
                    mode.rate_bps = None;
                } else {
                    mode.lanes = None;
                }
            }
            check_direct_inventory(f.inputs(), &f.fabric).unwrap();
        }
    }
    assert!(
        accepted.is_empty(),
        "accepted resolved zero quantities in advertised unselected modes: {accepted:?}"
    );
}

/// RT-ARCH-128: every registered Tcl property without an independent checker must
/// fail closed by name, including properties added after the last trust pins
/// (`RT_PREFERRED_PORT`, `RT_ALLOWED_RACK_U`, `RT_PREFERRED_RACK_U`).
#[test]
fn every_unchecked_constraint_property_fails_closed_by_name() {
    use fabric_design::constraints::{ConstraintProperty, ConstraintValue};
    let mut rejected = 0;
    for property in ConstraintProperty::ALL {
        if matches!(
            property,
            ConstraintProperty::SiblingOrder
                | ConstraintProperty::PhysicalPort
                | ConstraintProperty::RackU
                | ConstraintProperty::SwitchTier
        ) {
            continue;
        }
        let mut f = Fixture::new();
        pin(&mut f, "left", 0);
        let clause = f.constraints.obligations.last_mut().unwrap();
        clause.property = property;
        clause.value = ConstraintValue::Unsigned(1);
        f.orders.get_mut("left").unwrap().provenance = HierarchyOrderProvenance::Selected {};
        let error = check_direct_inventory(f.inputs(), &f.fabric)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(&format!(
                "unsupported refinement coverage: constraint property {}",
                property.name()
            )),
            "{}: {error}",
            property.name()
        );
        rejected += 1;
    }
    assert_eq!(rejected, ConstraintProperty::ALL.len() - 4);
}

/// RT-ARCH-744: the checked switch tier fails closed on a value that is not text.
#[test]
fn a_switch_tier_clause_with_a_non_text_value_fails_closed() {
    use fabric_design::constraints::{ConstraintProperty, ConstraintValue};
    let mut f = Fixture::new();
    pin(&mut f, "left", 0);
    let clause = f.constraints.obligations.last_mut().unwrap();
    clause.property = ConstraintProperty::SwitchTier;
    clause.value = ConstraintValue::Unsigned(1);
    f.orders.get_mut("left").unwrap().provenance = HierarchyOrderProvenance::Selected {};
    let error = check_direct_inventory(f.inputs(), &f.fabric)
        .unwrap_err()
        .to_string();
    assert!(error.contains("a switch tier must be text"), "{error}");
}

/// RT-ARCH-128: authored resource budgets bound producer work only (a budget stop
/// publishes no model), so coherent budgets cannot change the checked result. An
/// invalid (zero) budget is malformed input and must not be silently admitted.
#[test]
fn authored_resource_budgets_are_non_semantic_but_validated() {
    let mut f = Fixture::new();
    f.manifest.resource_budgets.resolution_seconds = Some(1800);
    f.manifest.resource_budgets.constraint_commands = Some(5_000_000);
    f.manifest.resource_budgets.elaboration_output_bytes = Some(1 << 30);
    check_direct_inventory(f.inputs(), &f.fabric).unwrap();
    for field in 0..3 {
        let mut f = Fixture::new();
        match field {
            0 => f.manifest.resource_budgets.resolution_seconds = Some(0),
            1 => f.manifest.resource_budgets.constraint_commands = Some(0),
            2 => f.manifest.resource_budgets.elaboration_output_bytes = Some(0),
            _ => unreachable!(),
        }
        let error = check_direct_inventory(f.inputs(), &f.fabric)
            .unwrap_err()
            .to_string();
        assert!(error.contains("must be positive"), "{field}: {error}");
    }
}

/// The exported coverage manifest must name every serialized manifest field and
/// every registered constraint property, so audits cannot drift from the checker.
#[test]
fn coverage_manifest_names_every_manifest_field_and_property() {
    use fabric_design::constraints::ConstraintProperty;
    use fabric_trust::native_refinement::{
        constraint_property_coverage, manifest_field_coverage, RefinementCoverage,
    };
    let mut manifest = Fixture::new().manifest;
    manifest.resource_budgets.resolution_seconds = Some(1);
    manifest
        .generation_locks
        .push(fabric_design::project::GenerationLockDeclaration {
            path: "generation.lock.json".into(),
            root: ".".into(),
        });
    manifest
        .vendor_pin_tables
        .push(fabric_design::project::VendorPinTable {
            specification: "package".into(),
            path: "pins.csv".into(),
        });
    let serialized = serde_json::to_value(&manifest).unwrap();
    let fields = serialized
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect::<std::collections::BTreeSet<_>>();
    let covered = manifest_field_coverage()
        .iter()
        .map(|(name, _)| name.to_string())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(fields, covered);
    let checked = ConstraintProperty::ALL
        .into_iter()
        .filter(|p| constraint_property_coverage(*p) == RefinementCoverage::Checked)
        .collect::<Vec<_>>();
    assert_eq!(
        checked,
        [
            ConstraintProperty::RackU,
            ConstraintProperty::SiblingOrder,
            ConstraintProperty::PhysicalPort,
            ConstraintProperty::SwitchTier
        ]
    );
    assert_eq!(ConstraintProperty::ALL.len(), 58);
    for property in [
        ConstraintProperty::PreferredPort,
        ConstraintProperty::AllowedRackU,
        ConstraintProperty::PreferredRackU,
        ConstraintProperty::ProveCableFailures,
    ] {
        assert_eq!(
            constraint_property_coverage(property),
            RefinementCoverage::Unsupported
        );
    }
}

/// RT-ARCH-128 box 4: each of the 54 properties outside the native inventory checker
/// carries an explicit, named `Unsupported` decision, the four checked
/// properties carry none, and an authored use still fails closed naming the
/// decision family.
#[test]
fn every_unrefined_property_has_a_recorded_unsupported_decision() {
    use fabric_design::constraints::{ConstraintProperty, ConstraintValue};
    use fabric_trust::native_refinement::{
        constraint_property_coverage, unsupported_property_decision, RefinementCoverage,
    };
    const FAMILIES: [&str; 13] = [
        "physical_geometry",
        "route",
        "link_requirement",
        "bandwidth",
        "reachability",
        "survivable_reachability",
        "power",
        "isolation",
        "wiring",
        "board",
        "selection_domain",
        "preference",
        "reference_designator",
    ];
    let mut families = std::collections::BTreeMap::<&str, usize>::new();
    for property in ConstraintProperty::ALL {
        let decision = unsupported_property_decision(property);
        match constraint_property_coverage(property) {
            RefinementCoverage::Checked => {
                assert!(decision.is_none(), "{} is checked", property.name())
            }
            RefinementCoverage::Unsupported => {
                let decision = decision
                    .unwrap_or_else(|| panic!("{} has no recorded decision", property.name()));
                assert!(FAMILIES.contains(&decision.family), "{decision:?}");
                if property == ConstraintProperty::ProveCableFailures {
                    assert_eq!(decision.family, "survivable_reachability");
                    assert_eq!(decision.enforced_by, "fabric-cli survivability");
                } else {
                    assert!(
                        decision.enforced_by.starts_with("fabric-engine "),
                        "{decision:?}"
                    );
                }
                assert!(decision.reason.len() > 20, "{decision:?}");
                *families.entry(decision.family).or_default() += 1;
                let mut f = Fixture::new();
                pin(&mut f, "left", 0);
                let clause = f.constraints.obligations.last_mut().unwrap();
                clause.property = property;
                clause.value = ConstraintValue::Unsigned(1);
                f.orders.get_mut("left").unwrap().provenance =
                    HierarchyOrderProvenance::Selected {};
                let error = check_direct_inventory(f.inputs(), &f.fabric)
                    .unwrap_err()
                    .to_string();
                assert!(
                    error.contains(&format!(
                        "unsupported refinement coverage: constraint property {} ({})",
                        property.name(),
                        decision.family
                    )),
                    "{error}"
                );
            }
            other => panic!("{} has unexpected coverage {other:?}", property.name()),
        }
    }
    assert_eq!(families.values().sum::<usize>(), 54);
    assert_eq!(families.len(), FAMILIES.len(), "{families:?}");
}
