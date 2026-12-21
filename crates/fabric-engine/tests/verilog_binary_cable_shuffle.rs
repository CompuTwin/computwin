#![cfg(feature = "verilog")]
use fabric_graph::EdgeSink;
use serde_json::Value;
use std::{collections::BTreeSet, fs, path::Path};

fn project(mapped: bool) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/binary-cable-shuffle");
    for name in ["design.v", "design.json", "devices.json"] {
        fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }

    if !mapped {
        let path = dir.path().join("devices.json");
        let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        specs["components"][1]["cable"]
            .as_object_mut()
            .unwrap()
            .remove("position_map");
        fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
    }
    dir
}

fn exact_pairs(fabric: &fabric_model::FabricDef, mapped: bool) {
    let actual: BTreeSet<_> = fabric
        .connections
        .iter()
        .map(|c| {
            let endpoints: BTreeSet<_> = [c.src_path.clone(), c.dst_path.clone()]
                .into_iter()
                .collect();
            (endpoints, c.segment_cable_ids.clone())
        })
        .collect();
    let mut expected = BTreeSet::new();
    // Independent literal oracle: P and its inverse; endpoint spelling deliberately
    // disagrees with the part's nonlexical physical face order.
    let forward = if mapped {
        [(0, 1), (1, 2), (2, 0), (3, 3)]
    } else {
        [(0, 0), (1, 1), (2, 2), (3, 3)]
    };
    let reverse = if mapped {
        [(0, 2), (1, 0), (2, 1), (3, 3)]
    } else {
        [(0, 0), (1, 1), (2, 2), (3, 3)]
    };
    for (instance, owner, pairs) in [
        ("first", "z_first", forward),
        ("second", "a_second", reverse),
    ] {
        for (left, right) in pairs {
            expected.insert((
                [
                    format!("left_{instance}/l{left}"),
                    format!("right_{instance}/l{right}"),
                ]
                .into_iter()
                .collect(),
                vec![owner.to_string()],
            ));
        }
    }
    assert_eq!(actual, expected);
    assert!(fabric.cable_assemblies.is_empty());
}

#[test]
fn unmapped_binary_cable_identity_control() {
    let dir = project(false);
    let model = crate::phys::build(&dir.path().join("design.v")).unwrap();
    exact_pairs(&model.fabric, false);
    drop(dir);
    let (_stored, reopened) = model.reopen().unwrap();
    exact_pairs(&reopened.fabric, false);
}

#[test]
fn fixed_binary_shuffle_part_reuses_exact_positions_and_reverses_by_attachment() {
    let dir = project(true);
    let model = crate::phys::build(&dir.path().join("design.v"))
        .expect("fixed binary position_map must be admitted and compiled");
    exact_pairs(&model.fabric, true);
    exact_physical_maps(&model.fabric);
    assert_eq!(
        model.components["z_first"].specification,
        model.components["a_second"].specification
    );
    drop(dir);
    let (_stored, reopened) = model.reopen().unwrap();
    exact_pairs(&reopened.fabric, true);
    exact_physical_maps(&reopened.fabric);
}

