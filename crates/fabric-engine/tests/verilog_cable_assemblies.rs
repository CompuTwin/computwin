#![cfg(feature = "verilog")]
//! RT-ARCH-105: native multi-ended cable harnesses lower to one typed cable
//! assembly without weakening binary mate keys.
//!
//! The fixture is illustrative, not a vendor product claim: one switch face
//! with an installed 400G optic exposes four 100G lanes on one MPO8 shell, and
//! a passive harness fans those lanes out to four LC-duplex servers. The
//! harness strand map is authored explicitly; the expected legs below are an
//! independent hand-written oracle from the canonical MPO8 active pairs
//! (lane j = positions j and j+4) and LC-duplex pair (positions 0 and 1).
use fabric_graph::EdgeSink;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;

const LIBRARY: &str = r#"
(* blackbox, rt_spec = "fixture.harness_leaf.v1" *)
module harness_leaf(inout wire [3:0] f0); endmodule
(* blackbox, rt_spec = "fixture.server100.v1" *)
module server100(inout wire uplink); endmodule
(* blackbox, rt_spec = "fixture.mpo8_lc4.v1" *)
module mpo8_lc4(inout wire [3:0] a, inout wire [3:0] b); endmodule
(* blackbox, rt_spec = "fixture.mpo12_lc6.v1" *)
module mpo12_lc6(inout wire [3:0] a, inout wire [3:0] b, inout wire [1:0] d); endmodule
(* blackbox, rt_spec = "fixture.leaf12.v1" *)
module leaf12(inout wire [3:0] f0); endmodule
"#;

const MPO8_DESIGN: &str = r#"
module design;
    wire [3:0] face, host;
    harness_leaf leaf(.f0(face));
    mpo8_lc4 harness(.a(face), .b(host));
    genvar i;
    generate for (i = 0; i < 4; i = i + 1) begin: hosts
        server100 server(.uplink(host[i]));
    end endgenerate
endmodule
"#;

/// MPO12 to six LC-duplex: twelve strands, four active lanes, two dark legs.
const MPO12_DESIGN: &str = r#"
module design;
    wire [3:0] face, host;
    leaf12 leaf(.f0(face));
    mpo12_lc6 harness(.a(face), .b(host));
    genvar i;
    generate for (i = 0; i < 4; i = i + 1) begin: hosts
        server100 server(.uplink(host[i]));
    end endgenerate
endmodule
"#;

fn source() -> Value {
    json!({"title": "Illustrative harness fixture", "reference": "fixture", "revision": "1"})
}

fn modes() -> Value {
    json!([{"id": "eth100", "protocol": "ethernet",
            "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 1}}])
}

fn interface(granularity: &str, terminals: &[String], required: bool) -> Value {
    json!({"direction": "inout", "granularity": granularity,
           "binding": {"kind": "fixed", "terminals": terminals}, "required": required})
}

fn names(prefix: &str, count: usize) -> Vec<String> {
    (0..count).map(|i| format!("{prefix}{i}")).collect()
}

fn leaf(id: &str, connector: &str) -> Value {
    let lanes = names("l", 4);
    json!({
        "id": id, "revision": "1", "kind": "switch", "switch_tier": "leaf",
        "source": source(),
        "interfaces": {"f0": interface("lane", &lanes, false)},
        "terminals": lanes.iter().enumerate().map(|(i, t)| json!({
            "id": t, "logical_index": i, "modes": ["eth100"], "connector": connector,
            "lane_group": "face0"})).collect::<Vec<_>>(),
        "lane_groups": [{"id": "face0", "terminals": lanes}],
        "modes": modes(),
        "port_capacity_partitions": [{
            "id": "cage0", "form_factor": "QSFP-DD", "capacity_bps": 400_000_000_000u64,
            "slices": lanes.iter().map(|t| json!({"terminal": t, "capacity_bps": 100_000_000_000u64})).collect::<Vec<_>>(),
            "lane_mapping_unknown": "fixture electrical lane map is not modeled"}],
        "transceivers": [{"id": "xcvr0", "partition": "cage0", "port_index": 0,
                          "catalog_ref": "fixture_400g_4x100g"}],
        "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}
    })
}

fn server() -> Value {
    json!({
        "id": "fixture.server100.v1", "revision": "1", "kind": "computer", "source": source(),
        "interfaces": {"uplink": interface("link", &["nic0".into()], true)},
        "terminals": [{"id": "nic0", "logical_index": 0, "modes": ["eth100"], "connector": "LcDuplex"}],
        "modes": modes(),
        "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}
    })
}

fn strand(a: (&str, u16), b: (&str, u16)) -> Value {
    json!({"a": {"terminal": a.0, "position": a.1}, "b": {"terminal": b.0, "position": b.1}})
}

/// Canonical MPO8 lane j occupies positions (j, j+4); LC pair is (0, 1).
fn mpo8_strands() -> Vec<Value> {
    let mut strands = Vec::new();
    for j in 0..4u16 {
        let branch = format!("b{j}");
        strands.push(strand(("a", j), (&branch, 0)));
        strands.push(strand(("a", j + 4), (&branch, 1)));
    }
    strands
}

/// Canonical MPO12 lane j occupies (j, j+8); positions 4..7 are unused and
/// continue as dark strands to d0 and d1.
fn mpo12_strands() -> Vec<Value> {
    let mut strands = Vec::new();
    for j in 0..4u16 {
        let branch = format!("b{j}");
        strands.push(strand(("a", j), (&branch, 0)));
        strands.push(strand(("a", j + 8), (&branch, 1)));
    }
    strands.push(strand(("a", 4), ("d0", 0)));
    strands.push(strand(("a", 5), ("d0", 1)));
    strands.push(strand(("a", 6), ("d1", 0)));
    strands.push(strand(("a", 7), ("d1", 1)));
    strands
}

fn harness(id: &str, common: &str, positions: u64, dark: usize, strands: Vec<Value>) -> Value {
    let lanes = names("a", 4);
    let branches = names("b", 4);
    let darks = names("d", dark);
    let mut terminals: Vec<Value> = lanes
        .iter()
        .map(|t| json!({"id": t, "modes": ["eth100"], "connector": common, "lane_group": "a"}))
        .collect();
    for t in branches.iter().chain(&darks) {
        terminals.push(json!({"id": t, "modes": ["eth100"], "connector": "LcDuplex"}));
    }
    let mut interfaces = json!({"a": interface("lane", &lanes, true),
                                "b": interface("link", &branches, true)});
    if dark > 0 {
        interfaces["d"] = interface("link", &darks, false);
    }
    json!({
        "id": id, "revision": "1", "kind": "cable", "source": source(),
        "part_number": "FIXTURE-HARNESS-1",
        "interfaces": interfaces,
        "terminals": terminals,
        "lane_groups": [{"id": "a", "terminals": lanes}],
        "breakouts": (0..4).map(|j| json!({"id": format!("leg{j}"),
            "upstream": format!("a{j}"), "downstream": [format!("b{j}")]})).collect::<Vec<_>>(),
        "modes": modes(),
        "cable": {"medium": "fiber", "positions": {"literal": positions},
                  "assembly": {"strands": strands}},
        "facts": {"length": {"value": {"literal": 3000}, "unit": "millimeters"}}
    })
}

fn specifications() -> Value {
    json!({"format": "computwin.specifications.v1", "components": [
        leaf("fixture.harness_leaf.v1", "Mpo8"),
        leaf("fixture.leaf12.v1", "Mpo12"),
        server(),
        harness("fixture.mpo8_lc4.v1", "Mpo8", 8, 0, mpo8_strands()),
        harness("fixture.mpo12_lc6.v1", "Mpo12", 12, 2, mpo12_strands()),
    ]})
}

fn component<'a>(specs: &'a mut Value, id: &str) -> &'a mut Value {
    specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["id"] == id)
        .unwrap()
}

