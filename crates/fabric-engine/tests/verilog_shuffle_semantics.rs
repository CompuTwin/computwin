#![cfg(feature = "verilog")]
//! RT-ARCH-180: shuffle semantics beyond the three-position composition matrix.
//!
//! Direction convention: a panel `mapping[i] = j` connects front terminal `i`
//! to back terminal `j`; a binary cable map sends end-a lane `i` to end-b lane
//! `map[i]` and end-b lane `j` back to its preimage. Every expected route below
//! is a hand-enumerated literal, not a value derived from the product mapping.

use fabric_graph::EdgeSink;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

fn fixture(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../tests/fixtures/verilog/{name}"))
}

fn replace_count(source: &str, from: &str, to: &str, count: usize) -> String {
    assert_eq!(source.matches(from).count(), count, "fixture edit {from:?}");
    source.replace(from, to)
}

fn panel_spec(width: usize, wiring: &Value, template: &Value) -> Value {
    let mut spec = template.clone();
    let front: Vec<String> = (0..width).map(|i| format!("f{i}")).collect();
    let back: Vec<String> = (0..width).map(|i| format!("b{i}")).collect();
    let terminal = template["terminals"][0].clone();
    spec["terminals"] = front
        .iter()
        .chain(&back)
        .map(|id| {
            let mut terminal = terminal.clone();
            terminal["id"] = json!(id);
            terminal
        })
        .collect();
    spec["interfaces"]["front"]["binding"]["terminals"] = json!(front);
    spec["interfaces"]["back"]["binding"]["terminals"] = json!(back);
    spec["panel"]["front"] = json!(front);
    spec["panel"]["back"] = json!(back);
    spec["panel"]["wiring"] = wiring.clone();
    spec
}

/// The panels fixture rewritten to `width` pairs: left[i] -patch_a[i]- panel_a
/// -trunk- panel_b -patch_b- right.
fn width_project(width: usize, first: Value, second: Value) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let source = fixture("panels");
    std::fs::copy(
        source.join("design.json"),
        directory.path().join("design.json"),
    )
    .unwrap();

    let mut specs: Value =
        serde_json::from_slice(&std::fs::read(source.join("devices.json")).unwrap()).unwrap();
    let template = specs["components"][2].clone();
    specs["components"][2] = panel_spec(width, &first, &template);
    let mut plain = panel_spec(width, &second, &template);
    plain["id"] = specs["components"][4]["id"].clone();
    specs["components"][4] = plain;
    std::fs::write(
        directory.path().join("devices.json"),
        serde_json::to_vec(&specs).unwrap(),
    )
    .unwrap();
    let hdl = std::fs::read_to_string(source.join("design.v")).unwrap();
    let hdl = replace_count(&hdl, "[2:0]", &format!("[{}:0]", width - 1), 3);
    let hdl = replace_count(&hdl, "i<3", &format!("i<{width}"), 1);
    std::fs::write(directory.path().join("design.v"), hdl).unwrap();
    directory
}

fn compile(directory: &tempfile::TempDir) -> anyhow::Result<crate::phys::PhysicalTestBuild> {
    crate::phys::build(&directory.path().join("design.v"))
}

fn pair(a: String, b: String) -> BTreeSet<String> {
    [a, b].into_iter().collect()
}

/// Exact multiset of (endpoint pair, sorted segment owners).
fn routes(fabric: &fabric_model::FabricDef) -> Vec<(BTreeSet<String>, Vec<String>)> {
    let mut routes: Vec<_> = fabric
        .connections
        .iter()
        .map(|connection| {
            let mut segments = connection.segment_cable_ids.clone();
            segments.sort();
            (
                pair(connection.src_path.clone(), connection.dst_path.clone()),
                segments,
            )
        })
        .collect();
    routes.sort();
    routes
}

/// Literal oracle: `(left, trunk, right)` per route.
fn expected_panel_routes(
    literal: &[(usize, usize, usize)],
) -> Vec<(BTreeSet<String>, Vec<String>)> {
    let mut expected: Vec<_> = literal
        .iter()
        .map(|&(left, trunk, right)| {
            let mut segments = vec![
                format!("rack/pairs[{left}]/patch_a"),
                format!("rack/pairs[{trunk}]/trunk"),
                format!("rack/pairs[{right}]/patch_b"),
            ];
            segments.sort();
            (
                pair(
                    format!("rack/pairs[{left}]/left/nic0"),
                    format!("rack/pairs[{right}]/right/nic0"),
                ),
                segments,
            )
        })
        .collect();
    expected.sort();
    expected
}

