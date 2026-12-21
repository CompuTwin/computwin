#![cfg(feature = "verilog")]
//! Explicit logical roles remain separate from physical placement and survive reopen.
use crate::phys;
use fabric_engine::model_store::{physical, MODEL_FILE};
use fabric_graph::EdgeSink;
use fabric_model::{
    optical::ConstraintMode,
    schema::NodeKind,
    topology_scope::{physical_row_owner, topology_scope_owner, TopologyScopeRole},
    GraphHierarchyIndex,
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::Path};

fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    let mut specs: Value =
        serde_json::from_slice(&fs::read(fixture.join("devices.json")).unwrap()).unwrap();
    for (id, kind, role) in [
        ("physical", "row", None),
        ("rack", "rack", None),
        ("vertex", "topology_scope", Some("hypercube_node")),
        ("group", "topology_scope", Some("dragonfly_group")),
        ("torus", "topology_scope", Some("torus_node")),
        ("outer", "topology_scope", Some("torus_group")),
    ] {
        let mut spec = json!({"id":id,"kind":kind,"revision":"1","source":{"title":"Scope fixture","reference":"fixture","revision":"1"}});
        if let Some(role) = role {
            spec["topology_scope"] = json!(role);
        }
        specs["components"].as_array_mut().unwrap().push(spec);
    }
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(
        dir.path().join("design.json"),
        json!({"format":"computwin.design.v1","top":"design","sources":["design.v"],"specifications":["devices.json"],"constraints":[]}).to_string(),
    )
    .unwrap();
    let source = fs::read_to_string(fixture.join("design.v"))
        .unwrap()
        .replace("module design;", "(* rt_spec=\"rack\" *) module rack;");
    fs::write(
        dir.path().join("design.v"),
        format!(
            r#"{source}
(* rt_spec="vertex" *) module vertex; rack payload(); endmodule
(* rt_spec="physical" *) module physical; vertex ROW_9(); endmodule
(* rt_spec="group" *) module logical_group; rack payload(); endmodule
(* rt_spec="torus" *) module torus; rack payload(); endmodule
(* rt_spec="outer" *) module outer; torus child(); endmodule
module design; physical NODE_9(); logical_group ROW_77(); outer nested(); endmodule
"#
        ),
    )
    .unwrap();
    dir
}

#[test]
fn exact_authored_roles_keep_physical_rows_distinct_after_source_free_reopen() {
    let dir = project();
    let compiled = phys::build(&dir.path().join("design.v")).unwrap();
    let expected = BTreeMap::from([
        ("NODE_9/ROW_9".into(), TopologyScopeRole::HypercubeNode),
        ("ROW_77".into(), TopologyScopeRole::DragonflyGroup),
        ("nested".into(), TopologyScopeRole::TorusGroup),
        ("nested/child".into(), TopologyScopeRole::TorusNode),
    ]);
    assert_eq!(compiled.fabric.topology_scopes, expected);
    drop(dir);
    let (_stored, reopened) = compiled.reopen().unwrap();
    assert_eq!(reopened.fabric.topology_scopes, expected);
    let hierarchy = GraphHierarchyIndex::build(&reopened.fabric.graph_hierarchy).unwrap();
    for (path, role) in &expected {
        assert_eq!(hierarchy.node(path).unwrap().kind, NodeKind::TopologyScope);
        let child = if path == "nested" {
            "nested/child/payload".into()
        } else {
            format!("{path}/payload")
        };
        assert_eq!(
            topology_scope_owner(&hierarchy, &expected, &child, *role)
                .unwrap()
                .unwrap()
                .path,
            *path
        );
    }
    for rack in &reopened.fabric.racks {
        let expected_row = (rack.id == "NODE_9/ROW_9/payload").then_some("NODE_9");
        assert_eq!(rack.row.as_deref(), expected_row);
        assert_eq!(
            physical_row_owner(&hierarchy, &expected, &rack.id)
                .unwrap()
                .map(|r| r.path.as_str()),
            expected_row
        );
    }
    let view =
        fabric_engine::materialization::materialize(&reopened.fabric, Default::default()).unwrap();
    assert!(fabric_trust::validate_materialized(&reopened.fabric, &view).is_empty());
    let output = tempfile::tempdir().unwrap();
    let fabric = &reopened.fabric;
    let count = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let mut builder = fabric_graph::GraphBuilder::new_with_exact_lowering_capacity(
        output.path(),
        fabric_graph::TopologyMetadata {
            name: fabric.name.clone(),
            num_vertices: count.num_vertices,
            estimated_edges: count.num_edges,
        },
        count.num_cables,
    )
    .unwrap();
    fabric_engine::lower_fabric_to_graph(
        fabric,
        fabric_engine::native_reachability_scope_contract(fabric).unwrap(),
        &mut builder,
    )
    .unwrap();
    builder.finish().unwrap();
    let graph = fabric_graph::FabricGraph::open(output.path()).unwrap();
    use fabric_graph::{HierarchyKind, HierarchyNodeId};
    for (path, kind, parent) in [
        ("NODE_9", HierarchyKind::Row, None),
        ("NODE_9/ROW_9", HierarchyKind::HypercubeNode, Some("NODE_9")),
        ("ROW_77", HierarchyKind::DragonflyGroup, None),
        ("nested", HierarchyKind::TorusGroup, None),
        ("nested/child", HierarchyKind::TorusNode, Some("nested")),
    ] {
        let node = graph
            .hierarchy_node(HierarchyNodeId::from_stable_name(path))
            .unwrap()
            .unwrap();
        assert_eq!(node.kind(), kind);
        assert_eq!(
            node.parent().map(|p| p.id()),
            parent.map(HierarchyNodeId::from_stable_name)
        );
    }
}