fn compile(
    body: &str,
    change: impl FnOnce(&mut Value),
) -> anyhow::Result<crate::phys::PhysicalTestBuild> {
    compile_in(LIBRARY, body, change)
}

fn compile_in(
    library: &str,
    body: &str,
    change: impl FnOnce(&mut Value),
) -> anyhow::Result<crate::phys::PhysicalTestBuild> {
    let dir = tempfile::tempdir().unwrap();
    let mut specs = specifications();
    change(&mut specs);
    fabric_verilog::specification::SpecificationRegistry::from_json(&specs.to_string())
        .expect("fixture specification must load");
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(dir.path().join("design.v"), format!("{library}{body}")).unwrap();
    fs::write(
        dir.path().join("design.json"),
        json!({"format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
               "include_dirs": [], "library_dirs": [], "defines": {},
               "specifications": ["devices.json"], "constraints": [],
               "parameters": {}, "parameter_domains": {}, "objectives": []})
        .to_string(),
    )
    .unwrap();
    crate::phys::build(&dir.path().join("design.v"))
}

fn rejects(body: &str, change: impl FnOnce(&mut Value), expected: &str) {
    let error = match compile(body, change) {
        Ok(_) => panic!("native lowering accepted a harness that must reject: {expected}"),
        Err(error) => format!("{error:#}"),
    };
    assert!(
        error.contains(expected),
        "expected {expected:?}, got {error}"
    );
}

fn legs(model: &crate::phys::PhysicalTestBuild) -> BTreeSet<(String, String, Vec<String>)> {
    model
        .fabric
        .connections
        .iter()
        .map(|c| {
            (
                c.src_path.clone(),
                c.dst_path.clone(),
                c.segment_cable_ids.clone(),
            )
        })
        .collect()
}

fn expected_legs() -> BTreeSet<(String, String, Vec<String>)> {
    (0..4)
        .map(|j| {
            (
                format!("leaf/l{j}"),
                format!("hosts[{j}]/server/nic0"),
                vec!["harness".to_string()],
            )
        })
        .collect()
}

/// Every connector mate key still joins exactly two connector ends.
fn assert_binary_mate_keys(fabric: &fabric_model::FabricDef) {
    let mut groups = BTreeMap::<&str, usize>::new();
    for connector in &fabric.connectors {
        if let Some(key) = &connector.mate_key {
            *groups.entry(key).or_default() += 1;
        }
        assert_ne!(connector.authored_cable_id.as_deref(), Some("harness"));
        assert_ne!(connector.mate_key.as_deref(), Some("harness"));
    }
    assert!(groups.values().all(|n| *n == 2), "{groups:?}");
}