fn lower(fabric: &fabric_model::FabricDef, output: &Path) -> fabric_graph::FabricGraph {
    let n = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let mut builder = fabric_graph::GraphBuilder::new_with_exact_lowering_capacity(
        output,
        fabric_graph::TopologyMetadata {
            name: "shuffle".into(),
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
    fabric_graph::FabricGraph::open(output).unwrap()
}

/// GraphIR reachability must be exactly the literal left-to-right bijection.
fn graph_bijection(fabric: &fabric_model::FabricDef, literal: &[(usize, usize, usize)]) {
    let width = literal.len();
    let output = tempfile::tempdir().unwrap();
    let graph = lower(fabric, output.path());
    let vertex = |i: usize, side: &str| {
        graph
            .vertex_by_id(fabric_graph::VertexId::from_path(&format!(
                "rack/pairs[{i}]/{side}/nic0"
            )))
            .unwrap()
            .index()
    };
    for &(left, trunk, destination) in literal {
        let reach = fabric_analysis::reachability::bfs_reachable(&graph, vertex(left, "left"));
        for right in 0..width {
            assert_eq!(
                reach.is_reachable(vertex(right, "right")),
                right == destination,
                "GraphIR left[{left}] -> right[{right}]"
            );
        }
        let trunk = graph
            .fail_cable_by_name(&format!("rack/pairs[{trunk}]/trunk"))
            .unwrap();
        assert!(!fabric_analysis::reachability::bfs_reachable_excluding(
            &graph,
            vertex(left, "left"),
            &trunk
        )
        .is_reachable(vertex(destination, "right")));
    }
}

fn panel_wiring_of(fabric: &fabric_model::FabricDef, id: &str) -> Value {
    let panel = fabric
        .panels
        .iter()
        .find(|panel| panel.id == id)
        .unwrap_or_else(|| panic!("panel {id}"));
    serde_json::to_value(panel.wiring.as_ref().unwrap()).unwrap()
}

fn panel_wiring(compiled: &crate::phys::PhysicalTestBuild, id: &str) -> Value {
    panel_wiring_of(&compiled.fabric, id)
}

/// Sizes 1, 2, 4 and 5 with literal forward and inverse routes, a noncommuting
/// two-panel composition, GraphIR reachability and source-free reopen.
#[test]
fn variable_width_panels_route_exact_literal_bijections() {
    struct Case {
        width: usize,
        first: Value,
        second: Value,
        // (left, trunk, right): trunk index is the first panel's back position.
        literal: Vec<(usize, usize, usize)>,
        forward: Vec<usize>,
        inverse: Vec<usize>,
    }
    let cases = [
        Case {
            width: 1,
            first: json!({"type":"shuffle","mapping":[0]}),
            second: json!("straight_through"),
            literal: vec![(0, 0, 0)],
            forward: vec![0],
            inverse: vec![0],
        },
        Case {
            width: 2,
            first: json!({"type":"shuffle","mapping":[1,0]}),
            second: json!("straight_through"),
            literal: vec![(0, 1, 1), (1, 0, 0)],
            forward: vec![1, 0],
            inverse: vec![1, 0],
        },
        Case {
            width: 4,
            first: json!({"type":"shuffle","mapping":[2,0,3,1]}),
            second: json!("straight_through"),
            literal: vec![(0, 2, 2), (1, 0, 0), (2, 3, 3), (3, 1, 1)],
            forward: vec![2, 0, 3, 1],
            inverse: vec![1, 3, 0, 2],
        },
        Case {
            width: 5,
            first: json!({"type":"shuffle","mapping":[3,4,1,0,2]}),
            second: json!("reverse"),
            // reverse after [3,4,1,0,2]: 0->3->1, 1->4->0, 2->1->3, 3->0->4, 4->2->2
            literal: vec![(0, 3, 1), (1, 4, 0), (2, 1, 3), (3, 0, 4), (4, 2, 2)],
            forward: vec![1, 0, 3, 4, 2],
            inverse: vec![1, 0, 4, 2, 3],
        },
        Case {
            // Noncommuting: [1,0,3,2] after [2,0,3,1] is [3,1,2,0]; the
            // opposite order would be [0,2,1,3].
            width: 4,
            first: json!({"type":"shuffle","mapping":[2,0,3,1]}),
            second: json!({"type":"shuffle","mapping":[1,0,3,2]}),
            literal: vec![(0, 2, 3), (1, 0, 1), (2, 3, 2), (3, 1, 0)],
            forward: vec![3, 1, 2, 0],
            inverse: vec![3, 1, 2, 0],
        },
    ];
    for case in cases {
        let directory = width_project(case.width, case.first.clone(), case.second.clone());
        let compiled = compile(&directory).unwrap();
        let expected = expected_panel_routes(&case.literal);
        assert_eq!(compiled.fabric.connections.len(), case.width);
        assert_eq!(routes(&compiled.fabric), expected, "width {}", case.width);
        for (left, &right) in case.forward.iter().enumerate() {
            assert_eq!(case.literal[left], (left, case.literal[left].1, right));
            assert_eq!(case.inverse[right], left, "literal inverse is consistent");
        }
        for (right, &left) in case.inverse.iter().enumerate() {
            assert!(
                compiled.fabric.connections.iter().any(|c| pair(
                    c.src_path.clone(),
                    c.dst_path.clone()
                ) == pair(
                    format!("rack/pairs[{right}]/right/nic0"),
                    format!("rack/pairs[{left}]/left/nic0")
                )),
                "inverse traversal right[{right}] -> left[{left}]"
            );
        }
        assert_eq!(panel_wiring(&compiled, "rack/panel_a"), case.first);
        assert_eq!(panel_wiring(&compiled, "rack/panel_b"), case.second);
        graph_bijection(&compiled.fabric, &case.literal);

        drop(directory);
        let (_reopened, reopened) = compiled.reopen().unwrap();
        assert_eq!(routes(&reopened.fabric), expected);
        assert_eq!(
            panel_wiring_of(&reopened.fabric, "rack/panel_a"),
            case.first
        );
        graph_bijection(&reopened.fabric, &case.literal);
    }
}

fn panel_registry(width: usize, wiring: Value) -> Result<(), String> {
    let mut specs: Value =
        serde_json::from_slice(&std::fs::read(fixture("panels").join("devices.json")).unwrap())
            .unwrap();
    let template = specs["components"][2].clone();
    specs["components"][2] = panel_spec(width, &wiring, &template);
    fabric_verilog::specification::SpecificationRegistry::from_json(&specs.to_string())
        .map(|_| ())
        .map_err(|error| error.to_string())
}

/// Every malformed mapping fails at specification admission with the exact
/// reason and the owning specification identity; singleton is admitted.
#[test]
fn malformed_panel_mappings_fail_with_exact_reason_and_part_identity() {
    const SIZE: &str = "specification fixture.panel.v1: passive panel requires equal nonzero front/back terminal counts; breakout is unsupported";
    const BIJECTION: &str =
        "specification fixture.panel.v1: passive panel wiring must be a complete in-range bijection";
    panel_registry(1, json!({"type":"shuffle","mapping":[0]})).unwrap();
    panel_registry(1, json!("reverse")).unwrap();
    for (case, width, wiring, expected) in [
        (
            "empty domain",
            0,
            json!({"type":"shuffle","mapping":[]}),
            SIZE,
        ),
        ("empty straight domain", 0, json!("straight_through"), SIZE),
        (
            "duplicate",
            3,
            json!({"type":"shuffle","mapping":[0,0,2]}),
            BIJECTION,
        ),
        (
            "missing",
            3,
            json!({"type":"shuffle","mapping":[1,2]}),
            BIJECTION,
        ),
        (
            "out of range",
            3,
            json!({"type":"shuffle","mapping":[1,2,3]}),
            BIJECTION,
        ),
        (
            "oversized",
            3,
            json!({"type":"shuffle","mapping":[1,2,0,3]}),
            BIJECTION,
        ),
        (
            "singleton out of range",
            1,
            json!({"type":"shuffle","mapping":[1]}),
            BIJECTION,
        ),
    ] {
        assert_eq!(
            panel_registry(width, wiring).unwrap_err(),
            expected,
            "{case}"
        );
    }
    // Wrong-sized faces (breakout cardinality) are unsupported, not truncated.
    let mut specs: Value =
        serde_json::from_slice(&std::fs::read(fixture("panels").join("devices.json")).unwrap())
            .unwrap();
    specs["components"][2]["panel"]["back"] = json!(["b0", "b1"]);
    assert_eq!(
        fabric_verilog::specification::SpecificationRegistry::from_json(&specs.to_string())
            .unwrap_err()
            .to_string(),
        SIZE
    );
}

fn panels_project() -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    for file in ["design.v", "design.json", "devices.json"] {
        std::fs::copy(fixture("panels").join(file), directory.path().join(file)).unwrap();
    }

    let path = directory.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    specs["components"][2]["panel"]["wiring"] = json!({"type":"shuffle","mapping":[1,2,0]});
    std::fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
    directory
}

fn edit_hdl(directory: &tempfile::TempDir, from: &str, to: &str) {
    let path = directory.path().join("design.v");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(path, replace_count(&text, from, to, 1)).unwrap();
}

const CYCLE_ROUTES: [(usize, usize, usize); 3] = [(0, 1, 1), (1, 2, 2), (2, 0, 0)];

/// An instance cannot change a fixed part's pinout: a cell-level part
/// identity and an invented wiring attribute fail closed, and a parameter
/// override leaves the manufactured mapping exactly unchanged.
#[test]
fn undeclared_instance_pinout_overrides_fail_closed() {
    let control = panels_project();
    assert_eq!(
        routes(&compile(&control).unwrap().fabric),
        expected_panel_routes(&CYCLE_ROUTES),
        "unmodified control"
    );
    let cases = [
        (
            "cell-level part identity",
            "panel panel_a(.front(af),.back(ab));",
            "(* rt_spec=\"fixture.panel-plain.v1\" *) panel panel_a(.front(af),.back(ab));",
            "rt_spec is a module attribute; instance panel_a cannot select or override a part",
        ),
        (
            "invented wiring attribute",
            "panel panel_a(.front(af),.back(ab));",
            "(* rt_wiring=\"reverse\" *) panel panel_a(.front(af),.back(ab));",
            "unknown physical attribute rt_wiring",
        ),
    ];
    for (case, from, to, expected) in cases {
        let directory = panels_project();
        edit_hdl(&directory, from, to);
        let error = format!("{:#}", compile(&directory).err().unwrap());
        assert!(error.contains(expected), "{case}: {error}");
    }
    let directory = panels_project();
    edit_hdl(
        &directory,
        "module panel(inout wire [2:0] front,back); endmodule",
        "module panel #(parameter MAPPING = 0) (inout wire [2:0] front,back); endmodule",
    );
    edit_hdl(
        &directory,
        "panel panel_a(.front(af),.back(ab));",
        "panel #(.MAPPING(5)) panel_a(.front(af),.back(ab));",
    );
    // Panel mappings are literal part facts with no parameter reference, so an
    // instance parameter cannot reach the pinout: the manufactured mapping and
    // routes are unchanged (whether to reject such an unreferenced parameter
    // outright is an open RT-ARCH-120 profile decision).
    let compiled = compile(&directory).unwrap();
    assert_eq!(
        routes(&compiled.fabric),
        expected_panel_routes(&CYCLE_ROUTES),
        "parameter override must not change the pinout"
    );
    assert_eq!(
        panel_wiring(&compiled, "rack/panel_a"),
        json!({"type":"shuffle","mapping":[1,2,0]})
    );
}

/// Two definitions of one immutable part identity with different mappings are
/// rejected, whether they arrive in one file or in two specification files.
#[test]
fn conflicting_mappings_under_one_part_identity_are_rejected() {
    let directory = panels_project();
    let path = directory.path().join("devices.json");
    let specs: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let mut conflict = specs["components"][2].clone();
    conflict["panel"]["wiring"] = json!({"type":"shuffle","mapping":[2,0,1]});

    let mut same_file = specs.clone();
    same_file["components"]
        .as_array_mut()
        .unwrap()
        .push(conflict.clone());
    std::fs::write(&path, serde_json::to_vec(&same_file).unwrap()).unwrap();
    let error = format!("{:#}", compile(&directory).err().unwrap());
    assert!(
        error.contains("duplicate specification ID fixture.panel.v1"),
        "same file: {error}"
    );

    std::fs::write(&path, serde_json::to_vec(&specs).unwrap()).unwrap();
    std::fs::write(
        directory.path().join("conflict.json"),
        serde_json::to_vec(&json!({"format": specs["format"], "components": [conflict]})).unwrap(),
    )
    .unwrap();
    let manifest = directory.path().join("design.json");
    let mut design: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    design["specifications"] = json!(["devices.json", "conflict.json"]);
    std::fs::write(&manifest, serde_json::to_vec(&design).unwrap()).unwrap();
    let error = format!("{:#}", compile(&directory).err().unwrap());
    assert!(
        error.contains("duplicate specification ID fixture.panel.v1"),
        "two files: {error}"
    );
}

/// Renaming instances so their lexical order flips, swapping declaration order
/// and reordering specification records do not change the physical mapping.
#[test]
fn instance_names_and_declaration_order_do_not_change_the_mapping() {
    let baseline = compile(&panels_project()).unwrap();
    let expected = expected_panel_routes(&CYCLE_ROUTES);
    assert_eq!(routes(&baseline.fabric), expected);

    let renamed = panels_project();
    edit_hdl(
        &renamed,
        "panel panel_a(.front(af),.back(ab));",
        "panel zz_first(.front(af),.back(ab));",
    );
    edit_hdl(
        &renamed,
        "panel_plain panel_b(.front(bf),.back(bb));",
        "panel_plain aa_second(.front(bf),.back(bb));",
    );
    let renamed = compile(&renamed).unwrap();
    assert_eq!(routes(&renamed.fabric), expected, "renamed instances");
    assert_eq!(
        panel_wiring(&renamed, "rack/zz_first"),
        json!({"type":"shuffle","mapping":[1,2,0]})
    );
    assert_eq!(
        panel_wiring(&renamed, "rack/aa_second"),
        json!("straight_through")
    );

    let reordered = panels_project();
    edit_hdl(
        &reordered,
        "panel panel_a(.front(af),.back(ab));\npanel_plain panel_b(.front(bf),.back(bb));",
        "panel_plain panel_b(.front(bf),.back(bb));\npanel panel_a(.front(af),.back(ab));",
    );
    let path = reordered.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    specs["components"].as_array_mut().unwrap().reverse();
    std::fs::write(&path, serde_json::to_vec(&specs).unwrap()).unwrap();
    let reordered = compile(&reordered).unwrap();
    assert_eq!(
        routes(&reordered.fabric),
        expected,
        "reordered declarations"
    );
    assert_eq!(
        panel_wiring(&reordered, "rack/panel_a"),
        json!({"type":"shuffle","mapping":[1,2,0]})
    );
}

fn binding_id(specification: &Value, reference: &Value) -> String {
    let mut hash = Sha256::new();
    hash.update(b"computwin.complete-binding.v1\0");
    hash.update(serde_json::to_vec(&json!([specification, reference])).unwrap());
    format!("sha256:{:x}", hash.finalize())
}

/// Exchange the persisted terminal identities `a` and `b` everywhere in
/// `value`: a pure rename, so every reference stays consistent.
fn swap_terminal_names(value: &mut Value, a: &str, b: &str) {
    match value {
        Value::String(text) => {
            if text.as_str() == a {
                *text = b.to_owned();
            } else if text.as_str() == b {
                *text = a.to_owned();
            }
        }
        Value::Array(items) => {
            for item in items {
                swap_terminal_names(item, a, b);
            }
        }
        Value::Object(map) => {
            *map = std::mem::take(map)
                .into_iter()
                .map(|(key, mut item)| {
                    swap_terminal_names(&mut item, a, b);
                    let key = if key == a {
                        b.to_owned()
                    } else if key == b {
                        a.to_owned()
                    } else {
                        key
                    };
                    (key, item)
                })
                .collect();
        }
        _ => {}
    }
}

/// Persisted semantic tamper: each forgery changes one layer of the mapping and
/// recomputes every content identity it can, yet reopen must fail.
#[test]
fn persisted_panel_mapping_tamper_is_rejected_after_rehash() {
    use fabric_engine::model_store::{physical, MODEL_FILE};
    use fabric_engine::physical_routes::diagnose_physical_routes;
    use fabric_model::optical::ConstraintMode;
    use rusqlite::Connection;
    use std::sync::Arc;

    let project = panels_project();
    let entry = project.path().join("design.v");
    let compiled = compile(&project).unwrap();
    compiled.assert_round_trip();

    let panel_index = compiled
        .fabric
        .panels
        .iter()
        .position(|panel| panel.id == "rack/panel_a")
        .unwrap();

    // 1. Fabric panel wiring inverted; connections unchanged.
    let mut inverted = compiled.fabric.clone();
    inverted.panels[panel_index].wiring =
        Some(serde_json::from_value(json!({"type":"shuffle","mapping":[2,0,1]})).unwrap());
    assert!(diagnose_physical_routes(Arc::new(inverted)).is_err());

    // 2. Two connection endpoints swapped; wiring unchanged.
    let mut swapped = compiled.fabric.clone();
    let first = swapped.connections[0].dst_path.clone();
    swapped.connections[0].dst_path = swapped.connections[1].dst_path.clone();
    swapped.connections[1].dst_path = first;
    assert!(diagnose_physical_routes(Arc::new(swapped)).is_err());

    // 3. One connection duplicated over another.
    let mut duplicated = compiled.fabric.clone();
    duplicated.connections[1] = duplicated.connections[0].clone();
    assert!(diagnose_physical_routes(Arc::new(duplicated)).is_err());

    // 5. Two lanes of wiring swapped.
    let mut lane_swap = compiled.fabric.clone();
    lane_swap.panels[panel_index].wiring =
        Some(serde_json::from_value(json!({"type":"shuffle","mapping":[2,1,0]})).unwrap());
    assert!(diagnose_physical_routes(Arc::new(lane_swap)).is_err());

    // 6. Persisted face order permuted (front lanes 0 and 1 exchanged).
    let mut face_order = compiled.fabric.clone();
    face_order.panels[panel_index]
        .front_ports
        .as_mut()
        .unwrap()
        .swap(0, 1);
    assert!(diagnose_physical_routes(Arc::new(face_order)).is_err());

    // 9. Consistent terminal rename across FabricDef disagrees with bound panel part terminals.
    let mut renamed_val = serde_json::to_value(&compiled.fabric).unwrap();
    let front = renamed_val["panels"][panel_index]["front_ports"]
        .as_array()
        .unwrap()
        .clone();
    swap_terminal_names(
        &mut renamed_val,
        front[0].as_str().unwrap(),
        front[1].as_str().unwrap(),
    );
    assert_eq!(
        renamed_val["panels"][panel_index]["front_ports"][0], front[1],
        "rename applied"
    );
    let expected_front: Vec<String> = compiled.component_specifications["fixture.panel.v1"]
        ["panel"]["front"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| format!("rack/panel_a/{}", t.as_str().unwrap()))
        .collect();
    assert_ne!(
        serde_json::from_value::<Vec<String>>(
            renamed_val["panels"][panel_index]["front_ports"].clone()
        )
        .unwrap(),
        expected_front
    );

    // Control: binding_id recomputation matches the product's complete-binding digest.
    let old = compiled.component_ids["rack/panel_a"].clone();
    let reference = compiled.component_bindings[&old].clone();
    assert_eq!(
        binding_id(
            &compiled.component_specifications["fixture.panel.v1"],
            &reference
        ),
        old,
        "test digest recomputation must match the product"
    );

    // Unresealed physical_fact tamper fails open_archive; resealed tamper fails rebuild_matching.
    let copy_fact = compiled.clone_archive();
    {
        let db = Connection::open(copy_fact.path().join(MODEL_FILE)).unwrap();
        db.execute(
            "UPDATE physical_fact SET value = replace(value, '[1,2,0]', '[2,0,1]') WHERE collection = 'panels'",
            [],
        )
        .unwrap();
    }
    assert!(physical::open_archive(copy_fact.path()).is_err());
    let forged_seal = crate::phys::reseal(copy_fact.path());
    let replay = tempfile::tempdir().unwrap();
    assert!(physical::rebuild_matching(
        &entry,
        replay.path(),
        ConstraintMode::Strict,
        &forged_seal
    )
    .is_err());

    // Specification tamper without rehash fails load_primary via verify_complete_binding.
    let copy_no_rehash = compiled.clone_archive();
    {
        let db = Connection::open(copy_no_rehash.path().join(MODEL_FILE)).unwrap();
        let mut forged_spec = compiled.component_specifications["fixture.panel.v1"].clone();
        forged_spec["panel"]["wiring"] = json!({"type":"shuffle","mapping":[2,0,1]});
        db.execute(
            "UPDATE component_specification SET value = ?1 WHERE id = 'fixture.panel.v1'",
            [forged_spec.to_string()],
        )
        .unwrap();
    }
    crate::phys::reseal(copy_no_rehash.path());
    let (_seal, db) = physical::open_archive(copy_no_rehash.path()).unwrap();
    assert!(physical::load_primary(&db).is_err());

    // Specification tamper WITH full binding_id rehash + installed_component rewrite fails source-anchored rebuild_matching.
    let copy_rehashed = compiled.clone_archive();
    {
        let db = Connection::open(copy_rehashed.path().join(MODEL_FILE)).unwrap();
        let mut forged_spec = compiled.component_specifications["fixture.panel.v1"].clone();
        forged_spec["panel"]["wiring"] = json!({"type":"shuffle","mapping":[2,0,1]});
        let new = binding_id(&forged_spec, &reference);
        assert_ne!(new, old);
        db.execute(
            "UPDATE component_specification SET value = ?1 WHERE id = 'fixture.panel.v1'",
            [forged_spec.to_string()],
        )
        .unwrap();
        db.execute(
            "UPDATE component_binding SET id = ?1 WHERE id = ?2",
            rusqlite::params![new, old],
        )
        .unwrap();
        db.execute(
            "UPDATE installed_component SET binding = ?1 WHERE binding = ?2",
            rusqlite::params![new, old],
        )
        .unwrap();
    }
    let rehashed_seal = crate::phys::reseal(copy_rehashed.path());
    let replay2 = tempfile::tempdir().unwrap();
    assert!(physical::rebuild_matching(
        &entry,
        replay2.path(),
        ConstraintMode::Strict,
        &rehashed_seal
    )
    .is_err());

    // Unknown binding on installed_component fails load_primary.
    let copy_unbound = compiled.clone_archive();
    {
        let db = Connection::open(copy_unbound.path().join(MODEL_FILE)).unwrap();
        db.execute(
            "UPDATE installed_component SET binding = 'sha256:0000' WHERE binding = ?1",
            [&old],
        )
        .unwrap();
    }
    crate::phys::reseal(copy_unbound.path());
    let (_seal, db) = physical::open_archive(copy_unbound.path()).unwrap();
    assert!(physical::load_primary(&db).is_err());
}

/// Two shuffled MPO8 cables into a two-face MPO8 panel and two out. Each face
/// is one lane group of four lanes; `wiring` is the part's terminal mapping.
fn mpo_panel_project(
    faces: usize,
    first: [usize; 4],
    wiring: Value,
    second: [usize; 4],
) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let source = fixture("binary-cable-shuffle");
    std::fs::copy(
        source.join("design.json"),
        directory.path().join("design.json"),
    )
    .unwrap();

    let mut specs: Value =
        serde_json::from_slice(&std::fs::read(source.join("devices.json")).unwrap()).unwrap();
    specs["components"][0]["kind"] = json!("computer");
    specs["components"][0]
        .as_object_mut()
        .unwrap()
        .remove("switch_tier");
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
    let template = specs["components"][1]["terminals"][0].clone();
    let face_count = faces;
    let faces: Vec<String> = ["front", "back"]
        .iter()
        .flat_map(|side| (0..face_count).map(move |face| format!("{side}_{face}")))
        .collect();
    let lanes = |face: &str| {
        (0..4)
            .map(|lane| format!("{face}{lane}"))
            .collect::<Vec<_>>()
    };
    let mut panel = specs["components"][1].clone();
    panel["id"] = json!("fixture.mpo8-panel.v1");
    panel["kind"] = json!("panel");
    panel.as_object_mut().unwrap().remove("cable");
    panel.as_object_mut().unwrap().remove("part_number");
    panel["facts"] = json!({"rack_units":{"value":{"literal":1},"unit":"rack_units"}});
    panel["interfaces"] = faces
        .iter()
        .map(|face| {
            (
                face.to_string(),
                json!({"direction":"inout","granularity":"lane",
                       "binding":{"kind":"fixed","terminals":lanes(face)},"required":true}),
            )
        })
        .collect::<serde_json::Map<_, _>>()
        .into();
    panel["terminals"] = faces
        .iter()
        .flat_map(|face| {
            let template = template.clone();
            lanes(face).into_iter().map(move |id| {
                let mut terminal = template.clone();
                terminal["id"] = json!(id);
                terminal["lane_group"] = json!(face);
                terminal
            })
        })
        .collect();
    panel["lane_groups"] = faces
        .iter()
        .map(|face| json!({"id": face, "terminals": lanes(face)}))
        .collect();
    let front: Vec<_> = (0..face_count)
        .flat_map(|f| lanes(&format!("front_{f}")))
        .collect();
    let back: Vec<_> = (0..face_count)
        .flat_map(|f| lanes(&format!("back_{f}")))
        .collect();
    panel["panel"] = json!({"front":front,"back":back,"wiring":wiring,
        "strand_continuity":"identity","signal_model":"transparent"});
    specs["components"].as_array_mut().unwrap().extend([
        second_part,
        panel,
        json!({"id":"fixture.map-rack.v1","revision":"1","kind":"rack","source":{"title":"Configured test rack","reference":"fixture","revision":"1"},"facts":{"rack_units":{"value":{"literal":42},"unit":"rack_units"}}}),
    ]);
    std::fs::write(
        directory.path().join("devices.json"),
        serde_json::to_vec(&specs).unwrap(),
    )
    .unwrap();
    let ports =
        |side: &str| -> Vec<String> { (0..face_count).map(|f| format!("{side}_{f}")).collect() };
    let panel_ports = [ports("front"), ports("back")].concat().join(",");
    let mut body = String::new();
    for f in 0..face_count {
        body += &format!(
            " wire [3:0] l{f},ma{f},mb{f},r{f};\n face left{f}(.f0(l{f})); face right{f}(.f0(r{f}));\n first_part first{f}(.zeta(l{f}),.alpha(ma{f}));\n second_part second{f}(.zeta(mb{f}),.alpha(r{f}));\n"
        );
    }
    let connections = (0..face_count)
        .map(|f| format!(".front_{f}(ma{f})"))
        .chain((0..face_count).map(|f| format!(".back_{f}(mb{f})")))
        .collect::<Vec<_>>()
        .join(",");
    std::fs::write(
        directory.path().join("design.v"),
        format!(
            r#"
(* blackbox,rt_spec="fixture.binary_face.v1" *) module face(inout wire [3:0] f0); endmodule
(* blackbox,rt_spec="fixture.binary_cycle.v1" *) module first_part(inout wire [3:0] zeta,alpha); endmodule
(* blackbox,rt_spec="fixture.second-fixed-part.v1" *) module second_part(inout wire [3:0] zeta,alpha); endmodule
(* blackbox,rt_spec="fixture.mpo8-panel.v1" *) module panel(inout wire [3:0] {panel_ports}); endmodule
(* rt_spec="fixture.map-rack.v1" *) module rack;
{body} panel shuffle({connections});
endmodule
module design; rack rack(); endmodule
"#
        ),
    )
    .unwrap();
    directory
}

