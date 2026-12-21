#![cfg(feature = "verilog")]
//! Actual frontend capture and model production, followed by tool/source-free partial checking.
use fabric_design::{
    root::{StructuralRoot, ROOT_FORMAT},
    specification::SpecificationRegistry,
};
use fabric_trust::native_refinement::{
    check_captured_direct_inventory, check_direct_inventory, NativeInventoryInputs,
};
use fabric_verilog::{elaborate::Elaborator, project::Project};
use std::{collections::BTreeMap, fs};

fn check_real_design(
    script: Option<&str>,
    require_tcl_binding: bool,
    specification_forgery: Option<&str>,
) {
    check_real_design_medium(script, require_tcl_binding, specification_forgery, false);
}

fn check_real_design_medium(
    script: Option<&str>,
    require_tcl_binding: bool,
    specification_forgery: Option<&str>,
    copper: bool,
) {
    let rack_source = script.is_some_and(|source| source.contains("RT_RACK_U"));
    let directory = tempfile::tempdir().unwrap();
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/direct");
    for name in ["design.v", "design.json", "devices.json"] {
        fs::copy(fixture.join(name), directory.path().join(name)).unwrap();
    }
    if copper {
        let path = directory.path().join("devices.json");
        let mut specs: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        for component in specs["components"].as_array_mut().unwrap() {
            if let Some(cable) = component.get_mut("cable") {
                cable["medium"] = serde_json::json!("copper");
                cable.as_object_mut().unwrap().remove("fiber_strands");
            }
        }
        fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
    }
    if rack_source {
        let path = directory.path().join("design.v");
        let source = fs::read_to_string(&path).unwrap().replace(
            "module design;",
            "(* rt_spec = \"example.rack.v1\" *)\nmodule rack_body;",
        );
        fs::write(
            path,
            format!("{source}\nmodule design; rack_body rack(); endmodule\n"),
        )
        .unwrap();
        let path = directory.path().join("devices.json");
        let mut registry: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        registry["components"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "id":"example.rack.v1", "revision":"1", "kind":"rack",
                "source":{"title":"Illustrative rack", "reference":"fixture", "revision":"1"},
                "facts":{"rack_units":{"value":{"literal":6},"unit":"rack_units"}},
                "containment":{"allowed_children":["computer","cable"]}
            }));
        fs::write(path, serde_json::to_vec(&registry).unwrap()).unwrap();
    }
    if let Some(script) = script {
        let path = directory.path().join("design.json");
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        manifest["constraints"] = serde_json::json!(["order.tcl"]);
        fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        fs::write(directory.path().join("order.tcl"), script).unwrap();
    }
    let project = Project::load(directory.path().join("design.v")).unwrap();
    let elaborated = Elaborator::default()
        .elaborate(&project, &BTreeMap::new())
        .unwrap();
    let root_bytes =
        serde_json::to_vec(&serde_json::json!({"format":ROOT_FORMAT,"design":elaborated})).unwrap();
    let manifest_bytes = serde_json::to_vec(&project.manifest).unwrap();
    let capture = if require_tcl_binding || specification_forgery.is_some() {
        let root = StructuralRoot::decode(&root_bytes).unwrap();
        Some(fabric_design::capture::CapturedProject {
            format: "computwin.captured-project.v1".into(),
            manifest_identity: project.manifest_path.to_str().unwrap().into(),
            inputs: root
                .design
                .evidence
                .inputs
                .iter()
                .map(|input| fabric_design::capture::CapturedInput {
                    identity: input.path.to_str().unwrap().into(),
                    bytes: fs::read(&input.path).unwrap(),
                })
                .collect(),
        })
    } else {
        None
    };
    let specifications = fs::read_to_string(directory.path().join("devices.json")).unwrap();
    let archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &directory.path().join("design.v"),
        archive.path(),
        Default::default(),
        false,
    )
    .unwrap();
    let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let stored = fabric_engine::model_store::physical::load_for_graph(&db).unwrap();
    let tables = stored.component_tables().unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let mut block_elab = Elaborator::default();
    block_elab.omit_index_copies = true;
    let blocks = block_elab
        .elaborate_blocks(&project, &BTreeMap::new())
        .unwrap();
    let evaluated_constraints =
        fabric_engine::verilog_constraints::prepare(&project, &elaborated, &BTreeMap::new())
            .unwrap();
    let scoped = fabric_engine::build::scoped::evaluate(&project, &blocks).unwrap();
    let cx = fabric_engine::build::BuildCx::for_compilation(&blocks, &registry)
        .unwrap()
        .with_scoped(&scoped);
    let expanded = fabric_engine::build::expand::expand_full(
        &stored.model,
        &cx,
        &project.root,
        Some(&evaluated_constraints),
    )
    .unwrap();
    let mut components_json = serde_json::Map::new();
    let mut cables_json = serde_json::Map::new();
    let configured_classes = fabric_engine::term_graph::link_configurations(&stored).unwrap();
    for (path, binding_id) in &tables.components {
        let ref_obj = &tables.component_bindings[binding_id];
        let spec_id = ref_obj["specification_id"].as_str().unwrap();
        let spec_obj = &tables.component_specifications[spec_id];
        components_json.insert(
            path.clone(),
            serde_json::json!({
                "specification": spec_obj,
                "facts": ref_obj.get("facts").cloned().unwrap_or_else(|| serde_json::json!({})),
                "modes": ref_obj.get("modes").cloned().unwrap_or_else(|| serde_json::json!({})),
                "cable": ref_obj.get("cable").cloned().unwrap_or(serde_json::Value::Null),
                "numa": ref_obj.get("numa").cloned().unwrap_or(serde_json::Value::Null),
                "service_resources": ref_obj.get("service_resources").cloned().unwrap_or_else(|| serde_json::json!({})),
            }),
        );
        if spec_obj["kind"] == "cable" {
            let class = &configured_classes[0];
            cables_json.insert(
                path.clone(),
                serde_json::json!({
                    "mode": class.mode,
                    "rate_bps": class.rate_bps,
                    "length_nm": class.length_nm,
                }),
            );
        }
    }
    let claims = serde_json::to_vec(&serde_json::json!({
        "fabric": expanded.fabric,
        "components": components_json,
        "link_configurations": cables_json,
        "constraints": evaluated_constraints,
        "hierarchy_context": expanded.hierarchy_context,
    }))
    .unwrap();
    fs::remove_dir_all(directory.path()).unwrap();
    assert!(!directory.path().exists());
    drop(project);
    drop(expanded);
    drop(stored);
    // Deserialize captured facts only. No subsequent frontend or filesystem driver is involved.
    let root = StructuralRoot::decode(&root_bytes).unwrap();
    let manifest = serde_json::from_slice(&manifest_bytes).unwrap();
    let specifications = SpecificationRegistry::from_json(&specifications)
        .unwrap()
        .components;
    let claims: serde_json::Value = serde_json::from_slice(&claims).unwrap();
    let mut fabric: fabric_model::FabricDef =
        serde_json::from_value(claims["fabric"].clone()).unwrap();
    let mut bindings = serde_json::from_value(claims["components"].clone()).unwrap();
    let cables = serde_json::from_value(claims["link_configurations"].clone()).unwrap();
    let constraints = serde_json::from_value(claims["constraints"].clone()).unwrap();
    let orders =
        serde_json::from_value(claims["hierarchy_context"]["sibling_order"].clone()).unwrap();
    if rack_source {
        let constraint_set: &fabric_design::constraints::ConstraintSet = &constraints;
        assert_eq!(constraint_set.obligations.len(), 1);
        let clause = &constraint_set.obligations[0];
        assert_eq!(
            clause.property,
            fabric_design::constraints::ConstraintProperty::RackU
        );
        assert_eq!(clause.target, "rack/left");
        assert_eq!(
            clause.value,
            fabric_design::constraints::ConstraintValue::Unsigned(1)
        );
        assert_eq!(
            fabric.device_rack_placements["rack/left"],
            fabric_model::RackPlacement {
                rack_path: "rack".into(),
                start_u: 1,
                height_u: 2,
            }
        );
    } else if script.is_some_and(|source| source.contains("RT_PHYSICAL_PORT")) {
        let constraint_set: &fabric_design::constraints::ConstraintSet = &constraints;
        assert_eq!(constraint_set.obligations.len(), 1);
        let clause = &constraint_set.obligations[0];
        assert_eq!(
            clause.property,
            fabric_design::constraints::ConstraintProperty::PhysicalPort
        );
        assert_eq!(clause.target, "left/uplink");
        assert_eq!(
            clause.value,
            fabric_design::constraints::ConstraintValue::Text("nic0".into())
        );
    } else if script.is_some() {
        let constraint_set: &fabric_design::constraints::ConstraintSet = &constraints;
        assert_eq!(constraint_set.obligations.len(), 1);
        assert_eq!(
            constraint_set.obligations[0].property,
            fabric_design::constraints::ConstraintProperty::SiblingOrder
        );
        assert_eq!(constraint_set.obligations[0].target, "right");
        assert_eq!(
            constraint_set.obligations[0].value,
            fabric_design::constraints::ConstraintValue::Unsigned(0)
        );
        let right = fabric
            .graph_hierarchy
            .iter()
            .find(|row| row.path == "right")
            .unwrap();
        assert_eq!((right.sibling_order, right.traversal_order), (0, 0));
    }
    let checked = check_direct_inventory(
        NativeInventoryInputs {
            root: &root,
            manifest: &manifest,
            specifications: &specifications,
            constraints: &constraints,
            observed_bindings: &bindings,
            observed_cables: &cables,
            observed_order: &orders,
        },
        &fabric,
    )
    .unwrap();
    assert_eq!(
        checked.scope(),
        "partial_native_inventory_direct_incidence_and_resolved_hierarchy"
    );
    if rack_source {
        fabric
            .device_rack_placements
            .get_mut("rack/left")
            .unwrap()
            .start_u = 2;
        assert!(
            check_direct_inventory(
                NativeInventoryInputs {
                    root: &root,
                    manifest: &manifest,
                    specifications: &specifications,
                    constraints: &constraints,
                    observed_bindings: &bindings,
                    observed_cables: &cables,
                    observed_order: &orders,
                },
                &fabric
            )
            .is_err(),
            "forged rack start escaped the captured authored placement"
        );
        return;
    }
    if let Some(mutation) = specification_forgery {
        let captured = capture.as_ref().unwrap();
        // Validate the same exact path/digest closure before the semantic forgery.
        captured.scripts(&root, &manifest).unwrap();
        let captured_checked = check_captured_direct_inventory(
            NativeInventoryInputs {
                root: &root,
                manifest: &manifest,
                specifications: &specifications,
                constraints: &constraints,
                observed_bindings: &bindings,
                observed_cables: &cables,
                observed_order: &orders,
            },
            captured,
            &fabric,
        )
        .unwrap();
        assert_eq!(
            captured_checked.scope(),
            "partial_captured_registry_direct_inventory_and_resolved_hierarchy"
        );
        let mut forged_specifications = specifications.clone();
        let server = forged_specifications.get_mut("example.server.v1").unwrap();
        let mut document = serde_json::to_value(&*server).unwrap();
        match mutation {
            "height" => document["facts"]["rack_units"]["value"] = serde_json::json!({"literal":9}),
            "mode" => {
                document["modes"]
                    .as_array_mut()
                    .unwrap()
                    .push(serde_json::json!({
                        "id":"unauthored400", "protocol":"ethernet",
                        "rate_bps":{"literal":400000000000_u64}, "lanes":{"literal":4}
                    }));
                document["terminals"][0]["modes"]
                    .as_array_mut()
                    .unwrap()
                    .push("unauthored400".into());
            }
            _ => unreachable!(),
        }
        *server = serde_json::from_value(document).unwrap();
        server.validate().unwrap();
        let mut forged_bindings = bindings.clone();
        let mut forged_fabric = fabric.clone();
        for compute in &mut forged_fabric.computes {
            let bound = forged_bindings.get_mut(&compute.path).unwrap();
            bound.specification = server.clone();
            if mutation == "height" {
                compute.height_u = Some(9);
                bound.facts.get_mut("rack_units").unwrap().value = Some(9);
            } else {
                bound.modes.insert(
                    "unauthored400".into(),
                    serde_json::from_value(serde_json::json!({
                        "protocol":"ethernet", "rate_bps":400000000000_u64,"lanes":4
                    }))
                    .unwrap(),
                );
            }
        }
        let forged_inputs = || NativeInventoryInputs {
            root: &root,
            manifest: &manifest,
            specifications: &forged_specifications,
            constraints: &constraints,
            observed_bindings: &forged_bindings,
            observed_cables: &cables,
            observed_order: &orders,
        };
        // The independently derived semantics remain valid for the supplied registry.
        check_direct_inventory(forged_inputs(), &forged_fabric).unwrap();
        assert!(check_captured_direct_inventory(forged_inputs(), captured, &forged_fabric).is_err(),
            "coherent {mutation} registry/output forgery escaped unchanged captured specification bytes");
        return;
    }
    if require_tcl_binding {
        let tool = fabric_verilog::tcl_tool::TclTool::pinned(
            std::path::Path::new(
                &std::env::var_os("COMPUTWIN_TEST_TCL_ROOT").expect("installed Tcl root required"),
            ),
            &std::env::var("COMPUTWIN_TEST_TCL_MANIFEST_SHA256")
                .expect("trusted artifact pin required"),
            &std::env::var("COMPUTWIN_TEST_TCL_EVALUATOR_SHA256")
                .expect("trusted evaluator pin required"),
        )
        .unwrap();
        let capture = capture.as_ref().unwrap();
        fabric_verilog::constraint_replay::replay_sibling_order(
            &root,
            &manifest,
            capture,
            &constraints,
            &tool,
        )
        .unwrap();
        assert_eq!(
            script,
            Some("set_property RT_SIBLING_ORDER 0 [get_cells right]\n")
        );
        let mut forged_constraints = constraints.clone();
        forged_constraints.obligations[0].value =
            fabric_design::constraints::ConstraintValue::Unsigned(1);
        let mut forged_orders = orders.clone();
        forged_orders.get_mut("right").unwrap().provenance =
            fabric_design::hierarchy::HierarchyOrderProvenance::Authored {
                obligation_id: forged_constraints.obligations[0].id(),
            };
        let mut forged_fabric = fabric.clone();
        for row in &mut forged_fabric.graph_hierarchy {
            row.sibling_order = 1 - row.sibling_order;
            row.traversal_order = 1 - row.traversal_order;
            forged_orders.get_mut(&row.path).unwrap().sibling_order = row.sibling_order;
        }
        // Every output and semantic clause agrees; captured Tcl still pins right at zero.
        fabric_model::MateScopeIndex::build(&forged_fabric).unwrap();
        // The inventory stage deliberately proves no source-language provenance.
        // Its coherent semantic positive remains valid; the replay layer rejects it.
        check_direct_inventory(
            NativeInventoryInputs {
                root: &root,
                manifest: &manifest,
                specifications: &specifications,
                constraints: &forged_constraints,
                observed_bindings: &bindings,
                observed_cables: &cables,
                observed_order: &forged_orders,
            },
            &forged_fabric,
        )
        .unwrap();
        assert!(
            fabric_verilog::constraint_replay::replay_sibling_order(
                &root,
                &manifest,
                capture,
                &forged_constraints,
                &tool,
            )
            .is_err(),
            "coherent obligation/output forgery escaped unchanged captured Tcl"
        );
    }
    let expected_hierarchy = BTreeMap::from([
        (
            "left".to_owned(),
            (
                "left".to_owned(),
                fabric_model::schema::NodeKind::Compute,
                None,
            ),
        ),
        (
            "right".to_owned(),
            (
                "right".to_owned(),
                fabric_model::schema::NodeKind::Compute,
                None,
            ),
        ),
    ]);
    let actual_hierarchy: BTreeMap<_, _> = fabric
        .graph_hierarchy
        .iter()
        .map(|row| {
            (
                row.path.clone(),
                (
                    row.local_id.clone(),
                    row.kind.clone(),
                    row.parent_path.clone(),
                ),
            )
        })
        .collect();
    assert_eq!(actual_hierarchy, expected_hierarchy);
    let mut wrong_parent = fabric.clone();
    let right = wrong_parent
        .graph_hierarchy
        .iter_mut()
        .find(|row| row.path == "right")
        .unwrap();
    right.parent_path = Some("left".into());
    right.sibling_order = 0;
    right.traversal_order = 1;
    let left = wrong_parent
        .graph_hierarchy
        .iter_mut()
        .find(|row| row.path == "left")
        .unwrap();
    left.sibling_order = 0;
    left.traversal_order = 0;
    fabric_model::MateScopeIndex::build(&wrong_parent).unwrap();
    assert!(check_direct_inventory(
        NativeInventoryInputs {
            root: &root,
            manifest: &manifest,
            specifications: &specifications,
            constraints: &constraints,
            observed_bindings: &bindings,
            observed_cables: &cables,
            observed_order: &orders,
        },
        &wrong_parent
    )
    .is_err());
    fabric.computes[0].height_u = Some(9);
    bindings
        .get_mut(&fabric.computes[0].path)
        .unwrap()
        .facts
        .get_mut("rack_units")
        .unwrap()
        .value = Some(9);
    fabric.validate_required_reachability_domains().unwrap();
    assert!(check_direct_inventory(
        NativeInventoryInputs {
            root: &root,
            manifest: &manifest,
            specifications: &specifications,
            constraints: &constraints,
            observed_bindings: &bindings,
            observed_cables: &cables,
            observed_order: &orders,
        },
        &fabric
    )
    .is_err());
}

