//! RT-ARCH-368: no current GraphIR format binds a `physical/` cable index to
//! its lower witness, and no production producer writes one. A `physical/`
//! directory beside a current-format graph is therefore unbound evidence: it
//! must fail open with a typed error and never be read silently.

use fabric_graph::{
    BundleType, ConnectorType, EdgeAttrs, EdgeId, EdgeSink, FabricGraph, GraphBuilder, GraphError,
    HierarchyKind, HierarchyNodeId, HierarchyNodeSpec, NodeType, PhysicalIndexBuilder,
    ReachabilityScopeContract, TopologyMetadata, VertexAttrs, VertexId,
};
use tempfile::TempDir;

fn current_graph() -> TempDir {
    let dir = TempDir::new().unwrap();
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "unbound-physical".into(),
            num_vertices: 2,
            estimated_edges: 1,
        },
    )
    .unwrap();
    let root = HierarchyNodeId::from_stable_name("root");
    let owner = HierarchyNodeId::from_stable_name("owner");
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(root, None, HierarchyKind::Datacenter, 0, 0, "root"),
                HierarchyNodeSpec::new(owner, Some(root), HierarchyKind::Compute, 0, 1, "owner"),
            ],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for path in ["owner.nic0", "owner.nic1"] {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(NodeType::GenericPort, path).with_parent_id(owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    let (a, b) = (
        VertexId::from_path("owner.nic0"),
        VertexId::from_path("owner.nic1"),
    );
    builder
        .add_edge(
            EdgeId::from_vertices(a, b, 0),
            a,
            b,
            EdgeAttrs::new("cable-0", 0, 100),
        )
        .unwrap();
    builder.finish().unwrap();
    dir
}

fn plant_physical_index(graph_dir: &std::path::Path) {
    let mut physical = PhysicalIndexBuilder::new();
    let bundle = physical.add_bundle("planted", BundleType::Conduit).unwrap();
    let a = physical
        .add_connector("planted-a", ConnectorType::LcDuplex)
        .unwrap();
    let b = physical
        .add_connector("planted-b", ConnectorType::LcDuplex)
        .unwrap();
    let cable = physical.add_cable("cable-0", a, b, Some(bundle)).unwrap();
    physical.add_strand(cable, 0, a, 0, b, 0, 100).unwrap();
    physical.write(&graph_dir.join("physical")).unwrap();
}

#[test]
fn current_graph_without_physical_index_opens() {
    let dir = current_graph();
    let graph = FabricGraph::open(dir.path()).unwrap();
    assert!(graph.physical().is_none());
}

#[test]
fn planted_physical_index_beside_a_current_graph_fails_open() {
    let dir = current_graph();
    let version = FabricGraph::open(dir.path()).unwrap().metadata().version;
    plant_physical_index(dir.path());
    match FabricGraph::open(dir.path()) {
        Ok(graph) => panic!(
            "unbound physical index was read silently (physical present: {})",
            graph.physical().is_some()
        ),
        Err(GraphError::UnboundEvidence {
            evidence,
            format_version,
        }) => {
            assert_eq!(evidence, "physical cable index");
            assert_eq!(format_version, version);
        }
        Err(other) => panic!("expected typed unbound-evidence error, got {other}"),
    }
}

/// RT-ARCH-779: a `hierarchy/` index is unbound evidence too. A
/// planted, internally valid empty index must fail open, never be read.
#[test]
fn planted_hierarchy_index_beside_a_current_graph_fails_open() {
    let dir = current_graph();
    let version = FabricGraph::open(dir.path()).unwrap().metadata().version;
    let hierarchy = dir.path().join("hierarchy");
    std::fs::create_dir(&hierarchy).unwrap();
    std::fs::write(
        hierarchy.join("meta.json"),
        r#"{"format_version":1,"physical_id_derivation_version":1,"strands":0,"cables":0,"bundles":0}"#,
    )
    .unwrap();
    for file in [
        "strand_attrs.bin",
        "cables.bin",
        "bundles.bin",
        "cable_names.txt",
        "bundle_names.txt",
    ] {
        std::fs::write(hierarchy.join(file), b"").unwrap();
    }
    match FabricGraph::open(dir.path()) {
        Ok(_) => panic!("unbound hierarchy index was read silently"),
        Err(GraphError::UnboundEvidence {
            evidence,
            format_version,
        }) => {
            assert_eq!(evidence, "hierarchy index");
            assert_eq!(format_version, version);
        }
        Err(other) => panic!("expected typed unbound-evidence error, got {other}"),
    }
}