fn exact_physical_maps(fabric: &fabric_model::FabricDef) {
    use fabric_engine::physical_routes::{
        diagnose_physical_route_from_connector, diagnose_physical_routes, PhysicalRouteSegment,
    };
    let maps = &fabric.binary_cable_position_maps;
    assert_eq!(
        maps.keys().map(String::as_str).collect::<Vec<_>>(),
        vec!["a_second", "z_first"]
    );
    let index = diagnose_physical_routes(std::sync::Arc::new(fabric.clone())).unwrap();
    for owner in ["a_second", "z_first"] {
        let map = &maps[owner];
        assert_eq!(map.specification_id, "fixture.binary_cycle.v1");
        assert_eq!(map.specification_revision, "1");
        assert_eq!(map.connector_a.to_string(), format!("{owner}/zeta"));
        assert_eq!(map.connector_b.to_string(), format!("{owner}/alpha"));
        assert_eq!(
            map.strands
                .iter()
                .map(|s| (s.a.position, s.b.position))
                .collect::<Vec<_>>(),
            vec![
                (0, 1),
                (1, 2),
                (2, 0),
                (3, 3),
                (4, 5),
                (5, 6),
                (6, 4),
                (7, 7)
            ]
        );
        for (start, forward) in [(&map.connector_a, true), (&map.connector_b, false)] {
            for (lane, destination) in if forward {
                [(0, 1), (1, 2), (2, 0), (3, 3)]
            } else {
                [(0, 2), (1, 0), (2, 1), (3, 3)]
            } {
                let route = diagnose_physical_route_from_connector(&index, start, lane, 4).unwrap();
                let [PhysicalRouteSegment::Cable {
                    position_map: Some(evidence),
                    mate_key,
                    ..
                }] = route.route_for_diagnostic_rendering().segments.as_slice()
                else {
                    panic!("exact single mapped cable expected")
                };
                assert_eq!(mate_key, owner);
                assert_eq!((evidence.from_lane, evidence.to_lane), (lane, destination));
                assert_eq!(evidence.from_positions, [lane as u16, lane as u16 + 4]);
                assert_eq!(
                    evidence.to_positions,
                    [destination as u16, destination as u16 + 4]
                );
            }
        }
    }
    let view = fabric_engine::materialization::materialize(fabric, Default::default()).unwrap();
    assert_eq!(view.binary_cable_position_maps, *maps);
    assert_eq!(view.cables.len(), 2);
    assert_eq!(view.connectors.len(), 4);
    assert_eq!(view.strands.len(), 16);
    assert!(fabric_trust::validate_materialized(fabric, &view).is_empty());
    let mut changed = view.clone();
    changed.strands[0].end_b.position = 0;
    assert!(!fabric_trust::validate_materialized(fabric, &changed).is_empty());
    let mut changed = view;
    changed
        .binary_cable_position_maps
        .get_mut("z_first")
        .unwrap()
        .specification_revision = "2".into();
    assert!(!fabric_trust::validate_materialized(fabric, &changed).is_empty());
}

#[test]
fn graph_failure_ownership_stays_one_cable_for_all_exact_mapped_lanes() {
    let dir = project(true);
    let model = crate::phys::build(&dir.path().join("design.v")).unwrap();
    let out = tempfile::tempdir().unwrap();
    let fabric = &model.fabric;
    let cardinality = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let mut builder = fabric_graph::GraphBuilder::new_with_exact_lowering_capacity(
        out.path(),
        fabric_graph::TopologyMetadata {
            name: fabric.name.clone(),
            num_vertices: cardinality.num_vertices,
            estimated_edges: cardinality.num_edges,
        },
        cardinality.num_cables,
    )
    .unwrap();
    let scope = fabric_engine::native_reachability_scope_contract(fabric).unwrap();
    fabric_engine::lower_fabric_to_graph(fabric, scope, &mut builder).unwrap();
    builder.finish().unwrap();
    let graph = fabric_graph::FabricGraph::open(out.path()).unwrap();
    for (owner, instance, mapping) in [
        ("z_first", "first", [1, 2, 0, 3]),
        ("a_second", "second", [2, 0, 1, 3]),
    ] {
        let failed = graph.fail_cable_by_name(owner).unwrap();
        let actual: BTreeSet<_> = failed
            .edges
            .iter()
            .map(|edge| {
                let (a, b) = graph.edge(edge).unwrap().endpoints().unwrap();
                let mut ends = [a.id(), b.id()];
                ends.sort();
                ends
            })
            .collect();
        let expected: BTreeSet<_> = mapping
            .into_iter()
            .enumerate()
            .map(|(a, b)| {
                let mut ends = [
                    fabric_graph::VertexId::from_path(&format!("left_{instance}/l{a}")),
                    fabric_graph::VertexId::from_path(&format!("right_{instance}/l{b}")),
                ];
                ends.sort();
                ends
            })
            .collect();
        assert_eq!(actual, expected);
        assert_eq!(failed.edges.len(), 8);
    }
}

#[test]
fn explicit_identity_is_retained_and_source_strand_order_is_canonical() {
    let dir = project(true);
    let original = crate::phys::build(&dir.path().join("design.v")).unwrap();
    let path = dir.path().join("devices.json");
    let mut spec: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    spec["components"][1]["cable"]["position_map"]["strands"]
        .as_array_mut()
        .unwrap()
        .reverse();
    fs::write(&path, serde_json::to_vec(&spec).unwrap()).unwrap();
    let reordered = crate::phys::build(&dir.path().join("design.v")).unwrap();
    assert_eq!(
        original.fabric.binary_cable_position_maps,
        reordered.fabric.binary_cable_position_maps
    );
    exact_pairs(&reordered.fabric, true);
    for strand in spec["components"][1]["cable"]["position_map"]["strands"]
        .as_array_mut()
        .unwrap()
    {
        strand["b"]["position"] = strand["a"]["position"].clone();
    }
    fs::write(&path, serde_json::to_vec(&spec).unwrap()).unwrap();
    let identity = crate::phys::build(&dir.path().join("design.v")).unwrap();
    exact_pairs(&identity.fabric, false);
    assert_eq!(identity.fabric.binary_cable_position_maps.len(), 2);
    assert_eq!(
        fabric_engine::verilog_persistence::COMPONENT_ENCODING,
        "computwin.component-references.v1"
    );
    identity.assert_round_trip();
}

