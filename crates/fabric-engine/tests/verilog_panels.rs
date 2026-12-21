#![cfg(feature = "verilog")]
use fabric_graph::EdgeSink;
use serde_json::{json, Value};

fn project(wiring: Value) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/panels");
    for file in ["design.v", "design.json", "devices.json"] {
        std::fs::copy(source.join(file), directory.path().join(file)).unwrap();
    }

    edit_specs(&directory, |specs| {
        specs["components"][2]["panel"]["wiring"] = wiring
    });
    directory
}

#[test]
fn placed_panels_reopen_with_exact_authored_patch_panel_hierarchy() {
    use fabric_engine::model_store::{physical, MODEL_FILE};
    use rusqlite::Connection;

    let directory = project(json!("straight_through"));
    replace_hdl(&directory, "rack rack();", "rack \\rack.with.dot ();");
    let manifest_path = directory.path().join("design.json");
    let mut manifest: Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    manifest["constraints"] = json!(["constraints.tcl"]);
    std::fs::write(manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    std::fs::write(directory.path().join("constraints.tcl"),
        "set_property RT_RACK_U 1 [get_cells rack%2Ewith%2Edot/panel_a]\nset_property RT_RACK_U 2 [get_cells rack%2Ewith%2Edot/panel_b]\n").unwrap();
    let compiled = compile(&directory).unwrap();
    let hierarchy_context = compiled.hierarchy_context();
    for (panel, start) in [("panel_a", 1), ("panel_b", 2)] {
        let path = format!("rack%2Ewith%2Edot/{panel}");
        let row = compiled
            .fabric
            .graph_hierarchy
            .iter()
            .find(|n| n.path == path)
            .unwrap();
        assert_eq!(row.kind, fabric_model::schema::NodeKind::PatchPanel);
        assert_eq!(row.parent_path.as_deref(), Some("rack%2Ewith%2Edot"));
        assert!(hierarchy_context
            .modeled_scopes
            .iter()
            .any(|scope| scope.path.canonical() == path));
        assert!(!hierarchy_context.hierarchy.contains_key(&path));
        let placement = &compiled.fabric.device_rack_placements[&path];
        assert_eq!(placement.rack_path, "rack%2Ewith%2Edot");
        assert_eq!((placement.start_u, placement.height_u), (start, 1));
    }
    drop(directory);
    let (_reopened, restored) = compiled.reopen().unwrap();
    assert_eq!(
        restored.fabric.device_rack_placements,
        compiled.fabric.device_rack_placements
    );
    let copy = compiled.clone_archive();
    {
        let db = Connection::open(copy.path().join(MODEL_FILE)).unwrap();
        db.execute(
            "UPDATE authored_clause SET value = '2' WHERE rule = 'RT_RACK_U' AND target LIKE '%panel_a'",
            [],
        )
        .unwrap();
    }
    assert!(physical::open_archive(copy.path()).is_err());
    crate::phys::reseal(copy.path());
    let (_seal, db) = physical::open_archive(copy.path()).unwrap();
    assert!(physical::load_for_graph(&db).is_err());

    let copy2 = compiled.clone_archive();
    {
        let db = Connection::open(copy2.path().join(MODEL_FILE)).unwrap();
        let changed = db.execute(
            "DELETE FROM physical_fact WHERE collection = 'graph_hierarchy' AND value LIKE '%panel_a%'",
            [],
        )
        .unwrap();
        assert!(changed > 0);
    }
    assert!(physical::open_archive(copy2.path()).is_err());
}

#[test]
fn passive_panel_chain_preserves_segments_and_exact_endpoints() {
    let directory = project(json!("straight_through"));
    let compiled = compile(&directory).unwrap();
    assert_eq!(compiled.fabric.panels.len(), 2);
    assert_eq!(compiled.fabric.computes.len(), 6);
    assert_eq!(compiled.fabric.connectors.len(), 18);
    assert_eq!(compiled.fabric.connections.len(), 3);
    for i in 0..3 {
        let left = format!("rack/pairs[{i}]/left/nic0");
        let right = format!("rack/pairs[{i}]/right/nic0");
        let connection = compiled
            .fabric
            .connections
            .iter()
            .find(|c| c.src_path == left || c.dst_path == left)
            .unwrap();
        assert!(connection.src_path == right || connection.dst_path == right);
        assert_eq!(connection.length_nm.unwrap().nm(), 3000000000);
        assert_eq!(connection.positions, 2);
        let actual: std::collections::BTreeSet<_> =
            connection.segment_cable_ids.iter().cloned().collect();
        let expected = ["patch_a", "trunk", "patch_b"]
            .map(|s| format!("rack/pairs[{i}]/{s}"))
            .into_iter()
            .collect();
        assert_eq!(actual, expected);
        for (cable, terminal, endpoint) in [
            ("patch_a", "a", left.clone()),
            ("patch_a", "b", format!("rack/panel_a/f{i}")),
            ("trunk", "a", format!("rack/panel_a/b{i}")),
            ("trunk", "b", format!("rack/panel_b/f{i}")),
            ("patch_b", "a", format!("rack/panel_b/b{i}")),
            ("patch_b", "b", right.clone()),
        ] {
            let id = format!("rack/pairs[{i}]/{cable}/{terminal}");
            let connector = compiled
                .fabric
                .connectors
                .iter()
                .find(|c| c.id.to_string() == id)
                .unwrap();
            assert_eq!(connector.bind_port.as_deref(), Some(endpoint.as_str()));
        }
    }
    let view =
        fabric_engine::materialization::materialize(&compiled.fabric, Default::default()).unwrap();
    assert_eq!(view.cables.len(), 9);
    let unmet = fabric_trust::validate_materialized(&compiled.fabric, &view);
    assert!(unmet.is_empty(), "{unmet:?}");
    assert!(view
        .panels
        .iter()
        .all(|p| p.position_3d.is_none() && p.geometry.is_none()));
    assert_eq!(
        view.panels[0].ports_front,
        vec!["rack/panel_a/f0", "rack/panel_a/f1", "rack/panel_a/f2"]
    );
    assert!(compiled
        .fabric
        .panels
        .iter()
        .all(|p| p.geometry.is_none() && p.position_3d.is_none()));
    assert_eq!(
        view.panels[0].port_indexing,
        fabric_model::materialized::PanelPortIndexing::Ordered
    );
}

#[test]
fn optional_spare_panel_positions_do_not_create_connectors_or_paths() {
    let directory = project(json!("straight_through"));
    replace_hdl(&directory, "i<3", "i<1");
    edit_specs(&directory, |specs| {
        for index in [2, 4] {
            for interface in specs["components"][index]["interfaces"]
                .as_object_mut()
                .unwrap()
                .values_mut()
            {
                interface["required"] = json!(false);
            }
        }
    });
    let compiled = compile(&directory).unwrap();
    assert_eq!(compiled.fabric.connectors.len(), 6);
    assert_eq!(compiled.fabric.connections.len(), 1);
    let view =
        fabric_engine::materialization::materialize(&compiled.fabric, Default::default()).unwrap();
    assert_eq!(view.cables.len(), 3);
    assert_eq!(view.panels[0].ports_front.len(), 3);
    assert_eq!(view.panels[0].ports_back.len(), 3);
    assert_eq!(view.connectors.len(), 6);
}

#[test]
fn mpo8_panels_preserve_all_authored_strands_without_fanout() {
    let directory = project(json!("straight_through"));
    edit_specs(&directory, |specs| {
        for component in specs["components"].as_array_mut().unwrap() {
            if let Some(terminals) = component.get_mut("terminals").and_then(Value::as_array_mut) {
                for terminal in terminals {
                    terminal["connector"] = json!("Mpo8");
                }
            }
            if let Some(modes) = component.get_mut("modes").and_then(Value::as_array_mut) {
                for mode in modes {
                    mode["rate_bps"] = json!({"literal":400000000000_u64});
                }
            }
        }
        specs["components"][1]["cable"]["positions"] = json!({"literal":8});
    });
    let compiled = compile(&directory).unwrap();
    assert!(compiled.fabric.connections.iter().all(|c| c.positions == 8));
    let view =
        fabric_engine::materialization::materialize(&compiled.fabric, Default::default()).unwrap();
    assert_eq!(view.strands.len(), 72);
    assert!(view.panels.iter().all(|p| p.connector_type == "Mpo8"));
    assert_eq!(
        fabric_engine::graph_lowering_cardinality(&compiled.fabric)
            .unwrap()
            .num_edges,
        24
    );
}

fn compile(directory: &tempfile::TempDir) -> anyhow::Result<crate::phys::PhysicalTestBuild> {
    crate::phys::build(&directory.path().join("design.v"))
}
fn edit_specs(directory: &tempfile::TempDir, edit: impl FnOnce(&mut Value)) {
    let path = directory.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    edit(&mut specs);
    std::fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
}
fn replace_hdl(directory: &tempfile::TempDir, from: &str, to: &str) {
    let path = directory.path().join("design.v");
    let source = std::fs::read_to_string(&path).unwrap();
    assert!(source.contains(from));
    std::fs::write(path, source.replace(from, to)).unwrap();
}

#[test]
fn reverse_and_shuffle_change_exact_connectivity() {
    for (wiring, mapping) in [
        (json!("reverse"), vec![2, 1, 0]),
        (json!({"type":"shuffle","mapping":[1,2,0]}), vec![1, 2, 0]),
    ] {
        let directory = project(wiring);
        let compiled = compile(&directory).unwrap();
        for (i, j) in mapping.iter().enumerate() {
            let left = format!("rack/pairs[{i}]/left/nic0");
            let right = format!("rack/pairs[{j}]/right/nic0");
            let path = compiled
                .fabric
                .connections
                .iter()
                .find(|c| c.src_path == left || c.dst_path == left)
                .unwrap();
            assert!(path.src_path == right || path.dst_path == right);
            assert!(path
                .segment_cable_ids
                .contains(&format!("rack/pairs[{j}]/trunk")));
            assert!(path
                .segment_cable_ids
                .contains(&format!("rack/pairs[{i}]/patch_a")));
        }
    }
}

#[test]
fn panel_schema_rejects_invalid_maps_and_unsupported_fanout() {
    let directory = project(json!("straight_through"));
    let original: Value =
        serde_json::from_slice(&std::fs::read(directory.path().join("devices.json")).unwrap())
            .unwrap();
    for (field, value, expected) in [
        (
            "wiring",
            json!({"type":"shuffle","mapping":[0,0,2]}),
            "bijection",
        ),
        (
            "wiring",
            json!({"type":"shuffle","mapping":[0,1,3]}),
            "bijection",
        ),
        (
            "wiring",
            json!({"type":"shuffle","mapping":[0,1]}),
            "bijection",
        ),
        ("front", json!(["f0", "f0", "f2"]), "exactly once"),
        ("front", json!(["f0", "missing", "f2"]), "exactly once"),
        ("back", json!(["b0", "b1"]), "breakout is unsupported"),
        (
            "wiring",
            json!({"type":"breakout","ratio":"1:2"}),
            "PanelWiring",
        ),
        ("strand_continuity", json!("reverse"), "unknown variant"),
    ] {
        let mut bad = original.clone();
        bad["components"][2]["panel"][field] = value;
        let error =
            fabric_verilog::specification::SpecificationRegistry::from_json(&bad.to_string())
                .unwrap_err();
        assert!(error.to_string().contains(expected), "{field}: {error}");
    }
}

#[test]
fn passive_paths_reject_dangling_faces_branches_and_closed_loops() {
    let dangling = project(json!("straight_through"));
    replace_hdl(
        &dangling,
        "fiber patch_b(.a(bb[i]),.b(right_ports[i]));",
        "",
    );
    let error = compile(&dangling).err().unwrap();
    let error = format!("{error:#}");
    assert!(
        error.contains("dangling passive cable path")
            || error.contains("required physical endpoint rack/pairs[0]/right/nic0 is unconnected"),
        "{error}"
    );
    let branch = project(json!("straight_through"));
    replace_hdl(
        &branch,
        "fiber patch_a(.a(left_ports[i]),.b(af[i]));",
        "fiber patch_a(.a(left_ports[i]),.b(af[i])); fiber extra(.a(left_ports[i]),.b(af[i]));",
    );
    let error = format!("{:#}", compile(&branch).err().unwrap());
    assert!(error.contains("exactly one physical endpoint"), "{error}");
    let ring = project(json!("straight_through"));
    replace_hdl(
        &ring,
        "server left(.uplink(left_ports[i])); server right(.uplink(right_ports[i]));",
        "",
    );
    replace_hdl(&ring, "fiber patch_b(.a(bb[i]),.b(right_ports[i]));", "");
    replace_hdl(
        &ring,
        "fiber patch_a(.a(left_ports[i]),.b(af[i]));",
        "fiber patch_a(.a(bb[i]),.b(af[i]));",
    );
    let error = format!("{:#}", compile(&ring).err().unwrap());
    assert!(error.contains("closed passive cable loop"), "{error}");
}

fn two_mode_project() -> tempfile::TempDir {
    let directory = project(json!("straight_through"));
    edit_specs(&directory, |specs| {
        for component in specs["components"].as_array_mut().unwrap() {
            if !component["modes"].is_array() {
                continue;
            }
            let mut faster = component["modes"][0].clone();
            faster["id"] = json!("eth200");
            faster["rate_bps"] = json!({"literal":200000000000_u64});
            component["modes"].as_array_mut().unwrap().push(faster);
            for terminal in component["terminals"].as_array_mut().unwrap() {
                terminal["modes"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!("eth200"));
            }
        }
    });
    let path = directory.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    manifest["constraints"] = json!(["modes.tcl"]);
    std::fs::write(path, manifest.to_string()).unwrap();
    directory
}

#[test]
fn configured_modes_must_match_across_all_passive_segments() {
    let directory = two_mode_project();
    let script = "set_property RT_REQUIRE_MODE eth200 [get_nets {rack/left_ports[0]}]\n";
    std::fs::write(directory.path().join("modes.tcl"), script).unwrap();
    let coupled =
        compile(&directory).expect("one hard segment mode must select a feasible whole-path mode");
    let coupled_configs = coupled.link_configurations();
    for segment in ["patch_a", "trunk", "patch_b"] {
        assert_eq!(
            coupled_configs[&format!("rack/pairs[0]/{segment}")].rate_bps,
            Some(200000000000)
        );
        assert_eq!(
            coupled_configs[&format!("rack/pairs[1]/{segment}")].rate_bps,
            Some(100000000000)
        );
    }
    std::fs::write(directory.path().join("modes.tcl"),format!("{script}set_property RT_REQUIRE_MODE eth200 [get_nets {{rack/ab[0]}}]\nset_property RT_REQUIRE_MODE eth200 [get_nets {{rack/right_ports[0]}}]\n")).unwrap();
    let compiled = compile(&directory).unwrap();
    let configs = compiled.link_configurations();
    for segment in ["patch_a", "trunk", "patch_b"] {
        assert_eq!(
            configs[&format!("rack/pairs[0]/{segment}")].rate_bps,
            Some(200000000000)
        );
    }
}

#[test]
fn minimum_rate_on_one_segment_constrains_the_complete_passive_path() {
    let directory = two_mode_project();
    std::fs::write(
        directory.path().join("modes.tcl"),
        "set_property RT_MIN_RATE_BPS 150000000000 [get_nets {rack/left_ports[0]}]\n",
    )
    .unwrap();
    let compiled = compile(&directory).unwrap();
    let configs = compiled.link_configurations();
    for segment in ["patch_a", "trunk", "patch_b"] {
        assert_eq!(
            configs[&format!("rack/pairs[0]/{segment}")].rate_bps,
            Some(200000000000)
        );
    }
    compiled.assert_round_trip();
    std::fs::write(
        directory.path().join("modes.tcl"),
        "set_property RT_MIN_RATE_BPS 200000000001 [get_nets {rack/left_ports[0]}]\n",
    )
    .unwrap();
    let error = compile(&directory).err().unwrap();
    assert!(
        format!("{error:#}").contains("RT_MIN_RATE_BPS"),
        "{error:#}"
    );
}

#[test]
fn coupled_modes_match_independent_exhaustive_hard_and_preference_oracle() {
    let nets = ["rack/left_ports[0]", "rack/ab[0]", "rack/right_ports[0]"];
    let segments = ["patch_a", "trunk", "patch_b"];
    let cases = [
        ([None, None, None], vec![(1, 1), (0, 0), (2, 0)]),
        ([Some(0), None, None], vec![(1, 1), (2, 1)]),
        ([None, Some(1), None], vec![(0, 0)]),
        ([Some(1), Some(0), None], vec![(2, 1)]),
    ];
    for (hard, mut preferences) in cases {
        preferences.sort_by_key(|&(segment, _)| nets[segment]);
        // Enumerate all eight assignments independently of production tuple intersection.
        let mut oracle = Vec::new();
        for bits in 0..8 {
            let modes = [bits & 1, (bits >> 1) & 1, (bits >> 2) & 1];
            if modes.windows(2).any(|pair| pair[0] != pair[1])
                || hard
                    .iter()
                    .enumerate()
                    .any(|(i, bound)| bound.is_some_and(|bound| modes[i] != bound))
            {
                continue;
            }
            let ranks: Vec<_> = preferences
                .iter()
                .map(|&(i, preferred)| usize::from(modes[i] != preferred))
                .collect();
            oracle.push((ranks, modes));
        }
        oracle.sort();
        let directory = two_mode_project();
        let manifest_path = directory.path().join("design.json");
        let mut manifest: Value =
            serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
        manifest["objectives"] = json!(["RT_PREFERRED_MODE"]);
        std::fs::write(&manifest_path, manifest.to_string()).unwrap();
        let mut clauses = Vec::new();
        for (i, bound) in hard.into_iter().enumerate() {
            if let Some(mode) = bound {
                clauses.push(format!(
                    "set_property RT_REQUIRE_MODE eth{} [get_nets {{{}}}]",
                    if mode == 0 { 100 } else { 200 },
                    nets[i]
                ));
            }
        }
        for &(i, preferred) in &preferences {
            let order = if preferred == 0 {
                "eth100 eth200"
            } else {
                "eth200 eth100"
            };
            clauses.push(format!(
                "set_property RT_PREFERRED_MODE {{{order}}} [get_nets {{{}}}]",
                nets[i]
            ));
        }
        for reverse in [false, true] {
            if reverse {
                clauses.reverse();
            }
            std::fs::write(directory.path().join("modes.tcl"), clauses.join("\n")).unwrap();
            let result = compile(&directory);
            if let Some((_, modes)) = oracle.first() {
                let compiled = result.unwrap();
                let configs = compiled.link_configurations();
                for (i, segment) in segments.iter().enumerate() {
                    assert_eq!(
                        configs[&format!("rack/pairs[0]/{segment}")].rate_bps,
                        Some(if modes[i] == 0 {
                            100000000000
                        } else {
                            200000000000
                        })
                    );
                }
            } else {
                let error = format!("{:#}", result.err().unwrap());
                assert!(
                    error.contains("no common configured physical mode"),
                    "{error}"
                );
                assert!(
                    error.contains("modes.tcl")
                        && error.contains(nets[0])
                        && error.contains(nets[1]),
                    "{error}"
                );
            }
        }
    }
}

#[test]
fn passive_mode_tuple_selection_preserves_cable_local_mode_ids() {
    let directory = two_mode_project();
    edit_specs(&directory, |specs| {
        let mut trunk = specs["components"][1].clone();
        trunk["id"] = json!("fixture.trunk.v1");
        for mode in trunk["modes"].as_array_mut().unwrap() {
            mode["id"] = json!(format!("trunk_{}", mode["id"].as_str().unwrap()));
        }
        for terminal in trunk["terminals"].as_array_mut().unwrap() {
            terminal["modes"] = json!(["trunk_eth100", "trunk_eth200"]);
        }
        specs["components"].as_array_mut().unwrap().push(trunk);
    });
    replace_hdl(&directory, "fiber trunk(", "fiber_trunk trunk(");
    let hdl_path = directory.path().join("design.v");
    let hdl = std::fs::read_to_string(&hdl_path).unwrap();
    std::fs::write(hdl_path, format!("(* blackbox, rt_spec=\"fixture.trunk.v1\" *) module fiber_trunk(inout wire a,b); endmodule\n{hdl}")).unwrap();
    std::fs::write(
        directory.path().join("modes.tcl"),
        "set_property RT_REQUIRE_MODE eth200 [get_nets {rack/left_ports[0]}]\n",
    )
    .unwrap();
    let compiled = compile(&directory).unwrap();
    let configs = compiled.link_configurations();
    assert_eq!(configs["rack/pairs[0]/trunk"].mode, "trunk_eth200");
    assert_eq!(configs["rack/pairs[0]/patch_b"].mode, "eth200");
}

#[test]
fn every_physical_segment_is_a_native_graph_failure_domain() {
    let directory = project(json!("straight_through"));
    let compiled = compile(&directory).unwrap();
    let output = tempfile::tempdir().unwrap();
    let fabric = &compiled.fabric;
    let n = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    assert_eq!((n.num_vertices, n.num_edges), (6, 6));
    let mut builder = fabric_graph::GraphBuilder::new_with_exact_lowering_capacity(
        output.path(),
        fabric_graph::TopologyMetadata {
            name: "panels".into(),
            num_vertices: n.num_vertices,
            estimated_edges: n.num_edges,
        },
        n.num_cables,
    )
    .unwrap();
    fabric_engine::lower_fabric_to_graph(
        fabric,
        fabric_graph::ReachabilityScopeContract::Global,
        &mut builder,
    )
    .unwrap();
    builder.finish().unwrap();
    let graph = fabric_graph::FabricGraph::open(output.path()).unwrap();
    let vertex = |i, side| {
        graph
            .vertex_by_id(fabric_graph::VertexId::from_path(&format!(
                "rack/pairs[{i}]/{side}/nic0"
            )))
            .unwrap()
            .index()
    };
    for i in 0..3 {
        assert!(
            fabric_analysis::reachability::bfs_reachable(&graph, vertex(i, "left"))
                .is_reachable(vertex(i, "right"))
        );
        for segment in ["patch_a", "trunk", "patch_b"] {
            let failure = graph
                .fail_cable_by_name(&format!("rack/pairs[{i}]/{segment}"))
                .unwrap();
            assert_eq!(failure.edges.len(), 2);
            assert!(!fabric_analysis::reachability::bfs_reachable_excluding(
                &graph,
                vertex(i, "left"),
                &failure
            )
            .is_reachable(vertex(i, "right")));
            let other = (i + 1) % 3;
            assert!(fabric_analysis::reachability::bfs_reachable_excluding(
                &graph,
                vertex(other, "left"),
                &failure
            )
            .is_reachable(vertex(other, "right")));
        }
    }
}

#[test]
fn authored_panel_ports_and_unknown_dimensions_survive_admission() {
    let directory = project(json!("straight_through"));
    let compiled = compile(&directory).unwrap();
    let mut fabric = compiled.fabric;
    for bad in [Some(vec![]), None, Some(vec!["same".into(); 3])] {
        fabric.panels[0].front_ports = bad;
        assert!(fabric_engine::materialization::materialize_base_only(&fabric).is_err());
    }
    let compiled = compile(&directory).unwrap();
    let view =
        fabric_engine::materialization::materialize(&compiled.fabric, Default::default()).unwrap();
    for mutation in 0..4 {
        let mut bad = view.clone();
        match mutation {
            0 => bad.panels[0].ports_front.clear(),
            1 => bad.panels[0].ports_front[0] = "".into(),
            2 => bad.panels[0].ports_front[0] = bad.panels[0].ports_back[0].clone(),
            _ => bad.panels[0].ports_front[0] = bad.devices[0].ports[0].path.clone(),
        }
        assert!(fabric_model::materialized::validate_materialized_identities(&bad).is_err());
    }
    edit_specs(&directory, |s| s["components"][2]["facts"] = json!({}));
    let unknown = compile(&directory).unwrap();
    assert_eq!(unknown.fabric.panels[0].height_u, None);
    let error = fabric_engine::materialization::materialize_base_only(&unknown.fabric).unwrap_err();
    assert!(error.to_string().contains("explicit positive height_u"));
}

#[test]
fn partial_panel_row_layout_preserves_only_authored_facts() {
    use fabric_engine::model_store::{physical, MODEL_FILE};
    use rusqlite::Connection;

    let directory = project(json!("straight_through"));
    edit_specs(&directory, |specs| {
        specs["components"][2]["panel"]["row_layout"] =
            json!({"positions_per_row": 3, "row_height_u": 1});
    });
    let compiled = compile(&directory)
        .expect("partial panel row layout must compile without invented full geometry");
    let expected = json!({"positions_per_row": 3, "row_height_u": 1});
    let panel = &compiled.fabric.panels[0];
    assert_eq!(serde_json::to_value(panel).unwrap()["row_layout"], expected);
    assert!(panel.geometry.is_none());
    let view =
        fabric_engine::materialization::materialize(&compiled.fabric, Default::default()).unwrap();
    assert_eq!(
        serde_json::to_value(&view.panels[0]).unwrap()["row_layout"],
        expected
    );
    assert!(fabric_trust::validate_materialized(&compiled.fabric, &view).is_empty());
    let mut tampered = serde_json::to_value(&view).unwrap();
    tampered["panels"][0]["row_layout"]["positions_per_row"] = json!(4);
    let tampered = serde_json::from_value(tampered).unwrap();
    assert!(!fabric_trust::validate_materialized(&compiled.fabric, &tampered).is_empty());
    let (_reopened, restored) = compiled.reopen().unwrap();
    assert_eq!(
        serde_json::to_value(&restored.fabric.panels[0]).unwrap()["row_layout"],
        expected
    );
    let copy = compiled.clone_archive();
    {
        let db = Connection::open(copy.path().join(MODEL_FILE)).unwrap();
        let mut forged = compiled.component_specifications["fixture.panel.v1"].clone();
        forged["panel"]["row_layout"]["positions_per_row"] = json!(4);
        db.execute(
            "UPDATE component_specification SET value = ?1 WHERE id = 'fixture.panel.v1'",
            [forged.to_string()],
        )
        .unwrap();
    }
    crate::phys::reseal(copy.path());
    let (_seal, db) = physical::open_archive(copy.path()).unwrap();
    assert!(physical::load_primary(&db).is_err());

    for (columns, height) in [(0, 1), (3, 0), (1, 1)] {
        edit_specs(&directory, |specs| {
            specs["components"][2]["panel"]["row_layout"] =
                json!({"positions_per_row": columns, "row_height_u": height});
        });
        assert!(compile(&directory).is_err());
    }
}

#[test]
fn aggregate_bandwidth_counts_passive_routes_once_and_selects_all_segments() {
    use fabric_engine::model_store::{physical, MODEL_FILE};
    use rusqlite::Connection;

    let directory = two_mode_project();
    std::fs::write(directory.path().join("modes.tcl"),r#"
set_property RT_BANDWIDTH_DOWNLINKS [concat [get_pins {rack/pairs[0]/left/uplink}] [get_pins {rack/pairs[1]/left/uplink}]] [get_cells rack]
set_property RT_BANDWIDTH_UPLINKS [get_pins {rack/pairs[2]/left/uplink}] [get_cells rack]
set_property RT_MAX_OVERSUBSCRIPTION {1 1} [get_cells rack]
"#).unwrap();
    let compiled = compile(&directory).unwrap();
    let configs = compiled.link_configurations();
    for i in 0..3 {
        for segment in ["patch_a", "trunk", "patch_b"] {
            assert_eq!(
                configs[&format!("rack/pairs[{i}]/{segment}")].rate_bps,
                Some(if i == 2 { 200000000000 } else { 100000000000 })
            );
        }
    }
    drop(directory);
    compiled.assert_round_trip();

    let copy = compiled.clone_archive();
    {
        let db = Connection::open(copy.path().join(MODEL_FILE)).unwrap();
        let mut wrong_panel = compiled.component_specifications["fixture.panel.v1"].clone();
        for terminal in wrong_panel["terminals"].as_array_mut().unwrap() {
            terminal["modes"]
                .as_array_mut()
                .unwrap()
                .retain(|mode| mode != "eth200");
        }
        db.execute(
            "UPDATE component_specification SET value = ?1 WHERE id = 'fixture.panel.v1'",
            [wrong_panel.to_string()],
        )
        .unwrap();
    }
    crate::phys::reseal(copy.path());
    let (_seal, db) = physical::open_archive(copy.path()).unwrap();
    assert!(physical::load_primary(&db).is_err());

    let copy2 = compiled.clone_archive();
    {
        let db = Connection::open(copy2.path().join(MODEL_FILE)).unwrap();
        db.execute(
            "UPDATE definition_assessment SET result = replace(result, 'eth200', 'eth100') WHERE name = 'cable_mode_choices'",
            [],
        )
        .unwrap();
    }
    assert!(physical::open_archive(copy2.path()).is_err());
}

#[test]
fn aggregate_eliminates_impossible_unknown_passive_modes_before_missing_fact_verdict() {
    for lanes in [2, 1] {
        let directory = two_mode_project();
        edit_specs(&directory, |specs| {
            let original = specs["components"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["id"] == "example.fiber.v1")
                .unwrap()
                .clone();
            let mut special = original.clone();
            special["id"] = json!("test.unknown-patch.v1");
            specs["components"].as_array_mut().unwrap().push(special);
            for component in specs["components"].as_array_mut().unwrap() {
                // Only the first patch cable has this alternative; its actual
                // server/panel endpoints support it. Other cables stay lane1.
                if component["id"] == "example.fiber.v1" || !component["modes"].is_array() {
                    continue;
                }
                component["modes"].as_array_mut().unwrap().push(json!({"id":"unknown","protocol":"ethernet","rate_bps":null,"lanes":{"literal":lanes}}));
                for terminal in component["terminals"].as_array_mut().unwrap() {
                    terminal["modes"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!("unknown"));
                }
            }
        });
        replace_hdl(&directory,"module design;","(* blackbox, rt_spec=\"test.unknown-patch.v1\" *) module unknown_patch(inout wire a,b); endmodule\nmodule design;");
        replace_hdl(&directory, "fiber patch_a(", "unknown_patch patch_a(");
        std::fs::write(directory.path().join("modes.tcl"),r#"
set_property RT_BANDWIDTH_DOWNLINKS [concat [get_pins {rack/pairs[0]/left/uplink}] [get_pins {rack/pairs[1]/left/uplink}]] [get_cells rack]
set_property RT_BANDWIDTH_UPLINKS [get_pins {rack/pairs[2]/left/uplink}] [get_cells rack]
set_property RT_MAX_OVERSUBSCRIPTION {1 1} [get_cells rack]
"#).unwrap();
        let result = compile(&directory);
        if lanes == 2 {
            let compiled=result.expect("unknown lane2 alternative is impossible across lane1-only trunk, so known common tuples remain selectable");
            assert_eq!(
                compiled.link_configurations()["rack/pairs[2]/trunk"].rate_bps,
                Some(200000000000)
            );
        } else {
            let error = result.err().unwrap();
            let failure = error
                .downcast_ref::<fabric_verilog::constraint_diagnostics::ConstraintFailure>()
                .or_else(|| {
                    error
                        .downcast_ref::<fabric_engine::verilog_constraints::ConstraintRejection>()
                        .map(|r| &r.0)
                })
                .or_else(|| {
                    error
                        .downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>()
                        .and_then(|rf| {
                            if let fabric_engine::verilog_resolution::ResolutionFailure::Infeasible(
                                cands,
                            ) = rf
                            {
                                cands.first().and_then(|c| c.constraint_failure.as_ref())
                            } else {
                                None
                            }
                        })
                })
                .expect("potentially compatible unknown must remain incomplete");
            assert_eq!(
                failure.class,
                fabric_verilog::constraint_diagnostics::ConstraintFailureClass::IncompleteFacts
            );
        }
    }
}

#[test]
fn transparent_panel_preserves_unknown_rating_with_configured_aggregate_routes() {
    let directory = project(json!("straight_through"));
    edit_specs(&directory, |specs| {
        for panel in specs["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .filter(|s| s["kind"] == "panel")
        {
            panel["panel"]["signal_model"] = json!("transparent");
            for mode in panel["modes"].as_array_mut().unwrap() {
                mode.as_object_mut().unwrap().remove("rate_bps");
            }
        }
    });
    // The rack is a transparent container: the unrated panel is exposed without inventing a rate.
    replace_hdl(
        &directory,
        "module rack;",
        "module rack(inout wire [2:0] front);",
    );
    replace_hdl(
        &directory,
        "wire [2:0] left_ports,right_ports,af,ab,bf,bb;",
        "wire [2:0] left_ports,right_ports,af,ab,bf,bb;\nassign front=af;",
    );
    replace_hdl(
        &directory,
        "module design; rack rack();",
        "module design; wire [2:0] front; rack rack(.front(front));",
    );
    let manifest_path = directory.path().join("design.json");
    let mut manifest: Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    manifest["constraints"] = json!(["modes.tcl"]);
    std::fs::write(manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    std::fs::write(directory.path().join("modes.tcl"), r#"
set_property RT_BANDWIDTH_DOWNLINKS [concat [get_pins {rack/pairs[0]/left/uplink}] [get_pins {rack/pairs[1]/left/uplink}]] [get_cells rack]
set_property RT_BANDWIDTH_UPLINKS [get_pins {rack/pairs[2]/left/uplink}] [get_cells rack]
set_property RT_MAX_OVERSUBSCRIPTION {2 1} [get_cells rack]
"#).unwrap();
    let compiled =
        compile(&directory).expect("explicit transparent continuity with unrated panels");
    assert_eq!(compiled.fabric.connections.len(), 3);
    let configs = compiled.link_configurations();
    assert_eq!(configs.len(), 9);
    for config in configs.values() {
        assert_eq!(config.rate_bps, Some(100_000_000_000));
    }
    for name in ["rack/panel_a", "rack/panel_b"] {
        assert!(compiled.components[name]
            .modes
            .values()
            .all(|m| m.rate_bps.is_none()));
    }
    edit_specs(&directory, |specs| {
        specs["components"][0]["modes"][0]["rate_bps"] = json!({"literal":50_000_000_000u64});
    });
    let error = compile(&directory)
        .err()
        .expect("known endpoint limit must constrain the transparent path");
    assert!(
        format!("{error:#}").contains("no compatible physical protocol mode"),
        "{error:#}"
    );
    drop(directory);
    let (_reopened, restored_flat) = compiled.reopen().unwrap();
    let bound_panel = fabric_engine::verilog_persistence::bound_from_tables(
        &restored_flat.component_specifications,
        &restored_flat.component_bindings,
        &restored_flat.components["rack/panel_a"],
    )
    .unwrap();
    assert!(bound_panel.modes.values().all(|m| m.rate_bps.is_none()));

    let copy = compiled.clone_archive();
    {
        let db =
            rusqlite::Connection::open(copy.path().join(fabric_engine::model_store::MODEL_FILE))
                .unwrap();
        let mut spec = compiled.component_specifications["fixture.panel.v1"].clone();
        spec["panel"]["signal_model"] = json!("qualified");
        db.execute(
            "UPDATE component_specification SET value = ?1 WHERE id = 'fixture.panel.v1'",
            [spec.to_string()],
        )
        .unwrap();
    }
    crate::phys::reseal(copy.path());
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(copy.path()).unwrap();
    assert!(fabric_engine::model_store::physical::load_primary(&db).is_err());
}

#[test]
fn transparent_panel_rejects_contradictions_and_preserves_active_unknowns() {
    for mutation in 0..8 {
        let directory = project(json!("straight_through"));
        edit_specs(&directory, |specs| {
            for panel in specs["components"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .filter(|s| s["kind"] == "panel")
            {
                panel["panel"]["signal_model"] = json!("transparent");
                panel["modes"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("rate_bps");
            }
            let panel = &mut specs["components"][2];
            match mutation {
                0 => {
                    panel["panel"]
                        .as_object_mut()
                        .unwrap()
                        .remove("signal_model");
                }
                1 => panel["modes"][0]["rate_bps"] = json!({"literal": 50_000_000_000u64}),
                2 => panel["modes"][0]["protocol"] = json!("infiniband"),
                3 => panel["modes"][0]["lanes"] = json!({"literal": 2}),
                4 => {
                    panel["modes"][0]["rate_bps"] = json!({"literal": 100_000_000_000u64});
                    panel["modes"][0]["lanes"] = json!({"literal": 2});
                    let mut other = panel["modes"][0].clone();
                    other["id"] = json!("eth200");
                    other["rate_bps"] = json!({"literal": 200_000_000_000u64});
                    other["lanes"] = json!({"literal": 1});
                    panel["modes"].as_array_mut().unwrap().push(other);
                    for terminal in panel["terminals"].as_array_mut().unwrap() {
                        terminal["modes"]
                            .as_array_mut()
                            .unwrap()
                            .push(json!("eth200"));
                    }
                }
                5 => {
                    specs["components"][0]["modes"][0]
                        .as_object_mut()
                        .unwrap()
                        .remove("rate_bps");
                }
                6 => {
                    specs["components"][1]["modes"][0]
                        .as_object_mut()
                        .unwrap()
                        .remove("rate_bps");
                }
                7 => {
                    for index in [0, 1] {
                        specs["components"][index]["modes"][0]
                            .as_object_mut()
                            .unwrap()
                            .remove("lanes");
                    }
                }
                _ => unreachable!(),
            }
        });
        let error = compile(&directory)
            .err()
            .expect("unsupported tuple cannot be supplied by transparency");
        assert!(
            format!("{error:#}").contains("no compatible physical protocol mode"),
            "mutation {mutation}: {error:#}"
        );
    }
}

// RT-ARCH-107: one configured 800G optic with ordered faces Mpo8 + 4 x LcDuplex.
// Every width comes from the checked connector catalog; nothing here is a vendor fact.
const HETEROGENEOUS_HDL: &str = r#"
(* blackbox, rt_spec="het.computer.v1" *) module het_computer(inout wire [7:0] p); endmodule
(* blackbox, rt_spec="het.panel.v1" *) module het_panel(inout wire [7:0] front,back); endmodule
(* blackbox, rt_spec="het.mpo8_patch.v1" *) module het_mpo8_patch(inout wire [3:0] a,b); endmodule
(* blackbox, rt_spec="het.lc_patch.v1" *) module het_lc_patch(inout wire a,b); endmodule
(* blackbox, rt_spec="het.fiber.v1" *) module het_fiber(inout wire a,b); endmodule
(* blackbox, rt_spec="het.server.v1" *) module het_server(inout wire [7:0] p); endmodule
(* rt_spec="het.compute_rack.v1" *) module het_compute_rack(inout wire [7:0] p);
    wire [7:0] lanes,front;
    het_computer node0(.p(lanes));
    het_panel panel(.front(front),.back(p));
    het_mpo8_patch mpo(.a(lanes[3:0]),.b(front[3:0]));
    genvar i;
    generate for(i=4;i<8;i=i+1) begin: lc
        het_lc_patch cable(.a(lanes[i]),.b(front[i]));
    end endgenerate
endmodule
(* rt_spec="het.network_rack.v1" *) module het_network_rack(inout wire [7:0] p);
    het_server leaf(.p(p));
endmodule
module design;
    wire [7:0] c,s;
    het_compute_rack compute(.p(c));
    het_network_rack network(.p(s));
    genvar i;
    generate for(i=0;i<8;i=i+1) begin: trunks
        het_fiber trunk(.a(c[i]),.b(s[i]));
    end endgenerate
endmodule
"#;

fn heterogeneous_specs() -> Value {
    let source = json!({"title":"Configured heterogeneous lane fixture; no vendor facts","reference":"RT-ARCH-107","revision":"1"});
    let ethernet = json!([{"id":"ethernet","protocol":"ethernet","rate_bps":{"literal":100000000000_u64},"lanes":{"literal":1}}]);
    let unit = json!({"rack_units":{"value":{"literal":1},"unit":"rack_units"}});
    // Optic lanes: nic0-3 share the Mpo8 face; nic4-7 are one LcDuplex face each.
    let optic_connector = |i: usize| if i < 4 { "Mpo8" } else { "LcDuplex" };
    let optic_group = |i: usize| {
        if i < 4 {
            "face0".to_owned()
        } else {
            format!("face{}", i - 3)
        }
    };
    let nics: Vec<String> = (0..8).map(|i| format!("nic{i}")).collect();
    let computer = json!({
        "id":"het.computer.v1","revision":"1","kind":"computer","source":source,
        "interfaces":{"p":{"direction":"inout","granularity":"lane","binding":{"kind":"fixed","terminals":nics},"required":false}},
        "terminals":(0..8).map(|i| json!({"id":format!("nic{i}"),"modes":["ethernet"],"connector":optic_connector(i),"logical_index":i,"lane_group":optic_group(i)})).collect::<Vec<_>>(),
        "lane_groups":[{"id":"face0","terminals":["nic0","nic1","nic2","nic3"]},{"id":"face1","terminals":["nic4"]},{"id":"face2","terminals":["nic5"]},{"id":"face3","terminals":["nic6"]},{"id":"face4","terminals":["nic7"]}],
        "modes":ethernet,"facts":unit,
        "port_capacity_partitions":[{"id":"cage0","form_factor":"OSFP","capacity_bps":800000000000_u64,
            "slices":(0..8).map(|i| json!({"terminal":format!("nic{i}"),"capacity_bps":100000000000_u64})).collect::<Vec<_>>(),
            "lane_mapping_unknown":"Configured fixture does not supply electrical lane mapping"}],
        "transceivers":[{"id":"xcvr0","partition":"cage0","port_index":0,"port_label":"1"}]
    });
    let front: Vec<String> = [
        "f0_0", "f0_1", "f0_2", "f0_3", "f1_0", "f2_0", "f3_0", "f4_0",
    ]
    .map(String::from)
    .to_vec();
    let back: Vec<String> = (0..8).map(|i| format!("b{i}")).collect();
    let mut panel_terminals: Vec<Value> = front
        .iter()
        .enumerate()
        .map(|(i, id)| json!({"id":id,"modes":["ethernet"],"connector":optic_connector(i),"logical_index":i,"lane_group":&id[..2]}))
        .collect();
    panel_terminals.extend(back.iter().enumerate().map(|(i, id)| {
        json!({"id":id,"modes":["ethernet"],"connector":"LcDuplex","logical_index":8 + i})
    }));
    let panel = json!({
        "id":"het.panel.v1","revision":"1","kind":"panel","source":source,
        "interfaces":{"front":{"direction":"inout","granularity":"lane","binding":{"kind":"fixed","terminals":front},"required":false},
                      "back":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":back},"required":false}},
        "terminals":panel_terminals,
        "modes":[{"id":"ethernet","protocol":"ethernet"}],"facts":unit,
        "panel":{"front":front,"back":back,"wiring":"straight_through","strand_continuity":"identity","signal_model":"transparent"},
        "lane_groups":[{"id":"f0","terminals":["f0_0","f0_1","f0_2","f0_3"]},{"id":"f1","terminals":["f1_0"]},{"id":"f2","terminals":["f2_0"]},{"id":"f3","terminals":["f3_0"]},{"id":"f4","terminals":["f4_0"]}]
    });
    let lane_cable = |id: &str, connector: &str, lanes: usize, strands: u32| {
        let a: Vec<String> = (0..lanes).map(|i| format!("a{i}")).collect();
        let b: Vec<String> = (0..lanes).map(|i| format!("b{i}")).collect();
        let terminals: Vec<Value> = a
            .iter()
            .map(|t| json!({"id":t,"modes":["ethernet"],"connector":connector,"lane_group":"a"}))
            .chain(b.iter().map(
                |t| json!({"id":t,"modes":["ethernet"],"connector":connector,"lane_group":"b"}),
            ))
            .collect();
        json!({"id":id,"revision":"1","kind":"cable","source":source,
            "interfaces":{"a":{"direction":"inout","granularity":"lane","binding":{"kind":"fixed","terminals":a},"required":true},
                          "b":{"direction":"inout","granularity":"lane","binding":{"kind":"fixed","terminals":b},"required":true}},
            "terminals":terminals,"lane_groups":[{"id":"a","terminals":a},{"id":"b","terminals":b}],
            "modes":ethernet,"facts":{"length":{"value":{"literal":1000},"unit":"millimeters"}},
            "cable":{"medium":"fiber","positions":{"literal":strands}}})
    };
    let fiber = json!({"id":"het.fiber.v1","revision":"1","kind":"cable","source":source,
        "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]},"required":true},
                      "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]},"required":true}},
        "terminals":[{"id":"a","modes":["ethernet"],"connector":"LcDuplex"},{"id":"b","modes":["ethernet"],"connector":"LcDuplex"}],
        "modes":ethernet,"cable":{"medium":"fiber","positions":{"literal":2}},
        "facts":{"length":{"value":{"literal":3000},"unit":"millimeters"}}});
    let ports: Vec<String> = (0..8).map(|i| format!("p{i}")).collect();
    let server = json!({"id":"het.server.v1","revision":"1","kind":"computer","source":source,
        "interfaces":{"p":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":ports},"required":true}},
        "terminals":ports.iter().enumerate().map(|(i, id)| json!({"id":id,"logical_index":i,"modes":["ethernet"],"connector":"LcDuplex"})).collect::<Vec<_>>(),
        "modes":ethernet,"facts":unit});
    // A rack declares no terminals: its boundary is derived from the design's wiring.
    let rack = |id: &str| {
        json!({"id":id,"revision":"1","kind":"rack","source":source,
            "facts":{"rack_units":{"value":{"literal":42},"unit":"rack_units"}},
            "modes":ethernet})
    };
    json!({"format":"computwin.specifications.v1","components":[
        computer, panel, lane_cable("het.mpo8_patch.v1", "Mpo8", 4, 8),
        lane_cable("het.lc_patch.v1", "LcDuplex", 1, 2), fiber, server,
        rack("het.compute_rack.v1"), rack("het.network_rack.v1")]})
}

fn heterogeneous_project(edit: impl FnOnce(&mut Value)) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("design.v"), HETEROGENEOUS_HDL).unwrap();
    std::fs::write(
        directory.path().join("design.json"),
        json!({"format":"computwin.design.v1","top":"design","sources":["design.v"],
            "include_dirs":[],"library_dirs":[],"defines":{},"specifications":["devices.json"],
            "constraints":[],"parameters":{},"parameter_domains":{},"objectives":[]})
        .to_string(),
    )
    .unwrap();
    let mut specs = heterogeneous_specs();
    edit(&mut specs);
    std::fs::write(directory.path().join("devices.json"), specs.to_string()).unwrap();
    directory
}

/// Independent oracle: the schedule an Mpo8 + 4 x LcDuplex straight-through panel must carry.
fn expected_heterogeneous_schedule() -> Value {
    let mut segments = vec![json!({"front_position":0,"front_connector":"Mpo8",
        "back_start":0,"back_positions":4,"back_connector":"LcDuplex"})];
    for i in 1..5 {
        segments.push(json!({"front_position":i,"front_connector":"LcDuplex",
            "back_start":i + 3,"back_positions":1,"back_connector":"LcDuplex"}));
    }
    json!({"type":"schedule","format":fabric_model::schema::PANEL_SCHEDULE_FORMAT,"segments":segments})
}

#[test]
fn heterogeneous_lane_panel_lowers_to_exact_ordered_schedule() {
    let directory = heterogeneous_project(|_| {});
    let compiled = compile(&directory).expect("ordered heterogeneous panel schedule lowers");
    let fabric = &compiled.fabric;

    // The optic keeps five ordered faces with catalog widths [4, 1, 1, 1, 1].
    let [optic] = &fabric.transceivers[..] else {
        panic!("one installed optic")
    };
    assert_eq!(
        optic.connector_types,
        ["Mpo8", "LcDuplex", "LcDuplex", "LcDuplex", "LcDuplex"]
    );
    let widths: Vec<_> = optic.connector_lane_ports.iter().map(Vec::len).collect();
    assert_eq!(widths, [4, 1, 1, 1, 1]);
    let lanes = optic.standard_lane_count().unwrap();
    assert_eq!((optic.capacity_bps, lanes), (800_000_000_000, 8));
    assert_eq!(optic.capacity_bps / u64::from(lanes), 100_000_000_000);

    // The panel carries the ordered schedule, not a scalar breakout.
    let [panel] = &fabric.panels[..] else {
        panic!("one panel")
    };
    assert_eq!(panel.id, "compute/panel");
    assert_eq!(
        serde_json::to_value(panel.wiring.as_ref().unwrap()).unwrap(),
        expected_heterogeneous_schedule()
    );
    assert_eq!((panel.positions, panel.effective_back_positions()), (5, 8));
    assert_eq!(
        (
            panel.front_connector.as_deref(),
            panel.back_connector.as_deref()
        ),
        (None, None)
    );
    let front: Vec<_> = (0..5)
        .map(|i| panel.front_connector_type_at(i).unwrap())
        .collect();
    assert_eq!(
        front,
        ["Mpo8", "LcDuplex", "LcDuplex", "LcDuplex", "LcDuplex"]
    );
    assert!((0..8).all(|i| panel.back_connector_type_at(i) == Some("LcDuplex")));
    assert_eq!(panel.front_connector_type_at(5), None);
    assert_eq!(
        panel.declared_connector_profiles(),
        (vec!["Mpo8", "LcDuplex"], vec!["LcDuplex"])
    );
    assert_eq!(
        panel
            .catalog_side_active_pairs(&fabric_model::breakout::default_connector_catalog())
            .unwrap(),
        (8, 8),
        "4 + 4 x 1 front pairs equal 8 x 1 back pairs"
    );
    // Independent E4 port conservation sums the schedule per position.
    let catalog = fabric_model::breakout::default_connector_catalog();
    fabric_verify::invariants::assert_panel_port_conservation(fabric, &catalog)
        .expect("scheduled panel conserves catalog active pairs");
    let mut unbalanced = fabric.clone();
    if let Some(fabric_model::schema::WiringPattern::Structured(
        fabric_model::schema::WiringPatternStructured::Schedule { segments, .. },
    )) = unbalanced.panels[0].wiring.as_mut()
    {
        segments[0].front_connector = "Mpo16".into();
    }
    assert!(
        fabric_verify::invariants::assert_panel_port_conservation(&unbalanced, &catalog)
            .unwrap_err()
            .to_string()
            .contains("conserve active pairs")
    );
    assert_eq!(panel.back_connector_type_at(8), None);
    assert_eq!(
        panel.front_ports.as_ref().unwrap(),
        &["f0", "f1", "f2", "f3", "f4"].map(|f| format!("compute/panel/{f}"))
    );

    // Both trace directions are a lossless bijection over all eight lanes.
    let wiring = panel.wiring.as_ref().unwrap();
    let mut backs = Vec::new();
    for front in 0..5 {
        let mapped = wiring.map_front_to_back(front, 5, 8).unwrap();
        for &back in &mapped {
            assert_eq!(wiring.map_back_to_front(back, 5, 8).unwrap(), front);
        }
        backs.extend(mapped);
    }
    assert_eq!(backs, (0..8).collect::<Vec<u32>>());

    // Each lane is one exact passive path: its own patch, the panel, and its own trunk.
    assert_eq!(fabric.connections.len(), 8);
    for lane in 0..8 {
        let src = format!("compute/node0/nic{lane}");
        let path = fabric
            .connections
            .iter()
            .find(|c| c.src_path == src || c.dst_path == src)
            .unwrap();
        let dst = format!("network/leaf/p{lane}");
        assert!(path.src_path == dst || path.dst_path == dst, "{path:?}");
        let patch = if lane < 4 {
            "compute/mpo".to_owned()
        } else {
            format!("compute/lc[{lane}]/cable")
        };
        let mut segments = path.segment_cable_ids.clone();
        segments.sort();
        let mut expected = vec![patch, format!("trunks[{lane}]/trunk")];
        expected.sort();
        assert_eq!(segments, expected);
    }

    // Every physical cable stays binary with equal connector profiles at both ends.
    let mut ends: std::collections::BTreeMap<_, Vec<_>> = Default::default();
    for connector in &fabric.connectors {
        ends.entry(connector.mate_key.clone().unwrap())
            .or_default()
            .push(connector.connector_type.clone());
    }
    assert_eq!(ends.len(), 1 + 4 + 8);
    assert!(
        ends.values().all(|e| e.len() == 2 && e[0] == e[1]),
        "{ends:?}"
    );
    assert_eq!(ends["compute/mpo"], ["Mpo8", "Mpo8"]);

    // Materialization, physical routes and persistence keep the schedule exactly.
    let view = fabric_engine::materialization::materialize(fabric, Default::default()).unwrap();
    assert_eq!(
        serde_json::to_value(view.panels[0].wiring.as_ref().unwrap()).unwrap(),
        expected_heterogeneous_schedule()
    );
    let [installed] = &view.transceivers[..] else {
        panic!("one materialized optic")
    };
    let widths: Vec<_> = installed
        .connector_lane_ports
        .iter()
        .map(Vec::len)
        .collect();
    assert_eq!(widths, [4, 1, 1, 1, 1]);
    assert_eq!(
        installed.connector_types,
        ["Mpo8", "LcDuplex", "LcDuplex", "LcDuplex", "LcDuplex"]
    );
    assert_eq!(
        (
            installed.capacity_bps,
            installed.standard_lane_count().unwrap()
        ),
        (800_000_000_000, 8)
    );
    assert_eq!(view.panels[0].side_profile_label(true), "1xMpo8+4xLcDuplex");
    assert_eq!(view.panels[0].side_profile_label(false), "8xLcDuplex");
    fabric_engine::physical_routes::diagnose_physical_routes(std::sync::Arc::new(fabric.clone()))
        .expect("scheduled panel routes validate");
    let (_reopened, restored) = compiled.reopen().unwrap();
    assert_eq!(
        serde_json::to_value(&restored.fabric.panels).unwrap(),
        serde_json::to_value(&fabric.panels).unwrap()
    );
    // A count-equivalent scalar rewrite of the persisted panel cannot reopen.
    let copy = compiled.clone_archive();
    {
        let db =
            rusqlite::Connection::open(copy.path().join(fabric_engine::model_store::MODEL_FILE))
                .unwrap();
        let mut scalar = compiled.component_specifications["het.panel.v1"].clone();
        scalar["panel"]["wiring"] = json!({"type":"breakout","ratio":"1:2"});
        db.execute(
            "UPDATE component_specification SET value = ?1 WHERE id = 'het.panel.v1'",
            [scalar.to_string()],
        )
        .unwrap();
    }
    crate::phys::reseal(copy.path());
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(copy.path()).unwrap();
    assert!(fabric_engine::model_store::physical::load_primary(&db).is_err());
}

#[test]
fn heterogeneous_lane_panel_rejects_unrepresentable_schedules() {
    fn panel(specs: &mut Value) -> &mut Value {
        specs["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|c| c["id"] == "het.panel.v1")
            .unwrap()
    }
    type Edit = fn(&mut Value);
    let cases: [(Edit, &str); 3] = [
        // Mixed faces have no reverse or shuffled schedule contract.
        (
            |p| p["panel"]["wiring"] = json!("reverse"),
            "ordered schedule requires straight-through lanes",
        ),
        // A straight LC lane cannot change profile to an Mpo8 back position:
        // one LC pair does not conserve four Mpo8 pairs. RT-ARCH-766 made
        // active-pair conservation, not profile equality, the only rule.
        (
            |p| p["terminals"][12]["connector"] = json!("Mpo8"),
            "does not conserve active pairs",
        ),
        // One face may not mix profiles even when the side is a schedule.
        (
            |p| p["terminals"][1]["connector"] = json!("LcDuplex"),
            "uniform per lane face",
        ),
    ];
    for (edit, expected) in cases {
        let directory = heterogeneous_project(|specs| {
            edit(panel(specs));
        });
        let error = format!("{:#}", compile(&directory).err().unwrap());
        assert!(
            error.contains(expected)
                || (expected == "dangling passive cable path"
                    && error.contains("required physical endpoint")
                    && error.contains("is unconnected")),
            "{expected}: {error}"
        );
    }
}

#[test]
fn explicit_identity_shuffle_matches_mixed_face_schedule() {
    let directory = heterogeneous_project(|_| {});
    assert_explicit_identity_equivalence(&directory, "mixes connector faces");
}

#[test]
fn explicit_identity_shuffle_matches_uniform_breakout() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let directory = tempfile::tempdir().unwrap();
    for name in [
        "examples/designs/lane-diversity-800g-2xmpo8/design.v",
        "examples/designs/lane-diversity-800g-2xmpo8/design.json",
        "examples/designs/lane-diversity-800g-2xmpo8/constraints.tcl",
        "libraries/devices/lane_diversity_800g.v",
        "libraries/topologies/lane_diversity_800g.v",
        "specifications/configured/lane-diversity-800g-2xmpo8.json",
    ] {
        let target = directory.path().join(name);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::copy(root.join(name), target).unwrap();
    }
    assert_explicit_identity_equivalence_at(
        &directory
            .path()
            .join("examples/designs/lane-diversity-800g-2xmpo8/design.json"),
        &directory
            .path()
            .join("specifications/configured/lane-diversity-800g-2xmpo8.json"),
        "breakout requires straight-through",
    );
}

fn assert_explicit_identity_equivalence(directory: &tempfile::TempDir, rejection: &str) {
    assert_explicit_identity_equivalence_at(
        &directory.path().join("design.json"),
        &directory.path().join("devices.json"),
        rejection,
    );
}

fn assert_explicit_identity_equivalence_at(
    manifest: &std::path::Path,
    specifications: &std::path::Path,
    rejection: &str,
) {
    let named = crate::phys::build(manifest).unwrap();
    let original: Value = serde_json::from_slice(&std::fs::read(specifications).unwrap()).unwrap();
    let rewrite = |swap: bool| {
        let mut specs = original.clone();
        let mut changed = false;
        for component in specs["components"].as_array_mut().unwrap() {
            if let Some(panel) = component.get_mut("panel") {
                let n = panel["front"].as_array().unwrap().len();
                if n == 1 {
                    continue;
                }
                let mut mapping: Vec<_> = (0..n).collect();
                if swap && n > 1 {
                    mapping.swap(0, 1);
                    changed = true;
                }
                panel["wiring"] = json!({"type":"shuffle", "mapping":mapping});
            }
        }
        assert!(
            !swap || changed,
            "negative control must change actual wiring"
        );
        std::fs::write(specifications, serde_json::to_vec(&specs).unwrap()).unwrap();
    };
    rewrite(true);
    let error = format!("{:#}", crate::phys::build(manifest).err().unwrap());
    assert!(error.contains(rejection), "{error}");
    rewrite(false);
    let explicit = crate::phys::build(manifest).expect(
        "explicit identity must admit the same physical topology as named straight-through",
    );
    assert_eq!(
        serde_json::to_value(&explicit.fabric.panels).unwrap(),
        serde_json::to_value(&named.fabric.panels).unwrap()
    );
    assert_eq!(
        serde_json::to_value(&explicit.fabric.connections).unwrap(),
        serde_json::to_value(&named.fabric.connections).unwrap()
    );
    // Reopening must not reload either authoring representation.
    std::fs::remove_file(manifest).unwrap();
    std::fs::remove_file(specifications).unwrap();
    for model in [named, explicit] {
        model.assert_round_trip();
    }
}

#[test]
fn uniform_lane_breakout_panel_keeps_scalar_contract() {
    let design = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/lane-diversity-800g-2xmpo8/design.v");
    let fabric = crate::phys::build(&design).unwrap().fabric;
    let panel = fabric
        .panels
        .iter()
        .find(|p| p.panel_type == "lane.800g_2xmpo8.compute_panel.v1")
        .unwrap();
    assert_eq!(
        serde_json::to_value(panel.wiring.as_ref().unwrap()).unwrap(),
        json!({"type":"breakout","ratio":"1:4"})
    );
    assert_eq!(
        (
            panel.front_connector.as_deref(),
            panel.back_connector.as_deref(),
            panel.positions,
            panel.back_positions
        ),
        (Some("Mpo8"), Some("LcDuplex"), 2, Some(8))
    );
    assert!((0..2).all(|i| panel.front_connector_type_at(i) == Some("Mpo8")));
    // A scalar breakout re-encoded as a schedule is non-canonical and rejected.
    let mut rewritten = panel.clone();
    rewritten.wiring = Some(serde_json::from_value(json!({"type":"schedule",
        "format":fabric_model::schema::PANEL_SCHEDULE_FORMAT,"segments":[
        {"front_position":0,"front_connector":"Mpo8","back_start":0,"back_positions":4,"back_connector":"LcDuplex"},
        {"front_position":1,"front_connector":"Mpo8","back_start":4,"back_positions":4,"back_connector":"LcDuplex"}]}))
        .unwrap());
    rewritten.front_connector = None;
    rewritten.back_connector = None;
    let error = rewritten.validate_authored_ports().unwrap_err();
    assert!(error.contains("panel schedule is uniform"), "{error}");
}

// RT-ARCH-083 (native): two distinct authored panels share one rack through an
// explicit, uneven netlist partition; a third authored panel is inert inventory.
const SHARDED_HDL: &str = r#"
(* blackbox, rt_spec="example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec="example.fiber.v1" *) module fiber(inout wire a,b); endmodule
(* blackbox, rt_spec="shard.panel_a.v1" *) module panel_a(inout wire [1:0] front,back); endmodule
(* blackbox, rt_spec="shard.panel_b.v1" *) module panel_b(inout wire [2:0] front,back); endmodule
(* rt_spec="fixture.rack.v1" *) module rack;
    wire [2:0] left,right;
    wire [1:0] af,ab;
    wire [2:0] bf,bb;
    panel_a pa(.front(af),.back(ab));
    panel_b pb(.front(bf),.back(bb));
    panel_b spare();
    genvar i;
    generate for(i=0;i<3;i=i+1) begin: hosts
        server l(.uplink(left[i])); server r(.uplink(right[i]));
    end endgenerate
    generate for(i=0;i<2;i=i+1) begin: via_a
        fiber patch(.a(left[i]),.b(af[i])); fiber drop(.a(ab[i]),.b(right[i]));
    end endgenerate
    fiber patch_b(.a(left[2]),.b(bf[1]));
    fiber drop_b(.a(bb[1]),.b(right[2]));
endmodule
module design; rack rack(); endmodule
"#;

fn sharded_project(hdl: &str, edit: impl FnOnce(&mut Value)) -> tempfile::TempDir {
    let directory = project(json!("straight_through"));
    std::fs::write(directory.path().join("design.v"), hdl).unwrap();
    edit_specs(&directory, |specs| {
        let components = specs["components"].as_array_mut().unwrap();
        let template = components[2].clone();
        for (id, width, part, module, quantity) in [
            ("shard.panel_a.v1", 2, "PANEL-A-ID", "CASSETTE-A-ID", 1),
            ("shard.panel_b.v1", 3, "PANEL-B-ID", "CASSETTE-B-ID", 2),
        ] {
            let mut panel = template.clone();
            let front: Vec<String> = (0..width).map(|i| format!("f{i}")).collect();
            let back: Vec<String> = (0..width).map(|i| format!("b{i}")).collect();
            panel["id"] = json!(id);
            panel["part_number"] = json!(part);
            panel["interfaces"]["front"]["binding"]["terminals"] = json!(front);
            panel["interfaces"]["back"]["binding"]["terminals"] = json!(back);
            panel["interfaces"]["front"]["required"] = json!(false);
            panel["interfaces"]["back"]["required"] = json!(false);
            panel["terminals"] = json!(front
                .iter()
                .chain(&back)
                .map(|t| json!({"id":t,"modes":["eth100"],"connector":"LcDuplex"}))
                .collect::<Vec<_>>());
            panel["panel"]["front"] = json!(front);
            panel["panel"]["back"] = json!(back);
            panel["panel"]["modules"] = json!([{"part_number":module,"quantity":quantity}]);
            components.push(panel);
        }
        edit(specs);
    });
    directory
}

#[test]
fn native_multi_panel_partition_is_explicit_and_identities_survive() {
    let directory = sharded_project(SHARDED_HDL, |_| {});
    let compiled = compile(&directory).unwrap();
    let fabric = &compiled.fabric;
    let panels: std::collections::BTreeMap<_, _> =
        fabric.panels.iter().map(|p| (p.id.as_str(), p)).collect();
    assert_eq!(
        panels.keys().copied().collect::<Vec<_>>(),
        ["rack/pa", "rack/pb", "rack/spare"],
        "typed instance identities, not a conventional pp1"
    );
    for (id, spec, part, module, quantity, positions) in [
        (
            "rack/pa",
            "shard.panel_a.v1",
            "PANEL-A-ID",
            "CASSETTE-A-ID",
            1,
            2,
        ),
        (
            "rack/pb",
            "shard.panel_b.v1",
            "PANEL-B-ID",
            "CASSETTE-B-ID",
            2,
            3,
        ),
        (
            "rack/spare",
            "shard.panel_b.v1",
            "PANEL-B-ID",
            "CASSETTE-B-ID",
            2,
            3,
        ),
    ] {
        let panel = panels[id];
        assert_eq!(panel.panel_type, spec);
        assert_eq!(panel.part.as_ref().unwrap().part_number, part);
        assert_eq!(panel.modules.len(), 1);
        assert_eq!(
            (panel.modules[0].part_number.as_str(), panel.modules[0].qty),
            (module, quantity)
        );
        assert_eq!(
            (panel.positions, panel.rack_id.as_str()),
            (positions, "rack")
        );
    }
    // Every logical lane is owned by exactly one panel position (uneven: 2 + 1).
    assert_eq!(fabric.connections.len(), 3);
    let mut owners = Vec::new();
    for lane in 0..3 {
        let src = format!("rack/hosts[{lane}]/l/nic0");
        let path = fabric
            .connections
            .iter()
            .find(|c| c.src_path == src || c.dst_path == src)
            .unwrap();
        let dst = format!("rack/hosts[{lane}]/r/nic0");
        assert!(path.src_path == dst || path.dst_path == dst, "{path:?}");
        let mut segments = path.segment_cable_ids.clone();
        segments.sort();
        let mut expected = if lane < 2 {
            vec![
                format!("rack/via_a[{lane}]/patch"),
                format!("rack/via_a[{lane}]/drop"),
            ]
        } else {
            vec!["rack/patch_b".to_owned(), "rack/drop_b".to_owned()]
        };
        expected.sort();
        assert_eq!(segments, expected);
        owners.push(if lane < 2 {
            ("rack/pa", lane)
        } else {
            ("rack/pb", 1)
        });
    }
    let unique: std::collections::BTreeSet<_> = owners.iter().collect();
    assert_eq!(
        unique.len(),
        owners.len(),
        "no panel position serves two lanes"
    );
    // The inert panel is exact inventory and never activates a route.
    assert!(fabric.connectors.iter().all(|c| !c
        .bind_port
        .as_deref()
        .is_some_and(|p| p.starts_with("rack/spare/"))));
    assert!(fabric
        .connections
        .iter()
        .all(|c| !c.src_path.starts_with("rack/spare/") && !c.dst_path.starts_with("rack/spare/")));
    let view = fabric_engine::materialization::materialize(fabric, Default::default()).unwrap();
    assert_eq!(view.panels.len(), 3);
    let (_reopened, restored) = compiled.reopen().unwrap();
    assert_eq!(
        serde_json::to_value(&restored.fabric.panels).unwrap(),
        serde_json::to_value(&fabric.panels).unwrap()
    );
    // A count-equivalent identity swap between the two authored panels cannot reopen.
    let copy = compiled.clone_archive();
    {
        let db =
            rusqlite::Connection::open(copy.path().join(fabric_engine::model_store::MODEL_FILE))
                .unwrap();
        let bind_a = compiled.component_ids["rack/pa"].clone();
        let mut swapped = compiled.component_bindings[&bind_a].clone();
        swapped["part_number"] = json!("PANEL-B-ID");
        db.execute(
            "UPDATE component_binding SET value = ?1 WHERE id = ?2",
            rusqlite::params![swapped.to_string(), bind_a],
        )
        .unwrap();
    }
    crate::phys::reseal(copy.path());
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(copy.path()).unwrap();
    assert!(fabric_engine::model_store::physical::load_primary(&db).is_err());
}

#[test]
fn native_multi_panel_partition_rejects_gap_overlap_and_ambiguity() {
    for (from, to, expected) in [
        // Overlap: lane 2 also lands on panel A position 1.
        (
            "fiber patch_b(.a(left[2]),.b(bf[1]));",
            "fiber patch_b(.a(left[2]),.b(af[1]));",
            "requires exactly one physical endpoint, got 2",
        ),
        // Gap: lane 2 enters panel B but its mapped back face is unconnected.
        (
            "fiber drop_b(.a(bb[1]),.b(right[2]));",
            "",
            "dangling passive cable path",
        ),
        // A panel outside any rack has no owner.
        ("panel_b spare();", "", ""),
    ] {
        let hdl = SHARDED_HDL.replace(from, to);
        assert_ne!(hdl, SHARDED_HDL);
        let directory = sharded_project(&hdl, |_| {});
        let result = compile(&directory);
        if expected.is_empty() {
            // Removing the inert panel changes inventory only, never routes.
            let fabric = result.unwrap().fabric;
            assert_eq!((fabric.panels.len(), fabric.connections.len()), (2, 3));
            continue;
        }
        let error = format!("{:#}", result.err().unwrap());
        assert!(
            error.contains(expected)
                || (expected == "dangling passive cable path"
                    && error.contains("required physical endpoint")
                    && error.contains("is unconnected")),
            "{expected}: {error}"
        );
    }
    // Wrong rack: a panel instantiated outside every rack is rejected.
    let hdl = SHARDED_HDL.replace(
        "module design; rack rack(); endmodule",
        "module design; rack rack(); panel_b loose(); endmodule",
    );
    let error = format!(
        "{:#}",
        compile(&sharded_project(&hdl, |_| {})).err().unwrap()
    );
    assert!(
        error.contains("requires an explicit containing rack"),
        "{error}"
    );
    // Incompatible connector on one panel position is rejected at admission.
    let directory = sharded_project(SHARDED_HDL, |specs| {
        let panel = specs["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|c| c["id"] == "shard.panel_b.v1")
            .unwrap();
        panel["terminals"][1]["connector"] = json!("Mpo8");
    });
    let error = format!("{:#}", compile(&directory).err().unwrap());
    assert!(error.contains("uniform per lane face"), "{error}");
}

/// A copy of one `tests/fixtures/verilog` project.
fn fixture_copy(name: &str) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog")
        .join(name);
    for entry in std::fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), directory.path().join(entry.file_name())).unwrap();
    }
    directory
}

fn component<'a>(specs: &'a mut Value, id: &str) -> &'a mut Value {
    specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["id"] == id)
        .unwrap_or_else(|| panic!("{id}"))
}

/// single-panel-route with both panels as one-lane conversion panels: the
/// `front` connector faces the patch cords and the `back` connector faces
/// the trunk, which uses `trunk` (normally equal to `back`).
fn conversion_panel_project(front: &str, back: &str, trunk: &str) -> tempfile::TempDir {
    let directory = fixture_copy("single-panel-route");
    // The destination panel turns around so its back faces the trunk too.
    replace_hdl(
        &directory,
        "    spr_panel pp(.front(p), .back(b));",
        "    spr_panel pp(.front(b), .back(p));",
    );
    edit_specs(&directory, |specs| {
        let panel = component(specs, "spr.panel.v1");
        for terminal in panel["terminals"].as_array_mut().unwrap() {
            let (connector, group) = if terminal["id"] == "f0" {
                (front, "fg")
            } else {
                (back, "bg")
            };
            terminal["connector"] = json!(connector);
            terminal["lane_group"] = json!(group);
        }
        panel["lane_groups"] =
            json!([{"id":"fg","terminals":["f0"]},{"id":"bg","terminals":["b0"]}]);
        for interface in panel["interfaces"].as_object_mut().unwrap().values_mut() {
            interface["granularity"] = json!("lane");
        }
        let cable = component(specs, "spr.trunk.v1");
        for terminal in cable["terminals"].as_array_mut().unwrap() {
            terminal["connector"] = json!(trunk);
        }
    });
    directory
}

fn assert_routes_and_round_trip(compiled: &crate::phys::PhysicalTestBuild) {
    let fabric = &compiled.fabric;
    fabric_engine::physical_routes::diagnose_physical_routes(std::sync::Arc::new(fabric.clone()))
        .unwrap_or_else(|error| panic!("{error}"));
    fabric_verify::invariants::assert_panel_port_conservation(
        fabric,
        &fabric_model::breakout::default_connector_catalog(),
    )
    .unwrap_or_else(|error| panic!("{error}"));
    compiled.assert_round_trip();
}

/// RT-ARCH-766 F2: an LC-to-SN conversion panel records each side's
/// connector, so the SN trunk on its back face validates.
#[test]
fn lc_to_sn_conversion_panel_validates() {
    let directory = conversion_panel_project("LcDuplex", "Sn", "Sn");
    let compiled = compile(&directory).unwrap_or_else(|error| panic!("{error:#}"));
    assert_eq!(compiled.fabric.panels.len(), 2);
    for panel in &compiled.fabric.panels {
        assert_eq!(
            (
                panel.front_connector.as_deref(),
                panel.back_connector.as_deref()
            ),
            (Some("LcDuplex"), Some("Sn")),
            "{}",
            panel.id
        );
    }
    assert_routes_and_round_trip(&compiled);

    // Equal sides keep the scalar connector with no overrides.
    let uniform = compile(&conversion_panel_project(
        "LcDuplex", "LcDuplex", "LcDuplex",
    ))
    .unwrap_or_else(|error| panic!("{error:#}"));
    assert!(uniform
        .fabric
        .panels
        .iter()
        .all(|p| p.front_connector.is_none() && p.back_connector.is_none()));
}

/// Guard: an LC trunk on the SN back face is rejected at lowering, and the
/// route validator still checks each side: a projection that drops the back
/// override makes the SN trunk contradict the declared side.
#[test]
fn asymmetric_panel_rejects_cable_that_contradicts_declared_side() {
    let directory = conversion_panel_project("LcDuplex", "Sn", "LcDuplex");
    let error = refusal(&directory);
    assert!(
        error.contains("incompatible or missing connector at SRC/pp/b0"),
        "{error}"
    );

    let compiled = compile(&conversion_panel_project("LcDuplex", "Sn", "Sn"))
        .unwrap_or_else(|error| panic!("{error:#}"));
    let mut dropped = compiled.fabric;
    for panel in &mut dropped.panels {
        panel.back_connector = None;
    }
    let error =
        fabric_engine::physical_routes::diagnose_physical_routes(std::sync::Arc::new(dropped))
            .err()
            .expect("an SN trunk on a face declared LcDuplex must not validate")
            .to_string();
    assert!(
        error.contains("'Sn' contradicts the declared back type 'LcDuplex'"),
        "{error}"
    );
}

/// RT-ARCH-766 F2: lane-trace-panels with 4-lane MPO-12 front faces and
/// patches and 4-lane MPO-8 back faces and trunks. Lanes cross by active-pair
/// ordinal and every lane carries two strands.
#[test]
fn mpo12_to_mpo8_conversion_panel_validates() {
    let directory = fixture_copy("lane-trace-panels");
    replace_hdl(
        &directory,
        r#"(* blackbox, rt_spec="ltp.trunk.v1" *) module ltp_trunk(inout wire a, b); endmodule"#,
        r#"(* blackbox, rt_spec="ltp.trunk.v1" *) module ltp_trunk(inout wire [3:0] a, b); endmodule"#,
    );
    replace_hdl(
        &directory,
        "    generate for (i = 0; i < 8; i = i + 1) begin: trunks\n        ltp_trunk trunk(.a(t[i]), .b(u[i]));",
        "    generate for (i = 0; i < 2; i = i + 1) begin: trunks\n        ltp_trunk trunk(.a(t[i*4 +: 4]), .b(u[i*4 +: 4]));",
    );
    edit_specs(&directory, |specs| {
        let set = |component: &mut Value, connector: &str| {
            for terminal in component["terminals"].as_array_mut().unwrap() {
                terminal["connector"] = json!(connector);
            }
        };
        for id in ["ltp.computer.v1", "ltp.leaf.v1"] {
            set(component(specs, id), "Mpo12");
        }
        let patch = component(specs, "ltp.patch.v1");
        set(patch, "Mpo12");
        patch["cable"]["positions"] = json!({"literal": 12});
        patch["cable"]["fiber_strands"] = json!({"literal": 12});
        let panel = component(specs, "ltp.panel.v1");
        for terminal in panel["terminals"].as_array_mut().unwrap() {
            let id = terminal["id"].as_str().unwrap().to_owned();
            if id.starts_with('f') {
                terminal["connector"] = json!("Mpo12");
            } else {
                let lane: usize = id[1..].parse().unwrap();
                terminal["connector"] = json!("Mpo8");
                terminal["lane_group"] = json!(format!("g{}", lane / 4));
            }
        }
        let mut groups = panel["lane_groups"].as_array().unwrap()[..2].to_vec();
        groups.push(json!({"id":"g0","terminals":["b0","b1","b2","b3"]}));
        groups.push(json!({"id":"g1","terminals":["b4","b5","b6","b7"]}));
        panel["lane_groups"] = json!(groups);
        panel["interfaces"]["back"]["granularity"] = json!("lane");
        let trunk = component(specs, "ltp.trunk.v1");
        let templates = trunk["terminals"].as_array().unwrap().clone();
        let mut terminals = Vec::new();
        for (side, template) in ["a", "b"].iter().zip(&templates) {
            for lane in 0..4 {
                let mut terminal = template.clone();
                terminal["id"] = json!(format!("{side}{lane}"));
                terminal["connector"] = json!("Mpo8");
                terminal["lane_group"] = json!(side);
                terminals.push(terminal);
            }
            trunk["interfaces"][side]["granularity"] = json!("lane");
            trunk["interfaces"][side]["binding"]["terminals"] = json!((0..4)
                .map(|lane| format!("{side}{lane}"))
                .collect::<Vec<_>>());
        }
        trunk["terminals"] = json!(terminals);
        trunk["lane_groups"] = json!([
            {"id":"a","terminals":["a0","a1","a2","a3"]},
            {"id":"b","terminals":["b0","b1","b2","b3"]}
        ]);
        trunk["cable"]["positions"] = json!({"literal": 8});
        trunk["cable"]["fiber_strands"] = json!({"literal": 8});
    });
    let compiled = compile(&directory).unwrap_or_else(|error| panic!("{error:#}"));
    assert!(!compiled.fabric.panels.is_empty());
    for panel in &compiled.fabric.panels {
        assert_eq!(
            (
                panel.front_connector.as_deref(),
                panel.back_connector.as_deref()
            ),
            (Some("Mpo12"), Some("Mpo8")),
            "{}",
            panel.id
        );
    }
    assert!(compiled.fabric.connections.iter().all(|c| c.positions == 2));
    assert_routes_and_round_trip(&compiled);
}

/// RT-ARCH-766 F2: a 1:1 schedule segment may change profile when it
/// conserves active pairs (LcDuplex to Sn), alongside the Mpo8 breakout.
#[test]
fn heterogeneous_lane_panel_accepts_conserving_profile_change() {
    let directory = heterogeneous_project(|specs| {
        for terminal in component(specs, "het.panel.v1")["terminals"]
            .as_array_mut()
            .unwrap()
        {
            if terminal["id"].as_str().unwrap().starts_with('b') {
                terminal["connector"] = json!("Sn");
            }
        }
        let fiber = component(specs, "het.fiber.v1");
        for terminal in fiber["terminals"].as_array_mut().unwrap() {
            terminal["connector"] = json!("Sn");
        }
        for terminal in component(specs, "het.server.v1")["terminals"]
            .as_array_mut()
            .unwrap()
        {
            terminal["connector"] = json!("Sn");
        }
    });
    let compiled = compile(&directory).unwrap_or_else(|error| panic!("{error:#}"));
    let [panel] = &compiled.fabric.panels[..] else {
        panic!("one panel")
    };
    let Some(fabric_model::schema::WiringPattern::Structured(
        fabric_model::schema::WiringPatternStructured::Schedule { segments, .. },
    )) = panel.wiring.as_ref()
    else {
        panic!("{:?}", panel.wiring)
    };
    assert_eq!(
        (
            segments[0].front_connector.as_str(),
            segments[0].back_positions,
            segments[0].back_connector.as_str()
        ),
        ("Mpo8", 4, "Sn")
    );
    for segment in &segments[1..] {
        assert_eq!(
            (
                segment.front_connector.as_str(),
                segment.back_positions,
                segment.back_connector.as_str()
            ),
            ("LcDuplex", 1, "Sn")
        );
    }
    assert_routes_and_round_trip(&compiled);
}

/// single-panel-route with `spelling` written on every panel terminal, or on every terminal and
/// cable of the design when `everywhere`.
fn panel_spelled(spelling: &str, everywhere: bool) -> tempfile::TempDir {
    let directory = fixture_copy("single-panel-route");
    edit_specs(&directory, |specs| {
        if everywhere {
            *specs = serde_json::from_str(
                &specs
                    .to_string()
                    .replace("\"LcDuplex\"", &format!("\"{spelling}\"")),
            )
            .unwrap();
        } else {
            for terminal in component(specs, "spr.panel.v1")["terminals"]
                .as_array_mut()
                .unwrap()
            {
                terminal["connector"] = json!(spelling);
            }
        }
    });
    directory
}

fn panel_lowering_error(directory: &tempfile::TempDir) -> String {
    refusal(directory)
}

/// What a design is refused with: a lowering error, or the failed rows of the mating rule over
/// the built model (`MK7:ConnectorMating`), as `validate` reports them.
fn refusal(directory: &tempfile::TempDir) -> String {
    match compile(directory) {
        Ok(_) => panic!("{} lowered", directory.path().display()),
        Err(error) => format!("{error:#}"),
    }
}

/// RT-ARCH-766 F11: panel inventory runs before cable lowering, so a
/// position-only spelling is reported once on the panel face, pointing to
/// RT-ARCH-740, instead of lowering and failing MK2, R2 and E4.
#[test]
fn custom_panel_connector_is_rejected_at_lowering() {
    let message = panel_lowering_error(&panel_spelled("custom2", true));
    assert!(
        message.contains("/pp/f0") || message.contains("/patch/a"),
        "{message}"
    );
    assert!(message.contains("'custom2'"), "{message}");
    assert!(message.contains("RT-ARCH-740"), "{message}");
    assert!(
        !message.contains("expected a supplied connector catalog key"),
        "{message}"
    );
}

#[test]
fn alias_panel_connector_is_rejected_naming_the_catalog_key() {
    let message = panel_lowering_error(&panel_spelled("LC", false));
    assert!(
        message.contains("/pp/f0") || message.contains("/patch/a"),
        "{message}"
    );
    assert!(message.contains("'LC'"), "{message}");
    assert!(message.contains("'LcDuplex'"), "{message}");
}

/// RT-ARCH-799: electrical connectors are ordinary on panels. A panel whose faces are an
/// electrical cage is inventoried like an optical one, and a cable that does not mate its
/// face is refused by the same check, naming the face and both connectors. (Until RT-ARCH-799
/// the panel itself was rejected, pointing to RT-ARCH-740.)
#[test]
fn electrical_panel_connector_is_checked_like_any_other_face() {
    let message = panel_lowering_error(&panel_spelled("Qsfp", false));
    assert!(message.contains("/pp/b0"), "{message}");
    assert!(
        message.contains("face connector Qsfp does not mate conductor"),
        "{message}"
    );
    assert!(!message.contains("RT-ARCH-740"), "{message}");
}

/// RT-ARCH-799: the accepted form of the same panel, with an authored electrical connector on
/// the panel faces and on the copper cables that mate them. The panel is inventoried with the
/// electrical connector, and the passive path through it composes as for fiber.
#[test]
fn a_copper_patch_path_through_an_electrical_panel_composes() {
    let directory = fixture_copy("single-panel-route");
    edit_specs(&directory, |specs| {
        specs["connectors"] = json!([{"id": "Cu2", "kind": "electrical", "positions": 2}]);
        *specs =
            serde_json::from_str(&specs.to_string().replace("\"LcDuplex\"", "\"Cu2\"")).unwrap();
        for id in ["spr.patch.v1", "spr.trunk.v1"] {
            let cable = component(specs, id)["cable"].as_object_mut().unwrap();
            cable.insert("medium".into(), json!("copper"));
            cable.remove("fiber_strands");
        }
    });
    let model = compile(&directory).unwrap_or_else(|error| panic!("{error:#}"));
    assert!(!model.fabric.panels.is_empty());
    assert!(model
        .fabric
        .panels
        .iter()
        .all(|p| p.connector_type == "Cu2"));
    assert!(!model.fabric.connections.is_empty());
    assert!(model
        .fabric
        .connections
        .iter()
        .all(|c| c.segment_cable_ids.len() > 1 && c.medium == fabric_model::CableMedium::Copper));
}

/// RT-ARCH-766 (766-2 review fix): schema validation no longer rejects a 1:1
/// schedule segment that changes profile, so active-pair conservation (E4,
/// `validate_panel_schedule_profiles`) must run wherever a FabricDef is
/// trusted. Persisted reload re-derives the schedule from the bound part,
/// which conserves; materialized-view admission checks it with the bound
/// catalog. A segment tampered to LcDuplex -> 1 x Mpo8 (1 pair vs 4) is
/// refused by both.
#[test]
fn non_conserving_schedule_is_refused_at_reload_and_view_admission() {
    let directory = heterogeneous_project(|specs| {
        for terminal in component(specs, "het.panel.v1")["terminals"]
            .as_array_mut()
            .unwrap()
        {
            if terminal["id"].as_str().unwrap().starts_with('b') {
                terminal["connector"] = json!("Sn");
            }
        }
        let fiber = component(specs, "het.fiber.v1");
        for terminal in fiber["terminals"].as_array_mut().unwrap() {
            terminal["connector"] = json!("Sn");
        }
        for terminal in component(specs, "het.server.v1")["terminals"]
            .as_array_mut()
            .unwrap()
        {
            terminal["connector"] = json!("Sn");
        }
    });
    let compiled = compile(&directory).unwrap_or_else(|error| panic!("{error:#}"));
    let tamper = |fabric: &mut fabric_model::FabricDef| {
        let Some(fabric_model::schema::WiringPattern::Structured(
            fabric_model::schema::WiringPatternStructured::Schedule { segments, .. },
        )) = fabric.panels[0].wiring.as_mut()
        else {
            panic!("scheduled panel")
        };
        assert_eq!(segments[1].back_positions, 1);
        segments[1].front_connector = "LcDuplex".into();
        segments[1].back_connector = "Mpo8".into();
    };

    let mut fabric = compiled.fabric.clone();
    tamper(&mut fabric);

    let copy = compiled.clone_archive();
    {
        let db =
            rusqlite::Connection::open(copy.path().join(fabric_engine::model_store::MODEL_FILE))
                .unwrap();
        let mut forged = compiled.component_specifications["het.panel.v1"].clone();
        forged["terminals"][12]["connector"] = json!("Mpo8");
        db.execute(
            "UPDATE component_specification SET value = ?1 WHERE id = 'het.panel.v1'",
            [forged.to_string()],
        )
        .unwrap();
    }
    crate::phys::reseal(copy.path());
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(copy.path()).unwrap();
    assert!(fabric_engine::model_store::physical::load_primary(&db).is_err());

    let catalog =
        fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin().unwrap();
    let root = fabric_trust::validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &catalog,
        fabric_model::Unverified::new(
            fabric.clone(),
            fabric_model::Provenance::with_source("panel-conservation-test", "fabric"),
        ),
    )
    .unwrap_or_else(|error| panic!("{error}"));
    let view = fabric_engine::materialization::materialize(&fabric, Default::default())
        .unwrap_or_else(|error| panic!("{error:#}"));
    let error = fabric_trust::validate_materialized_view(
        &root,
        fabric_model::Unverified::new(
            view,
            fabric_model::Provenance::with_source("panel-conservation-test", "view"),
        ),
    )
    .expect_err("a non-conserving schedule must not be admitted")
    .to_string();
    assert!(error.contains("does not conserve active pairs"), "{error}");
}