#[test]
fn persisted_scope_relation_rejects_reencoded_role_kind_parent_and_owner_forgeries() {
    let dir = project();
    let entry = dir.path().join("design.v");
    let pristine = phys::build(&entry).unwrap();
    for mutation in 0..6 {
        let copy = pristine.clone_archive();
        {
            let db = rusqlite::Connection::open(copy.path().join(MODEL_FILE)).unwrap();
            match mutation {
                0 => {
                    db.execute(
                        "DELETE FROM physical_fact WHERE collection = 'topology_scopes' AND value LIKE '%hypercube_node%'",
                        [],
                    )
                    .unwrap();
                }
                1 => {
                    db.execute(
                        "UPDATE physical_fact SET value = replace(value, 'hypercube_node', 'torus_node') WHERE collection = 'topology_scopes'",
                        [],
                    )
                    .unwrap();
                }
                2 => {
                    let term: u32 = db
                        .query_row(
                            "SELECT term FROM physical_fact WHERE collection = 'graph_hierarchy' LIMIT 1",
                            [],
                            |r| r.get(0),
                        )
                        .unwrap();
                    db.execute(
                        "INSERT INTO physical_fact VALUES (?1, 'topology_scopes', 'NODE_9', '\"hypercube_node\"')",
                        [term],
                    )
                    .unwrap();
                }
                3 => {
                    db.execute(
                        "UPDATE physical_fact SET value = replace(value, 'topology_scope', 'row') WHERE collection = 'graph_hierarchy' AND value LIKE '%ROW_9%'",
                        [],
                    )
                    .unwrap();
                    db.execute(
                        "DELETE FROM physical_fact WHERE collection = 'topology_scopes' AND value LIKE '%hypercube_node%'",
                        [],
                    )
                    .unwrap();
                }
                4 => {
                    let changed = db
                        .execute(
                            "UPDATE physical_fact SET value = json_set(value, '$.parent_path', 'ROW_77') WHERE collection = 'graph_hierarchy' AND value LIKE '%payload%'",
                            [],
                        )
                        .unwrap();
                    assert!(changed > 0);
                }
                5 => {
                    db.execute(
                        "UPDATE physical_fact SET value = json_set(value, '$.row', 'NODE_9/ROW_9') WHERE collection = 'racks'",
                        [],
                    )
                    .unwrap();
                }
                _ => unreachable!(),
            }
        }
        assert!(
            physical::open_archive(copy.path()).is_err(),
            "unresealed forgery {mutation}"
        );
        let forged_seal = phys::reseal(copy.path());
        let loaded = physical::open_archive(copy.path())
            .and_then(|(_, db)| physical::load_for_graph(&db))
            .and_then(|s| s.flat_view());
        if loaded.is_ok() {
            let replay = tempfile::tempdir().unwrap();
            assert!(
                physical::rebuild_matching(
                    &entry,
                    replay.path(),
                    ConstraintMode::Strict,
                    &forged_seal
                )
                .is_err(),
                "resealed forgery {mutation}"
            );
        }
    }
}