#[test]
fn real_direct_design_checks_offline_and_rejects_coherent_output_forgery() {
    check_real_design(None, false, None);
}

#[test]
fn real_authored_order_pin_checks_offline_without_source_or_frontend() {
    check_real_design(
        Some("set_property RT_SIBLING_ORDER 0 [get_cells right]\n"),
        false,
        None,
    );
}

#[test]
fn real_fixed_physical_port_pin_checks_offline_without_source_or_frontend() {
    check_real_design(
        Some("set_property RT_PHYSICAL_PORT nic0 [get_pins left/uplink]\n"),
        false,
        None,
    );
}

#[test]
fn real_rack_unit_pin_checks_offline_without_source_or_frontend() {
    check_real_design(
        Some("set_property RT_RACK_U 1 [get_cells rack/left]\n"),
        false,
        None,
    );
}

#[test]
#[ignore = "requires installed Tcl artifact and trusted deployment pins; run explicitly in installed-toolchain gate"]
fn coherent_order_clause_and_output_forgery_must_fail_captured_tcl_binding() {
    check_real_design(
        Some("set_property RT_SIBLING_ORDER 0 [get_cells right]\n"),
        true,
        None,
    );
}

#[test]
fn coherent_height_registry_and_output_forgery_must_fail_captured_specification_binding() {
    check_real_design(None, false, Some("height"));
}
#[test]
fn coherent_mode_registry_and_binding_forgery_must_fail_captured_specification_binding() {
    check_real_design(None, false, Some("mode"));
}

#[test]
fn copper_direct_inventory_checks_offline_and_rejects_output_forgery() {
    check_real_design_medium(None, false, None, true);
}