fn graph(fabric: &fabric_model::FabricDef) -> (tempfile::TempDir, fabric_graph::FabricGraph) {
    let dir = tempfile::tempdir().unwrap();
    let cardinality = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let mut builder = fabric_graph::GraphBuilder::new_with_exact_lowering_capacity(
        dir.path(),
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
    let graph = fabric_graph::FabricGraph::open(dir.path()).unwrap();
    (dir, graph)
}

#[test]
fn mpo8_harness_lowers_one_assembly_with_exact_legs_and_binary_mate_keys() {
    let model = compile(MPO8_DESIGN, |_| {})
        .unwrap_or_else(|error| panic!("a consistent harness must lower: {error:#}"));
    assert_eq!(legs(&model), expected_legs());
    assert!(model
        .fabric
        .connections
        .iter()
        .all(|c| c.positions == 2 && c.length_nm.unwrap().nm() == 3000000000));
    assert_binary_mate_keys(&model.fabric);
    let value = serde_json::to_value(&model.fabric).unwrap();
    let assemblies = value["cable_assemblies"].as_array().expect("one assembly");
    assert_eq!(assemblies.len(), 1);
    let assembly = &assemblies[0];
    assert_eq!(assembly["id"], "harness");
    assert_eq!(assembly["schema_version"], 1);
    assert_eq!(assembly["length_nm"], 3_000_000_000u64);
    assert_eq!(assembly["part"]["part_number"], "FIXTURE-HARNESS-1");
    let terminals: Vec<_> = assembly["terminals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            (
                t["id"].as_str().unwrap().to_owned(),
                t["role"].as_str().unwrap().to_owned(),
                t["connector_type"].as_str().unwrap().to_owned(),
                t["positions"].as_u64().unwrap(),
                t["termination"]["bind_port"].as_str().unwrap().to_owned(),
                t["termination"]["lane_ports"].clone(),
            )
        })
        .collect();
    let mut expected = vec![(
        "a".to_owned(),
        "common".to_owned(),
        "Mpo8".to_owned(),
        8,
        "leaf/l0".to_owned(),
        json!(["leaf/l0", "leaf/l1", "leaf/l2", "leaf/l3"]),
    )];
    for j in 0..4 {
        let port = format!("hosts[{j}]/server/nic0");
        expected.push((
            format!("b{j}"),
            "branch".into(),
            "LcDuplex".into(),
            2,
            port.clone(),
            json!([port]),
        ));
    }
    assert_eq!(terminals, expected);
    let mut strands: Vec<Value> = mpo8_strands();
    strands.sort_by_key(|s| s["a"]["position"].as_u64());
    assert_eq!(assembly["strands"], json!(strands));
    // One BOM identity per assembly: materialization counts it once, not per leg.
    let view =
        fabric_engine::materialization::materialize(&model.fabric, Default::default()).unwrap();
    let items: Vec<_> = view
        .bom
        .iter()
        .filter(|item| item.category == "cable_assembly")
        .collect();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].component, "harness");
    assert_eq!(items[0].part.qty, 1);
    assert!(view.cables.is_empty());
    assert_eq!(
        serde_json::to_value(&view).unwrap()["cable_assemblies"],
        value["cable_assemblies"]
    );
    // GraphIR: the assembly is one public segment; cutting it fails every leg once.
    let (_dir, graph) = graph(&model.fabric);
    let failed = graph.fail_cable_by_name("harness").unwrap();
    let ends: BTreeSet<_> = failed
        .edges
        .iter()
        .map(|edge| {
            let (a, b) = graph.edge(edge).unwrap().endpoints().unwrap();
            let mut ends = [a.id(), b.id()];
            ends.sort();
            ends
        })
        .collect();
    let oracle: BTreeSet<_> = (0..4)
        .map(|j| {
            let mut ends = [
                fabric_graph::VertexId::from_path(&format!("leaf/l{j}")),
                fabric_graph::VertexId::from_path(&format!("hosts[{j}]/server/nic0")),
            ];
            ends.sort();
            ends
        })
        .collect();
    assert_eq!(ends, oracle);
    assert_eq!(
        failed.edges.len(),
        8,
        "four two-strand legs fail exactly once"
    );
}