#[test]
fn persisted_binary_map_rederives_fixed_part_and_instance_facts() {
    let dir = project(true);
    let model = crate::phys::build(&dir.path().join("design.v")).unwrap();
    drop(dir);
    for mutation in ["revision", "owner", "missing", "end", "identity"] {
        let copy = model.clone_archive();
        {
            let db = rusqlite::Connection::open(
                copy.path().join(fabric_engine::model_store::MODEL_FILE),
            )
            .unwrap();
            match mutation {
                "revision" => {
                    let changed = db
                        .execute(
                            "UPDATE component_specification SET value = json_set(value, '$.revision', '2') WHERE value LIKE '%position_map%'",
                            [],
                        )
                        .unwrap();
                    assert!(changed > 0);
                }
                "owner" => {
                    let changed = db
                        .execute(
                            "UPDATE installed_component SET binding = 'sha256:0000' WHERE term = (SELECT term FROM physical_fact WHERE collection = 'cable_types' LIMIT 1)",
                            [],
                        )
                        .unwrap();
                    assert!(changed > 0);
                }
                "missing" => {
                    let changed = db
                        .execute(
                            "DELETE FROM physical_fact WHERE collection = 'cable_types'",
                            [],
                        )
                        .unwrap();
                    assert!(changed > 0);
                }
                "end" => {
                    let changed = db
                        .execute(
                            "UPDATE physical_fact SET value = replace(value, 'fiber', 'copper') WHERE collection = 'cable_types' AND value LIKE '%fiber%'",
                            [],
                        )
                        .unwrap();
                    assert!(changed > 0);
                }
                "identity" => {
                    let (term, key, raw): (i64, String, String) = db
                        .query_row(
                            "SELECT term, key, value FROM physical_fact WHERE collection = 'cable_types' LIMIT 1",
                            [],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                        )
                        .unwrap();
                    let mut map: Value = serde_json::from_str(&raw).unwrap();
                    map["binary_map"]
                        .as_object_mut()
                        .unwrap()
                        .insert("zz_tampered".to_owned(), serde_json::json!(true));
                    db.execute(
                        "UPDATE physical_fact SET value = ?1 WHERE term = ?2 AND collection = 'cable_types' AND key = ?3",
                        rusqlite::params![serde_json::to_string(&map).unwrap(), term, key],
                    )
                    .unwrap();
                }
                _ => unreachable!(),
            }
        }
        assert!(fabric_engine::model_store::physical::open_archive(copy.path()).is_err());
        crate::phys::reseal(copy.path());
        assert!(
            crate::phys::reopen_archive(copy.path()).is_err(),
            "{mutation}"
        );
    }
}

#[test]
fn a_connection_carrying_the_old_strands_key_is_rejected() {
    let dir = project(true);
    let model = crate::phys::build(&dir.path().join("design.v")).unwrap();
    let mut retained = serde_json::to_value(&model.fabric).unwrap();
    serde_json::from_value::<fabric_model::FabricDef>(retained.clone()).unwrap();
    for connection in retained["connections"].as_array_mut().unwrap() {
        let positions = connection
            .as_object_mut()
            .unwrap()
            .remove("positions")
            .unwrap();
        connection["strands"] = positions;
    }
    let error = serde_json::from_value::<fabric_model::FabricDef>(retained).unwrap_err();
    assert!(format!("{error:#}").contains("strands"), "{error:#}");
}