/// Identity lane maps still need conversion to whole connector-face indices.
#[test]
fn explicit_identity_multilane_panel_still_projects_to_face_indices() {
    let directory = mpo_panel_project(
        2,
        [0, 1, 2, 3],
        json!({"type":"shuffle","mapping":[0,1,2,3,4,5,6,7]}),
        [0, 1, 2, 3],
    );
    let model = compile(&directory).unwrap();
    let panel = &model.fabric.panels[0];
    assert_eq!(panel.positions, 2);
    assert_eq!(
        serde_json::to_value(panel.wiring.as_ref().unwrap()).unwrap(),
        json!({"type":"shuffle","mapping":[0,1]})
    );
    let mut actual: Vec<_> = model
        .fabric
        .connections
        .iter()
        .map(|c| pair(c.src_path.clone(), c.dst_path.clone()))
        .collect();
    let mut expected: Vec<_> = [
        (0, 0),
        (0, 1),
        (0, 2),
        (0, 3),
        (1, 0),
        (1, 1),
        (1, 2),
        (1, 3),
    ]
    .into_iter()
    .map(|(face, lane)| {
        pair(
            format!("rack/left{face}/l{lane}"),
            format!("rack/right{face}/l{lane}"),
        )
    })
    .collect();
    actual.sort();
    expected.sort();
    assert_eq!(actual, expected);
}