#[test]
fn harness_persisted_round_trip_is_exact_and_rejects_forgery() {
    use fabric_engine::model_store::{physical, MODEL_FILE};
    use fabric_engine::physical_routes::diagnose_physical_routes;
    use rusqlite::Connection;
    use std::sync::Arc;

    let model = compile(MPO8_DESIGN, |_| {}).unwrap();
    model.assert_round_trip();
    let base_fabric = serde_json::to_value(&model.fabric).unwrap();
    let catalog =
        fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin().unwrap();

    let forge_routes = |edit: &dyn Fn(&mut Value), expected: &str| {
        let mut forged = base_fabric.clone();
        edit(&mut forged);
        let forged_def: fabric_model::FabricDef = serde_json::from_value(forged).unwrap();
        let root_check = fabric_trust::validate_fabricdef_root(
            fabric_trust::FabricDefRootSource::Generated,
            &catalog,
            fabric_model::Unverified::new(
                forged_def.clone(),
                fabric_model::Provenance::with_source("harness-test", "fabric"),
            ),
        )
        .map_err(|e| e.to_string())
        .and_then(|_| diagnose_physical_routes(Arc::new(forged_def)).map_err(|e| format!("{e:#}")));
        let error = root_check
            .err()
            .expect("forged harness must fail validation");
        assert!(
            error.contains(expected),
            "expected {expected:?}, got {error}"
        );
    };
    forge_routes(
        &|fabric| {
            let strands = &mut fabric["cable_assemblies"][0]["strands"];
            let first = strands[0]["b"].clone();
            strands[0]["b"] = strands[1]["b"].clone();
            strands[1]["b"] = first;
        },
        "splits common active pair 0",
    );
    forge_routes(
        &|fabric| {
            let id = fabric["cable_assemblies"][0]["id"]
                .as_str()
                .unwrap()
                .to_owned();
            assert!(fabric["source_origins"]["cables"]
                .as_object_mut()
                .unwrap()
                .remove(&id)
                .is_some());
            fabric.as_object_mut().unwrap().remove("cable_assemblies");
        },
        "source port 'leaf/l0' has no exact physical connector",
    );
    forge_routes(
        &|fabric| {
            for connection in fabric["connections"].as_array_mut().unwrap() {
                if connection["dst_path"] == "hosts[0]/server/nic0" {
                    connection["dst_path"] = json!("hosts[1]/server/nic0");
                } else if connection["dst_path"] == "hosts[1]/server/nic0" {
                    connection["dst_path"] = json!("hosts[0]/server/nic0");
                }
            }
        },
        "is not an active pair carried by cable assembly harness",
    );
    forge_routes(
        &|fabric| {
            fabric["cable_assemblies"][0]["terminals"][1]["termination"] =
                json!({"state": "unterminated"});
        },
        "terminal b0 role Branch contradicts termination unterminated",
    );

    // Crossed b0 polarity in the persisted component_specification is rejected on reload.
    let copy = model.clone_archive();
    {
        let db = Connection::open(copy.path().join(MODEL_FILE)).unwrap();
        let mut forged_spec = model.component_specifications["fixture.mpo8_lc4.v1"].clone();
        let strands = &mut forged_spec["cable"]["assembly"]["strands"];
        let first = strands[0]["b"].clone();
        strands[0]["b"] = strands[1]["b"].clone();
        strands[1]["b"] = first;
        db.execute(
            "UPDATE component_specification SET value = ?1 WHERE id = 'fixture.mpo8_lc4.v1'",
            [forged_spec.to_string()],
        )
        .unwrap();
    }
    assert!(physical::open_archive(copy.path()).is_err());
    crate::phys::reseal(copy.path());
    let (_seal, db) = physical::open_archive(copy.path()).unwrap();
    assert!(physical::load_primary(&db).is_err());

    // Dropping cable_types from physical_fact is rejected by archive seal.
    let copy2 = model.clone_archive();
    {
        let db = Connection::open(copy2.path().join(MODEL_FILE)).unwrap();
        db.execute(
            "DELETE FROM physical_fact WHERE collection = 'cable_types'",
            [],
        )
        .unwrap();
    }
    assert!(physical::open_archive(copy2.path()).is_err());
}

#[test]
fn mpo12_to_six_lc_harness_keeps_twelve_positions_and_only_four_active_legs() {
    let model = compile(MPO12_DESIGN, |_| {})
        .unwrap_or_else(|error| panic!("the MPO12 harness must lower: {error:#}"));
    // Six LC branches but only four active pairs: never six optic lanes.
    assert_eq!(legs(&model), expected_legs());
    let value = serde_json::to_value(&model.fabric).unwrap();
    let assembly = &value["cable_assemblies"][0];
    let terminals = assembly["terminals"]
        .as_array()
        .expect("assembly terminals");
    assert_eq!(terminals.len(), 7);
    assert_eq!(assembly["strands"].as_array().unwrap().len(), 12);
    let positions: u64 = terminals
        .iter()
        .map(|t| t["positions"].as_u64().unwrap())
        .sum();
    assert_eq!(positions, 24, "12 common positions bijective with 6 x 2");
    for dark in ["d0", "d1"] {
        let terminal = terminals.iter().find(|t| t["id"] == dark).unwrap();
        assert_eq!(terminal["termination"], json!({"state": "unmated"}));
    }
    assert_binary_mate_keys(&model.fabric);
}

#[test]
fn harness_rejects_missing_ambiguous_and_nonconserving_strand_maps() {
    let edit = |change: fn(&mut Value)| {
        move |specs: &mut Value| change(&mut component(specs, "fixture.mpo8_lc4.v1")["cable"])
    };
    rejects(
        MPO8_DESIGN,
        edit(|cable| {
            cable.as_object_mut().unwrap().remove("assembly");
        }),
        "requires an explicit assembly strand map",
    );
    rejects(
        MPO8_DESIGN,
        edit(|cable| {
            cable["assembly"]["strands"].as_array_mut().unwrap().pop();
        }),
        "is not capacity conserving",
    );
    rejects(
        MPO8_DESIGN,
        edit(|cable| {
            cable["assembly"]["strands"][1]["a"]["position"] = json!(0);
        }),
        "belongs to more than one strand",
    );
    rejects(
        MPO8_DESIGN,
        edit(|cable| {
            cable["assembly"]["strands"][0]["b"]["position"] = json!(2);
        }),
        "exceeds 2 positions",
    );
    // Lane 0's Rx strand lands on another branch: the active pair is split.
    rejects(
        MPO8_DESIGN,
        edit(|cable| {
            let strands = cable["assembly"]["strands"].as_array_mut().unwrap();
            let b = strands[1]["b"].clone();
            strands[1]["b"] = strands[3]["b"].clone();
            strands[3]["b"] = b;
        }),
        "splits common active pair",
    );
    // A strand between two branches bypasses the common face.
    rejects(
        MPO8_DESIGN,
        edit(|cable| {
            let strands = cable["assembly"]["strands"].as_array_mut().unwrap();
            // Drop a0->b0:0 and a3->b3:0, then join b0:0 directly to b3:0.
            strands.remove(6);
            strands.remove(0);
            strands.push(json!({"a": {"terminal": "b0", "position": 0},
                                "b": {"terminal": "b3", "position": 0}}));
        }),
        "must join the common terminal",
    );
}