#[test]
fn hand_enumerated_noncommuting_binary_maps_compose_through_straight_panel() {
    use serde_json::json;
    for (first, second, reverse_second, expected, expected_middle) in [
        (
            [1, 2, 0, 3],
            [1, 2, 0, 3],
            false,
            [2, 0, 1, 3],
            [1, 2, 0, 3],
        ),
        ([1, 2, 0, 3], [1, 2, 0, 3], true, [0, 1, 2, 3], [1, 2, 0, 3]),
        (
            [1, 2, 0, 3],
            [2, 1, 0, 3],
            false,
            [1, 0, 2, 3],
            [1, 2, 0, 3],
        ),
        (
            [2, 1, 0, 3],
            [1, 2, 0, 3],
            false,
            [0, 2, 1, 3],
            [2, 1, 0, 3],
        ),
    ] {
        let directory = project(true);
        let path = directory.path().join("devices.json");
        let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let mut second_part = specs["components"][1].clone();
        second_part["id"] = json!("fixture.second-fixed-part.v1");
        for (part, permutation) in [
            (&mut specs["components"][1], first),
            (&mut second_part, second),
        ] {
            for (position, strand) in part["cable"]["position_map"]["strands"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .enumerate()
            {
                strand["b"]["position"] = json!(permutation[position % 4] + 4 * (position / 4));
            }
        }
        let mut panel = specs["components"][1].clone();
        panel["id"] = json!("fixture.straight-mpo8-panel.v1");
        panel["kind"] = json!("panel");
        panel.as_object_mut().unwrap().remove("cable");
        panel.as_object_mut().unwrap().remove("part_number");
        panel["facts"] = json!({"rack_units":{"value":{"literal":1},"unit":"rack_units"}});
        panel["panel"] = json!({"front":["zeta0","zeta1","zeta2","zeta3"],"back":["alpha0","alpha1","alpha2","alpha3"],"wiring":"straight_through","strand_continuity":"identity","signal_model":"transparent"});
        specs["components"].as_array_mut().unwrap().extend([second_part,panel,json!({"id":"fixture.map-rack.v1","revision":"1","kind":"rack","source":{"title":"Configured test rack","reference":"fixture","revision":"1"},"facts":{"rack_units":{"value":{"literal":42},"unit":"rack_units"}}})]);
        fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
        let second_attachment = if reverse_second {
            ".alpha(middle_b),.zeta(right_face)"
        } else {
            ".zeta(middle_b),.alpha(right_face)"
        };
        fs::write(directory.path().join("design.v"),format!(r#"
(* blackbox,rt_spec="fixture.binary_face.v1" *) module face(inout wire [3:0] f0); endmodule
(* blackbox,rt_spec="fixture.binary_cycle.v1" *) module first_part(inout wire [3:0] zeta,alpha); endmodule
(* blackbox,rt_spec="fixture.second-fixed-part.v1" *) module second_part(inout wire [3:0] zeta,alpha); endmodule
(* blackbox,rt_spec="fixture.straight-mpo8-panel.v1" *) module panel(inout wire [3:0] zeta,alpha); endmodule
(* rt_spec="fixture.map-rack.v1" *) module rack;
 wire [3:0] left_face,middle_a,middle_b,right_face;
 face left(.f0(left_face));face right(.f0(right_face));
 first_part first(.zeta(left_face),.alpha(middle_a));
 panel straight(.zeta(middle_a),.alpha(middle_b));
 second_part second({second_attachment});
endmodule
module design; rack rack(); endmodule
"#)).unwrap();
        let model = crate::phys::build(&directory.path().join("design.v")).unwrap();
        let actual: BTreeSet<_> = model
            .fabric
            .connections
            .iter()
            .map(|c| {
                [c.src_path.clone(), c.dst_path.clone()]
                    .into_iter()
                    .collect::<BTreeSet<_>>()
            })
            .collect();
        let expected_pairs: BTreeSet<_> = expected
            .iter()
            .enumerate()
            .map(|(left, right)| {
                [format!("rack/left/l{left}"), format!("rack/right/l{right}")]
                    .into_iter()
                    .collect::<BTreeSet<_>>()
            })
            .collect();
        assert_eq!(actual, expected_pairs);
        let index = fabric_engine::physical_routes::diagnose_physical_routes(std::sync::Arc::new(
            model.fabric.clone(),
        ))
        .unwrap();
        for (lane, (&middle, &destination)) in expected_middle.iter().zip(&expected).enumerate() {
            let start = fabric_model::connector_id::ConnectorId::Opaque("rack/first/zeta".into());
            let route = fabric_engine::physical_routes::diagnose_physical_route_from_connector(
                &index,
                &start,
                lane as u32,
                4,
            )
            .unwrap();
            let route = route.route_for_diagnostic_rendering();
            assert_eq!(route.end_port, format!("rack/right/l{destination}"));
            use fabric_engine::physical_routes::PhysicalRouteSegment;
            let [PhysicalRouteSegment::Cable {
                position_map: Some(a),
                mate_key: first,
                ..
            }, PhysicalRouteSegment::PanelCross { .. }, PhysicalRouteSegment::Cable {
                position_map: Some(b),
                mate_key: second,
                ..
            }] = route.segments.as_slice()
            else {
                panic!("expected cable-panel-cable route")
            };
            assert_eq!(
                (first.as_str(), second.as_str()),
                ("rack/first", "rack/second")
            );
            assert_eq!(
                (a.from_lane, a.to_lane, b.from_lane, b.to_lane),
                (
                    lane as u32,
                    middle as u32,
                    middle as u32,
                    destination as u32
                )
            );
        }
        drop(directory);
        let (_stored, reopened) = model.reopen().unwrap();
        assert_eq!(
            model.fabric.binary_cable_position_maps,
            reopened.fabric.binary_cable_position_maps
        );
    }
}

fn edit_design(dir: &tempfile::TempDir, from: &str, to: &str) {
    let path = dir.path().join("design.v");
    let text = fs::read_to_string(&path).unwrap();
    assert_eq!(text.matches(from).count(), 1, "fixture edit {from:?}");
    fs::write(path, text.replace(from, to)).unwrap();
}

/// An instance cannot select another part or invent a pin map, and renaming
/// the instances or reordering their declarations leaves the manufactured
/// lane map (hand-enumerated: `[1,2,0,3]` from the `zeta` end, its inverse
/// `[2,0,1,3]` from the `alpha` end) unchanged.
#[test]
fn binary_cable_instance_overrides_fail_closed_and_renames_keep_the_map() {
    for (case, to, expected) in [
        (
            "instance part selection",
            "(* rt_spec = \"fixture.binary_face.v1\" *) cycle z_first(",
            "rt_spec is a module attribute; instance z_first cannot select or override a part",
        ),
        (
            "invented position map",
            "(* rt_position_map = \"identity\" *) cycle z_first(",
            "unknown physical attribute rt_position_map",
        ),
    ] {
        let dir = project(true);
        edit_design(&dir, "cycle z_first(", to);
        let error = match crate::phys::build(&dir.path().join("design.v")) {
            Ok(_) => panic!("{case} must reject"),
            Err(error) => format!("{error:#}"),
        };
        assert!(error.contains(expected), "{case}: {error}");
    }

    let dir = project(true);
    edit_design(&dir, "cycle z_first(", "cycle a_first(");
    edit_design(&dir, "cycle a_second(", "cycle z_second(");
    // Declaration order: the second instance is declared before the first.
    let path = dir.path().join("design.v");
    let text = fs::read_to_string(&path).unwrap();
    let first = " cycle a_first(.zeta(first_left), .alpha(first_right));\n";
    let second = " cycle z_second(.alpha(second_left), .zeta(second_right));\n";
    assert!(text.contains(&format!("{first}{second}")));
    fs::write(
        &path,
        text.replace(&format!("{first}{second}"), &format!("{second}{first}")),
    )
    .unwrap();
    let model = crate::phys::build(&path).unwrap();
    let actual: BTreeSet<_> = model
        .fabric
        .connections
        .iter()
        .map(|c| {
            (
                [c.src_path.clone(), c.dst_path.clone()]
                    .into_iter()
                    .collect::<BTreeSet<_>>(),
                c.segment_cable_ids.clone(),
            )
        })
        .collect();
    let mut expected = BTreeSet::new();
    for (instance, owner, pairs) in [
        ("first", "a_first", [(0, 1), (1, 2), (2, 0), (3, 3)]),
        ("second", "z_second", [(0, 2), (1, 0), (2, 1), (3, 3)]),
    ] {
        for (left, right) in pairs {
            expected.insert((
                [
                    format!("left_{instance}/l{left}"),
                    format!("right_{instance}/l{right}"),
                ]
                .into_iter()
                .collect::<BTreeSet<_>>(),
                vec![owner.to_string()],
            ));
        }
    }
    assert_eq!(actual, expected);
    let maps = &model.fabric.binary_cable_position_maps;
    assert_eq!(
        maps.keys().map(String::as_str).collect::<Vec<_>>(),
        vec!["a_first", "z_second"]
    );
    for map in maps.values() {
        assert_eq!(
            map.strands
                .iter()
                .map(|s| (s.a.position, s.b.position))
                .collect::<Vec<_>>(),
            vec![
                (0, 1),
                (1, 2),
                (2, 0),
                (3, 3),
                (4, 5),
                (5, 6),
                (6, 4),
                (7, 7)
            ]
        );
    }
}