#[test]
fn logical_scopes_reject_rack_device_and_tray_parents() {
    for parent_kind in ["rack", "computer", "tray"] {
        let dir = project();
        let design = dir.path().join("design.v");
        let source = fs::read_to_string(&design).unwrap();
        fs::write(
            &design,
            source.replace(
                "fiber cable(.a(left_end), .b(right_end));",
                "fiber cable(.a(left_end), .b(right_end)); forbidden_holder holder();",
            ) + "\n(* rt_spec=\"forbidden\" *) module forbidden_holder; empty_scope wrong(); endmodule\n(* rt_spec=\"group\" *) module empty_scope; endmodule\n",
        )
        .unwrap();
        let path = dir.path().join("devices.json");
        let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        specs["components"].as_array_mut().unwrap().push(json!({"id":"forbidden","kind":parent_kind,"revision":"1","source":{"title":"Parent negative","reference":"fixture","revision":"1"}}));
        fs::write(path, specs.to_string()).unwrap();
        let error = phys::build(&design).err().unwrap();
        assert!(
            format!("{error:#}").contains("incompatible parent"),
            "{parent_kind}: {error:#}"
        );
    }
}

#[test]
fn persisted_scope_specifications_require_semantic_agreement_after_rehashing() {
    use sha2::{Digest, Sha256};
    let dir = project();
    let entry = dir.path().join("design.v");
    let pristine = phys::build(&entry).unwrap();
    for role in [Some("torus_node"), None] {
        let copy = pristine.clone_archive();
        let old_id = pristine.component_ids["NODE_9/ROW_9"].clone();
        let reference = pristine.component_bindings[&old_id].clone();
        let specification_id = reference["specification_id"].as_str().unwrap();
        let mut specification = pristine.component_specifications[specification_id].clone();
        if let Some(role) = role {
            specification["topology_scope"] = json!(role);
        } else {
            specification
                .as_object_mut()
                .unwrap()
                .remove("topology_scope");
        }
        let mut hash = Sha256::new();
        hash.update(b"computwin.complete-binding.v1\0");
        hash.update(serde_json::to_vec(&json!([specification, reference])).unwrap());
        let new_id = format!("sha256:{:x}", hash.finalize());
        {
            let db = rusqlite::Connection::open(copy.path().join(MODEL_FILE)).unwrap();
            db.execute(
                "UPDATE component_specification SET value = ?1 WHERE id = ?2",
                rusqlite::params![specification.to_string(), specification_id],
            )
            .unwrap();
            db.execute(
                "UPDATE component_binding SET id = ?1 WHERE id = ?2",
                rusqlite::params![new_id, old_id],
            )
            .unwrap();
            db.execute(
                "UPDATE installed_component SET binding = ?1 WHERE binding = ?2",
                rusqlite::params![new_id, old_id],
            )
            .unwrap();
        }
        assert!(physical::open_archive(copy.path()).is_err());
        let forged_seal = phys::reseal(copy.path());
        let loaded = physical::open_archive(copy.path())
            .and_then(|(_, db)| physical::load_for_graph(&db))
            .and_then(|s| s.flat_view());
        if let Err(error) = &loaded {
            let message = format!("{error:#}");
            assert!(
                !message.contains("identity/content mismatch"),
                "test must reach semantic admission: {message}"
            );
        } else {
            let replay = tempfile::tempdir().unwrap();
            assert!(
                physical::rebuild_matching(
                    &entry,
                    replay.path(),
                    ConstraintMode::Strict,
                    &forged_seal
                )
                .is_err(),
                "rehashed specification forgery {role:?} must be rejected against sources"
            );
        }
    }
}