#[test]
fn harness_breakouts_must_equal_the_carried_legs() {
    // Strand map sends lane 0 to b1 and lane 1 to b0; breakouts still say 0->b0.
    rejects(
        MPO8_DESIGN,
        |specs| {
            let cable = &mut component(specs, "fixture.mpo8_lc4.v1")["cable"];
            for strand in cable["assembly"]["strands"].as_array_mut().unwrap() {
                let b = strand["b"]["terminal"].as_str().unwrap().to_owned();
                strand["b"]["terminal"] = json!(match b.as_str() {
                    "b0" => "b1",
                    "b1" => "b0",
                    other => other,
                });
            }
        },
        "disagree with the active legs",
    );
    // An active leg the strand map carries must also be declared.
    rejects(
        MPO8_DESIGN,
        |specs| {
            component(specs, "fixture.mpo8_lc4.v1")["breakouts"]
                .as_array_mut()
                .unwrap()
                .remove(3);
        },
        "disagree with the active legs",
    );
}

#[test]
fn harness_rejects_wrong_media_connector_and_composition() {
    // RT-ARCH-740: the specification itself refuses a medium with no
    // native mapping, before any harness lowering.
    let mut specs = specifications();
    component(&mut specs, "fixture.mpo8_lc4.v1")["cable"]["medium"] = json!("backplane");
    let error = fabric_verilog::specification::SpecificationRegistry::from_json(&specs.to_string())
        .expect_err("backplane is not a cable medium");
    assert!(
        error.0.contains("unknown variant `backplane`"),
        "{}",
        error.0
    );
    // RT-105 schema 2 admits direct-attach copper, but only on a connector
    // with a cited electrical contact list; an optical MPO8 has none.
    rejects(
        MPO8_DESIGN,
        |specs| {
            component(specs, "fixture.mpo8_lc4.v1")["cable"]["medium"] = json!("copper");
        },
        "electrical connector Mpo8 has no sourced contact catalog entry (citation gap)",
    );
    // An MPO12 harness common face cannot mate an MPO8 device face.
    rejects(
        &MPO8_DESIGN.replace("mpo8_lc4 harness", "mpo12_lc6 harness"),
        |_| {},
        "incompatible or missing connector",
    );
    rejects(
        MPO8_DESIGN,
        |specs| {
            component(specs, "fixture.mpo8_lc4.v1")["cable"]["positions"] = json!({"literal": 12});
        },
        "disagrees with common connector capacity",
    );
}

fn grouped_panel_common_face(patched: bool) -> anyhow::Result<crate::phys::PhysicalTestBuild> {
    grouped_panel_common_face_population(patched, false)
}

fn grouped_panel_common_face_population(
    patched: bool,
    sparse: bool,
) -> anyhow::Result<crate::phys::PhysicalTestBuild> {
    let wiring = if patched {
        "(* blackbox, rt_spec = \"fixture.lc_patch.v1\" *)\nmodule lc_patch(inout wire a, inout wire b); endmodule\n"
    } else {
        ""
    };
    let far = if patched {
        "        server100 far(.uplink(remote[i]));\n        lc_patch patch(.a(back[i]), .b(remote[i]));\n"
    } else {
        ""
    };
    let body = format!(
        r#"
(* blackbox, rt_spec = "fixture.mpo8_panel.v1" *)
module mpo8_panel(inout wire [3:0] front, inout wire [3:0] back); endmodule
{wiring}
module design;
    shuffle_rack rack();
endmodule
(* rt_spec = "fixture.rack.v1" *)
module shuffle_rack;
    wire [3:0] face, host, back, remote;
    mpo8_panel panel(.front(face), .back(back));
    mpo8_lc4 harness(.a(face), .b(host));
    genvar i;
    generate for (i = 0; i < 4; i = i + 1) begin: hosts
        server100 server(.uplink(host[i]));
{far}    end endgenerate
endmodule
"#
    );
    let body = if sparse {
        body.replace(
            "        server100 server(.uplink(host[i]));",
            "        if (i != 1) begin: populated\n        server100 server(.uplink(host[i]));",
        )
        .replace("    end endgenerate", "        end\n    end endgenerate")
    } else {
        body
    };
    let lanes = names("l", 4);
    let backs = names("k", 4);
    let mut terminals: Vec<Value> = lanes
        .iter()
        .enumerate()
        .map(|(i, t)| {
            json!({"id": t,
        "logical_index": i, "modes": ["eth100"], "connector": "Mpo8", "lane_group": "face0"})
        })
        .collect();
    for (i, t) in backs.iter().enumerate() {
        terminals.push(
            json!({"id": t, "logical_index": 4 + i, "modes": ["eth100"], "connector": "LcDuplex"}),
        );
    }
    let panel = json!({
        "id": "fixture.mpo8_panel.v1", "revision": "1", "kind": "panel", "source": source(),
        "interfaces": {"front": interface("lane", &lanes, false), "back": interface("link", &backs, false)},
        "terminals": terminals,
        "lane_groups": [{"id": "face0", "terminals": lanes}],
        "modes": modes(),
        "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}},
        "panel": {"front": lanes, "back": backs, "wiring": "straight_through",
                  "strand_continuity": "identity",
                  "row_layout": {"positions_per_row": 24, "row_height_u": 1},
                  "signal_model": "transparent"}
    });
    let patch = json!({"cable": {"medium": "fiber", "positions": {"literal": 2}},
        "facts": {"length": {"unit": "millimeters", "value": {"literal": 1000}}},
        "id": "fixture.lc_patch.v1", "interfaces": {"a": interface("link", &["a".into()], true),
        "b": interface("link", &["b".into()], true)}, "kind": "cable", "modes": modes(),
        "revision": "1", "source": source(),
        "terminals": [{"connector": "LcDuplex", "id": "a", "modes": ["eth100"]},
                      {"connector": "LcDuplex", "id": "b", "modes": ["eth100"]}]});
    compile(&body, |specs| {
        let components = specs["components"].as_array_mut().unwrap();
        components.push(panel);
        components.push(patch);
        components.push(
            json!({"facts": {"rack_units": {"unit": "rack_units", "value": {"literal": 42}}},
            "id": "fixture.rack.v1", "kind": "rack", "revision": "1", "source": source()}),
        );
    })
}