/// Cable, whole-face shuffle panel, cable. The panel cycles three connector
/// positions; the cables permute lanes. Literal per-lane expectations with
/// first `[1,2,0,3]` and second `[2,1,0,3]`: second after first is
/// `[1,0,2,3]`, while the wrong order (first after second) is `[0,2,1,3]`.
#[test]
fn whole_face_panel_shuffle_composes_with_shuffled_cables() {
    use fabric_engine::physical_routes::PhysicalRouteSegment;
    // Non-involutive face cycle [1,2,0] (inverse [2,0,1]) as a terminal map.
    let wiring = json!({"type":"shuffle","mapping":[4,5,6,7,8,9,10,11,0,1,2,3]});
    let directory = mpo_panel_project(3, [1, 2, 0, 3], wiring.clone(), [2, 1, 0, 3]);
    let model = compile(&directory).unwrap();
    // (left face, lane) -> (after first cable, right face, destination lane)
    let mut literal: Vec<((u32, u32), (u32, u32, u32))> = Vec::new();
    for (face, right) in [(0, 1), (1, 2), (2, 0)] {
        literal.extend([
            ((face, 0), (1, right, 1)),
            ((face, 1), (2, right, 0)),
            ((face, 2), (0, right, 2)),
            ((face, 3), (3, right, 3)),
        ]);
    }
    let expected: BTreeSet<_> = literal
        .iter()
        .map(|&((face, lane), (_, right, destination))| {
            pair(
                format!("rack/left{face}/l{lane}"),
                format!("rack/right{right}/l{destination}"),
            )
        })
        .collect();
    let connections = |fabric: &fabric_model::FabricDef| {
        fabric
            .connections
            .iter()
            .map(|c| pair(c.src_path.clone(), c.dst_path.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(model.fabric.connections.len(), 12);
    assert_eq!(
        connections(&model.fabric)
            .into_iter()
            .collect::<BTreeSet<_>>(),
        expected
    );
    // The FabricDef carries the position-level projection of the part mapping.
    assert_eq!(
        panel_wiring(&model, "rack/shuffle"),
        json!({"type":"shuffle","mapping":[1,2,0]})
    );
    let index = fabric_engine::physical_routes::diagnose_physical_routes(std::sync::Arc::new(
        model.fabric.clone(),
    ))
    .unwrap();
    for &((face, lane), (after_first, right, destination)) in &literal {
        let start = fabric_model::connector_id::ConnectorId::Opaque(
            format!("rack/first{face}/zeta").into(),
        );
        let route = fabric_engine::physical_routes::diagnose_physical_route_from_connector(
            &index, &start, lane, 4,
        )
        .unwrap();
        let route = route.route_for_diagnostic_rendering();
        assert_eq!(
            route.end_port,
            format!("rack/right{right}/l{destination}"),
            "face {face} lane {lane}"
        );
        let [PhysicalRouteSegment::Cable {
            position_map: Some(a),
            mate_key: first_owner,
            ..
        }, PhysicalRouteSegment::PanelCross { .. }, PhysicalRouteSegment::Cable {
            position_map: Some(b),
            mate_key: second_owner,
            ..
        }] = route.segments.as_slice()
        else {
            panic!("face {face} lane {lane}: expected cable-panel-cable route")
        };
        assert_eq!(
            (first_owner.as_str(), second_owner.as_str()),
            (
                format!("rack/first{face}").as_str(),
                format!("rack/second{right}").as_str()
            )
        );
        assert_eq!(
            (a.from_lane, a.to_lane, b.from_lane, b.to_lane),
            (lane, after_first, after_first, destination),
            "face {face} lane {lane}"
        );
    }
    drop(directory);
    let (_reopened, reopened) = model.reopen().unwrap();
    assert_eq!(
        connections(&reopened.fabric)
            .into_iter()
            .collect::<BTreeSet<_>>(),
        expected
    );
    assert_eq!(
        panel_wiring_of(&reopened.fabric, "rack/shuffle"),
        json!({"type":"shuffle","mapping":[1,2,0]})
    );
}

/// A part mapping that reorders lanes inside a multi-lane face, or splits a
/// face across two, is a lane shuffle (RT-ARCH-814 step 4b.3c-vocab): the
/// FabricDef keeps the exact lane map, and the routes validated at compile
/// follow it.
#[test]
fn lane_reordering_panel_mappings_are_lane_shuffles() {
    for (case, mapping) in [
        ("within-face lane swap", json!([1, 0, 2, 3, 4, 5, 6, 7])),
        (
            "within-face lane swap after a face swap",
            json!([4, 5, 6, 7, 0, 1, 3, 2]),
        ),
        (
            "face split across two faces",
            json!([4, 5, 0, 1, 6, 7, 2, 3]),
        ),
        ("terminal reverse reverses lanes", json!("reverse")),
    ] {
        let expected = if mapping.is_string() {
            json!((0..8).rev().collect::<Vec<_>>())
        } else {
            mapping.clone()
        };
        let wiring = if mapping.is_string() {
            mapping
        } else {
            json!({"type":"shuffle","mapping":mapping})
        };
        let directory = mpo_panel_project(2, [1, 2, 0, 3], wiring, [2, 1, 0, 3]);
        let model = compile(&directory).unwrap();
        assert_eq!(
            panel_wiring(&model, "rack/shuffle"),
            json!({"type":"lane_shuffle","lanes":4,"mapping":expected}),
            "{case}"
        );
    }
}

/// Binary cable maps: every rejection pins its reason and owning part; the
/// forward and inverse lane traversal of the admitted part is literal.
#[test]
fn binary_cable_map_rejections_pin_reason_and_polarity() {
    let source: Value = serde_json::from_slice(
        &std::fs::read(fixture("binary-cable-shuffle").join("devices.json")).unwrap(),
    )
    .unwrap();
    const OWNER: &str = "specification fixture.binary_cycle.v1: ";
    let cases: [(&str, fn(&mut Value), &str); 7] = [
        (
            "missing position",
            |strands| {
                strands.as_array_mut().unwrap().pop();
            },
            "binary position map requires two distinct ends and all eight MPO8 positions",
        ),
        (
            "duplicate destination",
            |strands| strands[1]["b"]["position"] = json!(1),
            "binary position map repeats a physical position",
        ),
        (
            "duplicate source",
            |strands| strands[1]["a"]["position"] = json!(0),
            "binary position map repeats a physical position",
        ),
        (
            "out of range",
            |strands| strands[0]["b"]["position"] = json!(8),
            "binary position map has an unknown end or out-of-range MPO8 position",
        ),
        (
            "wrong face",
            |strands| strands[0]["a"]["terminal"] = json!("alpha"),
            "binary position map has an unknown end or out-of-range MPO8 position",
        ),
        (
            "split pair",
            |strands| {
                strands[4]["b"]["position"] = json!(6);
                strands[5]["b"]["position"] = json!(5);
            },
            "binary position map splits an active pair or changes unsupported lane polarity",
        ),
        (
            "polarity swap",
            |strands| {
                strands[0]["b"]["position"] = json!(5);
                strands[4]["b"]["position"] = json!(1);
            },
            "binary position map splits an active pair or changes unsupported lane polarity",
        ),
    ];
    for (case, edit, reason) in cases {
        let mut value = source.clone();
        edit(&mut value["components"][1]["cable"]["position_map"]["strands"]);
        let error =
            fabric_verilog::specification::SpecificationRegistry::from_json(&value.to_string())
                .unwrap_err()
                .to_string();
        assert_eq!(error, format!("{OWNER}{reason}"), "{case}");
    }

    // Literal lane oracle for [1,2,0,3]: forward a->b and inverse b->a.
    use fabric_model::connector_id::ConnectorId;
    let strands: Vec<fabric_model::cable_assembly::AssemblyStrand> =
        serde_json::from_value(source["components"][1]["cable"]["position_map"]["strands"].clone())
            .unwrap();
    let a = ConnectorId::Opaque("cable/zeta".into());
    let b = ConnectorId::Opaque("cable/alpha".into());
    let map = fabric_model::binary_cable_map::BinaryCablePositionMap {
        schema_version: 1,
        specification_id: "fixture.binary_cycle.v1".into(),
        specification_revision: "1".into(),
        connector_a: a.clone(),
        connector_b: b.clone(),
        strands: strands
            .into_iter()
            .map(|mut strand| {
                strand.a.terminal = a.to_string();
                strand.b.terminal = b.to_string();
                strand
            })
            .collect(),
    };
    map.validate_shape().unwrap();
    let forward: Vec<_> = (0..4)
        .map(|lane| map.lane_from(&a, lane).unwrap())
        .collect();
    let inverse: Vec<_> = (0..4)
        .map(|lane| map.lane_from(&b, lane).unwrap())
        .collect();
    assert_eq!(forward, [1, 2, 0, 3]);
    assert_eq!(inverse, [2, 0, 1, 3]);
    // Tx/Rx polarity: lane 0's Tx (0) lands on lane 1's Tx (1), its Rx (4) on Rx (5).
    assert_eq!(
        (
            map.position_from(&a, 0).unwrap(),
            map.position_from(&a, 4).unwrap()
        ),
        (1, 5)
    );
    let mut lanes = BTreeMap::new();
    for lane in 0..4 {
        assert!(lanes.insert(forward[lane], lane).is_none(), "bijection");
    }
}

/// Lane-shuffling cable, lane-shuffling whole-panel mapping, lane-shuffling
/// cable, all noncommuting. Cables: first `[1,2,0,3]`, second `[2,1,0,3]`.
/// Panel terminal map (4 lanes per face, terminal = 4 * face + lane)
/// `[4,5,6,7,0,1,3,2]`: it swaps the two faces and swaps lanes 2 and 3 of the
/// face that came from face 1. Hand-enumerated per (left face, lane):
/// first cable, panel terminal, panel image, second cable.
#[test]
fn lane_shuffling_panel_composes_with_lane_shuffling_cables_in_both_directions() {
    use fabric_engine::physical_routes::{
        diagnose_physical_route_from_connector, diagnose_physical_routes, PhysicalRouteSegment,
    };
    use fabric_model::connector_id::ConnectorId;
    // (left face, left lane) -> (lane after the first cable, right face, lane
    // entering the second cable, right lane).
    let literal: [((u32, u32), (u32, u32, u32, u32)); 8] = [
        ((0, 0), (1, 1, 1, 1)),
        ((0, 1), (2, 1, 2, 0)),
        ((0, 2), (0, 1, 0, 2)),
        ((0, 3), (3, 1, 3, 3)),
        ((1, 0), (1, 0, 1, 1)),
        ((1, 1), (2, 0, 3, 3)),
        ((1, 2), (0, 0, 0, 2)),
        ((1, 3), (3, 0, 2, 0)),
    ];
    let wiring = json!({"type":"shuffle","mapping":[4,5,6,7,0,1,3,2]});
    let directory = mpo_panel_project(2, [1, 2, 0, 3], wiring, [2, 1, 0, 3]);
    let model = compile(&directory).unwrap();
    assert_eq!(
        panel_wiring(&model, "rack/shuffle"),
        json!({"type":"lane_shuffle","lanes":4,"mapping":[4,5,6,7,0,1,3,2]})
    );
    let expected: BTreeSet<_> = literal
        .iter()
        .map(|&((face, lane), (_, right, _, out))| {
            pair(
                format!("rack/left{face}/l{lane}"),
                format!("rack/right{right}/l{out}"),
            )
        })
        .collect();
    assert_eq!(model.fabric.connections.len(), 8);
    let actual: BTreeSet<_> = model
        .fabric
        .connections
        .iter()
        .map(|c| pair(c.src_path.clone(), c.dst_path.clone()))
        .collect();
    assert_eq!(actual, expected);
    let index = diagnose_physical_routes(std::sync::Arc::new(model.fabric.clone())).unwrap();
    for &((face, lane), (after_first, right, entering, out)) in &literal {
        // Forward: left face lane -> right face lane.
        let start = ConnectorId::Opaque(format!("rack/first{face}/zeta").into());
        let route = diagnose_physical_route_from_connector(&index, &start, lane, 4).unwrap();
        let route = route.route_for_diagnostic_rendering();
        assert_eq!(route.end_port, format!("rack/right{right}/l{out}"));
        let [PhysicalRouteSegment::Cable {
            position_map: Some(a),
            ..
        }, PhysicalRouteSegment::PanelCross { .. }, PhysicalRouteSegment::Cable {
            position_map: Some(b),
            ..
        }] = route.segments.as_slice()
        else {
            panic!("face {face} lane {lane}: expected cable-panel-cable route")
        };
        assert_eq!(
            (a.from_lane, a.to_lane, b.from_lane, b.to_lane),
            (lane, after_first, entering, out),
            "forward face {face} lane {lane}"
        );
        // Inverse: right face lane -> the same left face lane.
        let start = ConnectorId::Opaque(format!("rack/second{right}/alpha").into());
        let route = diagnose_physical_route_from_connector(&index, &start, out, 4).unwrap();
        let route = route.route_for_diagnostic_rendering();
        assert_eq!(
            route.end_port,
            format!("rack/left{face}/l{lane}"),
            "inverse of face {face} lane {lane}"
        );
        let [PhysicalRouteSegment::Cable {
            position_map: Some(a),
            ..
        }, PhysicalRouteSegment::PanelCross { .. }, PhysicalRouteSegment::Cable {
            position_map: Some(b),
            ..
        }] = route.segments.as_slice()
        else {
            panic!("inverse face {face} lane {lane}: expected cable-panel-cable route")
        };
        assert_eq!(
            (a.from_lane, a.to_lane, b.from_lane, b.to_lane),
            (out, entering, after_first, lane),
            "inverse face {face} lane {lane}"
        );
    }
    drop(directory);
    let (_reopened, reopened) = model.reopen().unwrap();
    assert_eq!(
        reopened
            .fabric
            .connections
            .iter()
            .map(|c| pair(c.src_path.clone(), c.dst_path.clone()))
            .collect::<BTreeSet<_>>(),
        expected
    );
}

/// A shuffle over four positions populated at 0, 1 and 2 only: the cycle
/// `[1,2,0,3]` maps the populated positions among themselves, position 3 stays
/// unpopulated and creates no connection or phantom path. A populated
/// terminal whose image is unpopulated is a dangling path.
#[test]
fn shuffle_under_partial_population_creates_no_phantom_connections() {
    let spare = |directory: &tempfile::TempDir| {
        let path = directory.path().join("devices.json");
        let mut specs: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        for index in [2, 4] {
            for interface in specs["components"][index]["interfaces"]
                .as_object_mut()
                .unwrap()
                .values_mut()
            {
                interface["required"] = json!(false);
            }
        }
        std::fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
    };
    let directory = width_project(
        4,
        json!({"type":"shuffle","mapping":[1,2,0,3]}),
        json!("straight_through"),
    );
    edit_hdl(&directory, "i<4", "i<3");
    spare(&directory);
    let model = compile(&directory).unwrap();
    assert_eq!(model.fabric.connections.len(), 3);
    assert_eq!(
        routes(&model.fabric),
        expected_panel_routes(&CYCLE_ROUTES),
        "the three populated positions follow the cycle"
    );
    assert!(model
        .fabric
        .connections
        .iter()
        .all(|c| !c.src_path.contains("pairs[3]") && !c.dst_path.contains("pairs[3]")));
    assert_eq!(model.fabric.panels[0].positions, 4);

    // Control: populate only positions 0 and 1; position 1 maps to the
    // unpopulated position 2.
    let dangling = width_project(
        4,
        json!({"type":"shuffle","mapping":[1,2,0,3]}),
        json!("straight_through"),
    );
    edit_hdl(&dangling, "i<4", "i<2");
    spare(&dangling);
    let error = format!("{:#}", compile(&dangling).err().unwrap());
    assert!(error.contains("dangling passive cable path"), "{error}");
}
