#![cfg(all(feature = "verilog", feature = "graph-lowering"))]
//! Hypercube wiring and explicit CM-2 corpus-sketch facts, through the native engine.
use fabric_engine::model_store::physical;
use fabric_model::{optical::ConstraintMode, FabricDef};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let e = entry.unwrap();
        let target = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &target)
        } else {
            fs::copy(e.path(), target).unwrap();
        }
    }
}
fn project(source: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    copy_tree(&root().join("libraries"), &dir.path().join("libraries"));
    copy_tree(
        &root().join("specifications"),
        &dir.path().join("specifications"),
    );
    fs::write(dir.path().join("design.v"), source).unwrap();
    fs::write(dir.path().join("design.json"),r#"{"format":"computwin.design.v1","top":"design","sources":["design.v"],"library_dirs":["libraries/devices","libraries/topologies"],"specifications":["specifications/illustrative.json"]}"#).unwrap();
    dir
}
struct HypercubeModel {
    stored: fabric_engine::model_store::StoredModel,
    fabric: FabricDef,
}

fn build_entry(entry: &Path) -> anyhow::Result<HypercubeModel> {
    let archive = tempfile::tempdir()?;
    physical::build_archive_with(
        entry,
        archive.path(),
        ConstraintMode::Strict,
        false,
        physical::ArchiveHooks {
            allow_failed_graph_checks: true,
            ..Default::default()
        },
    )?;
    let (_, db) = physical::open_archive(archive.path())?;
    let stored = physical::load_primary(&db)?;
    let fabric = stored.fabric()?;
    Ok(HypercubeModel { stored, fabric })
}

fn compile(source: &str) -> anyhow::Result<HypercubeModel> {
    let dir = project(source);
    build_entry(&dir.path().join("design.v"))
}
fn pair(a: String, b: String) -> (String, String) {
    if a < b {
        (a, b)
    } else {
        (b, a)
    }
}
fn physical_endpoints(model: &HypercubeModel) -> BTreeSet<(String, String)> {
    let connections = model
        .fabric
        .connections
        .iter()
        .map(|c| (c.cable_name.as_deref().unwrap(), c))
        .collect::<BTreeMap<_, _>>();
    assert_eq!(
        connections.len(),
        model.fabric.connections.len(),
        "authored cable IDs are unique"
    );
    let view =
        fabric_engine::materialization::materialize(&model.fabric, Default::default()).unwrap();
    assert_eq!(view.cables.len(), connections.len());
    assert_eq!(view.connectors.len(), 2 * connections.len());
    assert_eq!(view.strands.len(), 2 * connections.len());
    let connectors = view
        .connectors
        .iter()
        .map(|c| (c.id.to_string(), c))
        .collect::<BTreeMap<_, _>>();
    let mut result = BTreeSet::new();
    for cable in &view.cables {
        let connection = connections[cable.id.as_str()];
        assert_eq!(cable.length_m, Some(connection.length_nm.unwrap().meters()));
        assert_eq!(cable.strand_count, 2);
        let ends = [&cable.connector_a, &cable.connector_b].map(|id| {
            let connector = connectors[&id.to_string()];
            assert!(
                connector.position.is_none(),
                "unspecified geometry stays unknown"
            );
            assert_eq!(connector.connector_type, "LcDuplex");
            connector.bind_port.clone().unwrap()
        });
        let actual = pair(ends[0].clone(), ends[1].clone());
        assert_eq!(
            actual,
            pair(connection.src_path.clone(), connection.dst_path.clone())
        );
        assert!(result.insert(actual), "no duplicate physical endpoint pair");
    }
    result
}
fn source(dimensions: usize, ports: usize) -> String {
    let nodes = 1usize << dimensions;
    format!(
        r#"
module design;
 wire [{last}:0] attachments;
 genvar n;
 generate for(n=0;n<{nodes};n=n+1) begin: nodes
  wire [15:0] p;
  rt_leaf16 router(.p(p));
  assign attachments[n*{ports}+:{ports}]=p[0+:{ports}];
 end endgenerate
 rt_hypercube_links #(.DIMENSIONS({dimensions}),.PORTS_PER_NODE({ports}),.LENGTH_MM(2000)) topology(.ports(attachments));
endmodule
"#,
        last = nodes * ports - 1
    )
}
// Enumerate all node pairs by Hamming distance, independently of the HDL's
// dimension-driven generate loops. The changed bit owns the physical port.
fn oracle(dimensions: usize, prefix: &str, port_base: usize) -> BTreeSet<(String, String)> {
    let mut result = BTreeSet::new();
    let nodes = 1usize << dimensions;
    for a in 0..nodes {
        for b in a + 1..nodes {
            let difference = a ^ b;
            if difference.count_ones() == 1 {
                let p = port_base + difference.trailing_zeros() as usize;
                result.insert(pair(
                    format!("{prefix}nodes[{a}]/router/p{p}"),
                    format!("{prefix}nodes[{b}]/router/p{p}"),
                ));
            }
        }
    }
    result
}
#[test]
fn hypercube_exact_xor_neighbors_use_one_distinct_port_per_dimension() {
    for d in 1..=4 {
        let model = compile(&source(d, d)).unwrap_or_else(|e| panic!("dimension {d}: {e:#}"));
        assert_eq!(model.fabric.switches.len(), 1 << d);
        assert_eq!(physical_endpoints(&model), oracle(d, "", 0));
        assert_eq!(model.fabric.connections.len(), d * (1 << d) / 2);
        assert!(model
            .fabric
            .connections
            .iter()
            .all(|c| c.length_nm.unwrap().nm() == 2000000000));
    }
}

fn assert_graph_cable_inventory(model: &HypercubeModel) {
    use fabric_graph::EdgeSink;
    let output = tempfile::tempdir().unwrap();
    let fabric = &model.fabric;
    let count = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let mut builder = fabric_graph::GraphBuilder::new_with_exact_lowering_capacity(
        output.path(),
        fabric_graph::TopologyMetadata {
            name: model.fabric.name.clone(),
            num_vertices: count.num_vertices,
            estimated_edges: count.num_edges,
        },
        count.num_cables,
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
    for switch in model
        .fabric
        .switches
        .iter()
        .filter(|s| s.tier == "processor")
    {
        for port in &switch.ports {
            assert_eq!(
                graph.vertex_by_path(&port.path).unwrap().node_type(),
                fabric_graph::NodeType::GenericPort,
                "processor-network ports must not acquire a leaf-tier role"
            );
        }
    }
    let mut expected = BTreeMap::new();
    for connection in &model.fabric.connections {
        let name = connection.cable_name.as_deref().unwrap();
        let id = graph
            .cable_id_by_name(name)
            .unwrap_or_else(|e| panic!("lost cable {name}: {e}"));
        assert!(
            expected.insert(id, (connection, 0usize)).is_none(),
            "cable identities cannot collide"
        );
    }
    for edge in graph.edges() {
        if let Some((connection, seen)) = edge.cable_id().and_then(|id| expected.get_mut(&id)) {
            let (a, b) = edge.endpoints().unwrap();
            assert_eq!(
                pair(a.path().to_owned(), b.path().to_owned()),
                pair(connection.src_path.clone(), connection.dst_path.clone())
            );
            assert_eq!(edge.length_nm(), Some(connection.length_nm.unwrap().nm()));
            *seen += 1;
        }
    }
    for (connection, seen) in expected.values() {
        assert_eq!(*seen, usize::from(connection.positions));
    }
}

#[test]
fn independent_hypercube_specializations_preserve_ports_and_graph_cables() {
    let a = source(2, 2).replace("module design;", "module cube_a;");
    let b = source(4, 6).replace("module design;", "module cube_b;");
    let model = compile(&format!(
        "{a}\n{b}\nmodule design; cube_a a(); cube_b b(); endmodule"
    ))
    .unwrap();
    let mut expected = oracle(2, "a/", 0);
    expected.extend(oracle(4, "b/", 0));
    assert_eq!(physical_endpoints(&model), expected);
    assert_graph_cable_inventory(&model);
}

#[test]
fn invalid_hypercube_dimensions_length_and_port_budget_fail_explicitly() {
    for (params, diagnostic) in [
        (
            ".DIMENSIONS(0),.PORTS_PER_NODE(1),.LENGTH_MM(2000)",
            "rt_error_invalid_hypercube_dimensions_or_length",
        ),
        (
            ".DIMENSIONS(-1),.PORTS_PER_NODE(1),.LENGTH_MM(2000)",
            "rt_error_invalid_hypercube_dimensions_or_length",
        ),
        (
            ".DIMENSIONS(31),.PORTS_PER_NODE(1),.LENGTH_MM(2000)",
            "rt_error_invalid_hypercube_dimensions_or_length",
        ),
        (
            ".DIMENSIONS(3),.PORTS_PER_NODE(3),.LENGTH_MM(0)",
            "rt_error_invalid_hypercube_dimensions_or_length",
        ),
        (
            ".DIMENSIONS(3),.PORTS_PER_NODE(2),.LENGTH_MM(2000)",
            "rt_error_hypercube_ports_per_node",
        ),
        (
            ".DIMENSIONS(3),.PORTS_PER_NODE(0),.LENGTH_MM(2000)",
            "rt_error_hypercube_ports_per_node",
        ),
    ] {
        let source = format!("module design; rt_hypercube_links #({params}) topology(); endmodule");
        let error = compile(&source).err().expect("invalid hypercube must fail");
        assert!(
            format!("{error:#}").contains(diagnostic),
            "{params}: {error:#}"
        );
    }
}

#[test]
fn shipped_hypercube_project_has_exact_four_dimensional_connectivity() {
    let entry = root().join("examples/designs/hypercube/design.v");
    assert!(entry.is_file(), "missing runnable hypercube project");
    let model = build_entry(&entry).unwrap();
    assert_eq!(physical_endpoints(&model), oracle(4, "", 0));
    assert_graph_cable_inventory(&model);
}

#[test]
fn shipped_cm2_smaller_variant_retains_only_explicit_corpus_facts() {
    let entry = root().join("examples/designs/cm2-hypercube/design.v");
    assert!(entry.is_file(), "missing runnable CM-2-style project");
    let dir = tempfile::tempdir().unwrap();
    copy_tree(&root().join("libraries"), &dir.path().join("libraries"));
    let example = dir.path().join("examples/designs/cm2-hypercube");
    copy_tree(entry.parent().unwrap(), &example);
    let manifest_path = example.join("design.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    manifest["parameters"] = serde_json::json!({"DIMENSIONS":3});
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let model = build_entry(&example.join("design.v")).unwrap();
    assert_eq!(model.fabric.switches.len(), 8);
    assert_eq!(model.fabric.computes.len(), 8);
    let mut expected = oracle(3, "", 11);
    for n in 0..8 {
        expected.insert(pair(
            format!("nodes[{n}]/endpoint/nic0"),
            format!("nodes[{n}]/router/p0"),
        ));
    }
    assert_eq!(physical_endpoints(&model), expected);
    assert!(model.fabric.switches.iter().all(|s| s.ports.len() == 14));
    assert!(model.fabric.switches.iter().all(|s| s.tier == "processor"));
    let link_classes = fabric_engine::term_graph::link_configurations(&model.stored).unwrap();
    assert!(!link_classes.is_empty());
    assert!(link_classes
        .iter()
        .all(|c| c.rate_bps == Some(1_000_000_000)));
    let tables = model.stored.component_tables().unwrap();
    let components: fabric_engine::verilog::BoundComponents = tables
        .component_bindings
        .keys()
        .map(|k| {
            let bound = fabric_engine::verilog_persistence::bound_from_tables(
                &tables.component_specifications,
                &tables.component_bindings,
                k,
            )
            .unwrap();
            (k.clone(), std::sync::Arc::new(bound))
        })
        .collect();
    for component in components.values() {
        assert!(component
            .modes
            .values()
            .all(|m| m.lanes.is_none()
                && m.protocol == fabric_verilog::specification::Protocol::Optical));
    }
    assert!(
        model.fabric.internal_topology.is_none(),
        "historical processor internals are not invented"
    );
    assert!(model
        .fabric
        .device_hardware_facts
        .values()
        .all(|facts| facts.configured_gpu_count.is_none() && facts.capacity_bytes.is_none()));
    assert_eq!(
        model
            .fabric
            .connections
            .iter()
            .filter(|c| c.length_nm.unwrap().nm() == 1000000000)
            .count(),
        8
    );
    assert_eq!(
        model
            .fabric
            .connections
            .iter()
            .filter(|c| c.length_nm.unwrap().nm() == 2000000000)
            .count(),
        12
    );
    assert_graph_cable_inventory(&model);
}

#[test]
fn full_cm2_project_has_exact_12d_native_graph_and_cables() {
    let model = build_entry(&root().join("examples/designs/cm2-hypercube/design.v")).unwrap();
    assert_eq!(model.fabric.switches.len(), 4096);
    assert_eq!(model.fabric.computes.len(), 4096);
    assert!(model
        .fabric
        .switches
        .iter()
        .all(|s| s.ports.len() == 14 && s.tier == "processor"));
    let mut expected = oracle(12, "", 2);
    assert_eq!(expected.len(), 24576);
    for n in 0..4096 {
        expected.insert(pair(
            format!("nodes[{n}]/endpoint/nic0"),
            format!("nodes[{n}]/router/p0"),
        ));
    }
    assert_eq!(physical_endpoints(&model), expected);
    assert_eq!(
        model
            .fabric
            .connections
            .iter()
            .filter(|c| c.length_nm.unwrap().nm() == 1000000000)
            .count(),
        4096
    );
    assert_eq!(
        model
            .fabric
            .connections
            .iter()
            .filter(|c| c.length_nm.unwrap().nm() == 2000000000)
            .count(),
        24576
    );
    assert!(
        fabric_engine::term_graph::link_configurations(&model.stored)
            .unwrap()
            .iter()
            .all(|c| c.rate_bps == Some(1_000_000_000))
    );
    assert_graph_cable_inventory(&model);
}