#[test]
fn grouped_panel_common_face_composes_exact_paths() {
    let model = grouped_panel_common_face(true).unwrap_or_else(|error| {
        panic!("valid grouped common-face handover must compile: {error:#}")
    });
    let actual: BTreeSet<_> = model
        .fabric
        .connections
        .iter()
        .map(|connection| {
            let mut owners = connection.segment_cable_ids.clone();
            let (src, dst) = if connection.src_path.contains("/server/") {
                (connection.src_path.clone(), connection.dst_path.clone())
            } else {
                owners.reverse();
                (connection.dst_path.clone(), connection.src_path.clone())
            };
            (src, dst, owners, connection.positions, connection.length_nm)
        })
        .collect();
    let expected: BTreeSet<_> = (0..4)
        .map(|i| {
            (
                format!("rack/hosts[{i}]/server/nic0"),
                format!("rack/hosts[{i}]/far/nic0"),
                vec!["rack/harness".to_owned(), format!("rack/hosts[{i}]/patch")],
                2,
                fabric_model::Length::from_cm(400),
            )
        })
        .collect();
    assert_eq!(model.fabric.connections.len(), 4);
    assert_eq!(actual, expected);
}

#[test]
fn grouped_panel_common_face_without_binary_remainder_is_rejected() {
    let error = format!("{:#}", grouped_panel_common_face(false).err().unwrap());
    assert!(
        error.contains("dangling passive cable path at rack/panel/k"),
        "{error}"
    );
}

#[test]
fn grouped_panel_common_face_preserves_sparse_lane_ordinals() {
    let model = grouped_panel_common_face_population(true, true).unwrap();
    assert_eq!(model.fabric.connections.len(), 3);
    let hops = fabric_model::cable_assembly::assembly_hops(
        &model.fabric,
        &fabric_model::breakout::CheckedConnectorCatalog::select_builtin().unwrap(),
    )
    .unwrap();
    let lanes: BTreeSet<_> = hops
        .values()
        .flatten()
        .map(|hop| {
            (
                hop.panel_face.as_str(),
                hop.panel_port.as_str(),
                hop.panel_lane,
            )
        })
        .collect();
    assert_eq!(
        lanes,
        BTreeSet::from([
            ("rack/panel/face0", "rack/panel/l0", 0),
            ("rack/panel/face0", "rack/panel/l2", 2),
            ("rack/panel/face0", "rack/panel/l3", 3),
        ])
    );
    for i in [0, 2, 3] {
        let host = format!("rack/hosts[{i}]/populated/server/nic0");
        let far = format!("rack/hosts[{i}]/populated/far/nic0");
        assert!(model
            .fabric
            .connections
            .iter()
            .any(|c| (c.src_path == host && c.dst_path == far)
                || (c.src_path == far && c.dst_path == host)));
    }
}

#[test]
fn grouped_panel_common_face_round_trips_and_rejects_forged_identity() {
    use fabric_engine::model_store::{physical, MODEL_FILE};
    use fabric_engine::physical_routes::diagnose_physical_routes;
    use rusqlite::Connection;
    use std::sync::Arc;

    let model = grouped_panel_common_face(true).unwrap();
    model.assert_round_trip();
    let base_fabric = serde_json::to_value(&model.fabric).unwrap();
    for variant in 0..4 {
        let mut forged = base_fabric.clone();
        let term = &mut forged["cable_assemblies"][0]["terminals"][0]["termination"];
        match variant {
            0 => term["bind_port"] = json!("rack/panel/k0"),
            1 => term["lane_ports"].as_array_mut().unwrap().swap(0, 1),
            2 => term["lane_ports"][1] = term["lane_ports"][0].clone(),
            _ => forged["connections"][0]["segment_cable_ids"]
                .as_array_mut()
                .unwrap()
                .reverse(),
        }
        let forged_def: fabric_model::FabricDef = serde_json::from_value(forged).unwrap();
        assert!(
            diagnose_physical_routes(Arc::new(forged_def.clone())).is_err()
                || fabric_engine::verilog_harness::validate_persisted(
                    &model.components,
                    &forged_def
                )
                .is_err(),
            "forged identity variant {variant} accepted"
        );
    }
    let copy = model.clone_archive();
    {
        let db = Connection::open(copy.path().join(MODEL_FILE)).unwrap();
        let changed = db
            .execute("DELETE FROM physical_fact WHERE collection = 'cables'", [])
            .unwrap();
        assert!(changed > 0);
    }
    assert!(physical::open_archive(copy.path()).is_err());
    crate::phys::reseal(copy.path());
    assert!(crate::phys::reopen_archive(copy.path()).is_err());

    let mut reversed = model.fabric.clone();
    for connection in &mut reversed.connections {
        std::mem::swap(&mut connection.src_path, &mut connection.dst_path);
        connection.segment_cable_ids.reverse();
    }
    diagnose_physical_routes(Arc::new(reversed)).unwrap();
}

/// LIBRARY with `harness_leaf` a composite switch over an inner
/// `fixture.leaf_asic.v1` network ASIC and `server100` a composite computer
/// over an inner `fixture.nic100.v1` NIC controller.
fn composite_library() -> String {
    let library = LIBRARY
        .replace(
            "(* blackbox, rt_spec = \"fixture.harness_leaf.v1\" *)\nmodule harness_leaf(inout wire [3:0] f0); endmodule",
            "(* blackbox, rt_spec = \"fixture.leaf_asic.v1\" *)\nmodule leaf_asic(inout wire [3:0] p); endmodule\n\
             (* rt_spec = \"fixture.harness_leaf.v1\" *)\nmodule harness_leaf(inout wire [3:0] f0); leaf_asic asic(.p(f0)); endmodule",
        )
        .replace(
            "(* blackbox, rt_spec = \"fixture.server100.v1\" *)\nmodule server100(inout wire uplink); endmodule",
            "(* blackbox, rt_spec = \"fixture.nic100.v1\" *)\nmodule nic100(inout wire p); endmodule\n\
             (* rt_spec = \"fixture.server100.v1\" *)\nmodule server100(inout wire uplink); nic100 nic(.p(uplink)); endmodule",
        );
    assert!(library.contains("leaf_asic asic") && library.contains("nic100 nic"));
    library
}

/// One chip with a link interface `p` over `terminals`, all on `connector`.
fn chip_specification(id: &str, kind: &str, terminals: &[String], connector: &str) -> Value {
    json!({
        "id": id, "revision": "1", "kind": kind, "source": source(),
        "interfaces": {"p": interface("link", terminals, false)},
        "terminals": terminals.iter().enumerate().map(|(i, t)| json!({
            "id": t, "logical_index": i, "modes": ["eth100"], "connector": connector}))
            .collect::<Vec<_>>(),
        "modes": modes(),
        "facts": {}
    })
}

/// Chip specifications for `composite_library`, and the exports from the
/// leaf and the server onto them. Chip terminals repeat the device connector.
fn composite_specifications(specs: &mut Value) {
    let chip = chip_specification;
    let components = specs["components"].as_array_mut().unwrap();
    components.push(chip(
        "fixture.leaf_asic.v1",
        "network_asic",
        &names("p", 4),
        "Mpo8",
    ));
    components.push(chip(
        "fixture.nic100.v1",
        "nic_controller",
        &names("p", 1),
        "LcDuplex",
    ));
    for (bit, terminal) in component(specs, "fixture.harness_leaf.v1")["terminals"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        terminal["export"] = json!({"instance": ["asic"], "interface": "p", "bit": bit});
    }
    component(specs, "fixture.server100.v1")["terminals"][0]["export"] =
        json!({"instance": ["nic"], "interface": "p", "bit": 0});
}

/// RT-ARCH-766 F13 (RT-ARCH-741 inner-chip box 1): a harness whose common
/// face mates a switch that exports its lanes from an inner network ASIC,
/// and whose legs mate computers that export their NIC from an inner NIC
/// controller, resolves every face to the exporting device. It lowers to
/// exactly the blackbox fixture's assembly and legs.
#[test]
fn harness_on_composite_leaf_and_servers_resolves_to_the_devices() {
    let control = compile(MPO8_DESIGN, |_| {}).unwrap();
    let model = compile_in(&composite_library(), MPO8_DESIGN, composite_specifications)
        .unwrap_or_else(|error| panic!("{error:#}"));
    assert_eq!(legs(&model), expected_legs());
    assert_eq!(
        serde_json::to_value(&model.fabric.cable_assemblies).unwrap(),
        serde_json::to_value(&control.fabric.cable_assemblies).unwrap()
    );
    let common = &model.fabric.cable_assemblies[0].terminals[0];
    let fabric_model::cable_assembly::AssemblyTermination::Mated {
        bind_port,
        lane_ports,
    } = &common.termination
    else {
        panic!("{common:?}")
    };
    assert_eq!(bind_port, "leaf/l0");
    assert!(lane_ports.iter().all(|port| !port.contains("/asic/")));
    fabric_engine::physical_routes::diagnose_physical_routes(std::sync::Arc::new(
        model.fabric.clone(),
    ))
    .unwrap_or_else(|error| panic!("{error}"));
}

/// RT-ARCH-766 F13 guard: a harness leg on a chip that no computer or switch
/// exports is still not a device or panel face.
#[test]
fn harness_face_on_unexported_chip_terminal_is_rejected() {
    let body = MPO8_DESIGN.replace(
        "server100 server(.uplink(host[i]));",
        "nic100 server(.p(host[i]));",
    );
    let library = format!(
        "{LIBRARY}(* blackbox, rt_spec = \"fixture.nic100.v1\" *)\nmodule nic100(inout wire p); endmodule\n"
    );
    let error = match compile_in(&library, &body, |specs| {
        let nic = chip_specification(
            "fixture.nic100.v1",
            "nic_controller",
            &names("p", 1),
            "LcDuplex",
        );
        specs["components"].as_array_mut().unwrap().push(nic);
    }) {
        Ok(_) => panic!("a leg on an unexported chip must be rejected"),
        Err(error) => format!("{error:#}"),
    };
    assert!(
        error.contains("hosts[0]/server/p0 is a NicController, not a device or panel face"),
        "{error}"
    );
}

/// RT-ARCH-741 (a Pico 2 tray as one switch): the trunk face is one lane group and one partition
/// on the switch, whose lanes are exported two to each of two chips. The harness mates the
/// switch's face, exactly as it mates the blackbox switch's: the same assembly and the same legs.
/// The common face is bound at the switch's first lane, which is the common-face row of
/// `cable_assembly_schedule.csv` (device `leaf`, port `leaf/l0`).
#[test]
fn harness_on_a_switch_whose_lanes_are_split_over_two_chips_resolves_to_the_switch() {
    let library = LIBRARY.replace(
        "(* blackbox, rt_spec = \"fixture.harness_leaf.v1\" *)\nmodule harness_leaf(inout wire [3:0] f0); endmodule",
        "(* blackbox, rt_spec = \"fixture.half_asic.v1\" *)\nmodule half_asic(inout wire [1:0] p); endmodule\n\
         (* rt_spec = \"fixture.harness_leaf.v1\" *)\nmodule harness_leaf(inout wire [3:0] f0);\n\
         half_asic h0(.p(f0[1:0])); half_asic h1(.p(f0[3:2])); endmodule",
    );
    assert!(library.contains("half_asic h1"));
    let control = compile(MPO8_DESIGN, |_| {}).unwrap();
    let model = compile_in(&library, MPO8_DESIGN, |specs| {
        specs["components"]
            .as_array_mut()
            .unwrap()
            .push(chip_specification(
                "fixture.half_asic.v1",
                "network_asic",
                &names("p", 2),
                "Mpo8",
            ));
        for (bit, terminal) in component(specs, "fixture.harness_leaf.v1")["terminals"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .enumerate()
        {
            terminal["export"] = json!({"instance": [format!("h{}", bit / 2)],
                                        "interface": "p", "bit": bit % 2});
        }
    })
    .unwrap_or_else(|error| panic!("{error:#}"));
    assert_eq!(legs(&model), expected_legs());
    assert_eq!(
        serde_json::to_value(&model.fabric.cable_assemblies).unwrap(),
        serde_json::to_value(&control.fabric.cable_assemblies).unwrap()
    );
}

/// RT-ARCH-741 (storage as an endpoint): the legs of a harness end on any part, not only on a
/// computer, switch or panel: here on a storage device, which no computer or switch exports.
#[test]
fn harness_legs_end_on_storage_devices() {
    let body = MPO8_DESIGN.replace(
        "server100 server(.uplink(host[i]));",
        "store100 server(.p(host[i]));",
    );
    let library = format!(
        "{LIBRARY}(* blackbox, rt_spec = \"fixture.store100.v1\" *)\nmodule store100(inout wire p); endmodule\n"
    );
    let model = compile_in(&library, &body, |specs| {
        specs["components"]
            .as_array_mut()
            .unwrap()
            .push(chip_specification(
                "fixture.store100.v1",
                "storage_device",
                &names("p", 1),
                "LcDuplex",
            ));
    })
    .unwrap_or_else(|error| panic!("{error:#}"));
    let expected: BTreeSet<_> = (0..4)
        .map(|j| {
            (
                format!("leaf/l{j}"),
                format!("hosts[{j}]/server/p0"),
                vec!["harness".to_string()],
            )
        })
        .collect();
    assert_eq!(legs(&model), expected);
    assert_eq!(model.fabric.cable_assemblies.len(), 1);
    // Each leg's end is bound as a terminal vertex of its storage device.
    let view = model.fabric.internal_topology.as_ref().expect("topology");
    let bound: BTreeSet<(String, String)> = view
        .instances
        .iter()
        .flat_map(|instance| {
            instance
                .fabric_terminals
                .iter()
                .filter_map(|end| end.port.clone())
                .map(|port| (instance.owner_path.clone(), port))
        })
        .collect();
    for j in 0..4 {
        let end = (format!("hosts[{j}]/server"), "p0".to_string());
        assert!(
            bound.contains(&end),
            "{end:?} is not a terminal end: {bound:?}"
        );
    }
}
