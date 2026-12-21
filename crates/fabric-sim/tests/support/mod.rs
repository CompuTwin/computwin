//! Native Verilog fixtures shared by the simulation integration tests.
#![allow(dead_code)]
use fabric_model::{FabricDef, MaterializedView};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};
use std::{fs, path::PathBuf};

pub fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn build_fabric(entry: &std::path::Path) -> anyhow::Result<FabricDef> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    let archive = tempfile::tempdir()?;
    physical::build_archive(entry, archive.path(), ConstraintMode::Strict, false)?;
    let (_seal, db) = physical::open_archive(archive.path())?;
    physical::load_primary(&db)?.fabric()
}

/// Compile the native Verilog project `examples/designs/<name>` once per test
/// binary; concurrent elaborations would compete for the elaborator budget.
pub fn native_fabric(name: &str) -> FabricDef {
    static CACHE: OnceLock<Mutex<BTreeMap<String, FabricDef>>> = OnceLock::new();
    let mut cache = CACHE.get_or_init(Default::default).lock().unwrap();
    cache
        .entry(name.to_string())
        .or_insert_with(|| {
            build_fabric(&workspace_root().join(format!("examples/designs/{name}/design.v")))
                .unwrap_or_else(|error| panic!("{name}: native compile: {error:#}"))
        })
        .clone()
}

/// Compile a native project with the service-machine library, persist it,
/// drop the source and restore it, then materialize: the source-free path.
pub fn native_materialized(name: &str) -> MaterializedView {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    let root = workspace_root();
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    let archive = dir.path().join("archive");
    fs::create_dir_all(source.join("lib")).unwrap();
    let original = root.join(format!("examples/designs/{name}"));
    for file in ["design.v", "specifications.json", "constraints.tcl"] {
        fs::copy(original.join(file), source.join(file)).unwrap();
    }
    fs::copy(
        root.join("libraries/devices/service_machines.v"),
        source.join("lib/services.v"),
    )
    .unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
    manifest["library_dirs"] = json!(["lib"]);
    fs::write(
        source.join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    physical::build_archive(
        &source.join("design.v"),
        &archive,
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    fs::remove_dir_all(source).unwrap();
    let (_seal, db) = physical::open_archive(&archive).unwrap();
    let restored = physical::load_primary(&db).unwrap().fabric().unwrap();
    fabric_engine::materialization::materialize(&restored, Default::default()).unwrap()
}

/// Lower the native project `examples/designs/<name>` into a GraphIR file in a
/// fresh TempDir. Keep the TempDir alive as long as the graph.
pub fn native_graph(name: &str) -> (tempfile::TempDir, std::sync::Arc<fabric_graph::FabricGraph>) {
    use fabric_graph::EdgeSink;
    let fabric = native_fabric(name);
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("fixture.graph");
    let cardinality = fabric_engine::graph_lowering_cardinality(&fabric).unwrap();
    let mut builder = fabric_graph::GraphBuilder::new_with_exact_lowering_capacity(
        &path,
        fabric_graph::TopologyMetadata {
            name: fabric.name.clone(),
            num_vertices: cardinality.num_vertices,
            estimated_edges: cardinality.num_edges,
        },
        cardinality.num_cables,
    )
    .unwrap();
    fabric_engine::lower_fabric_to_graph(
        &fabric,
        fabric_engine::native_reachability_scope_contract(&fabric).unwrap(),
        &mut builder,
    )
    .unwrap();
    builder.finish().unwrap();
    let graph = std::sync::Arc::new(fabric_graph::FabricGraph::open(&path).unwrap());
    (dir, graph)
}

/// The ComputeNic vertex owned by the device whose path starts with `owner/`.
pub fn nic(graph: &fabric_graph::FabricGraph, owner: &str) -> u32 {
    let prefix = format!("{owner}/");
    let found: Vec<u32> = (0..graph.num_vertices() as u32)
        .filter(|&v| {
            let vertex = graph.vertex(v).unwrap();
            vertex.node_type() == fabric_graph::NodeType::ComputeNic
                && vertex.path().starts_with(&prefix)
        })
        .collect();
    assert_eq!(found.len(), 1, "exactly one NIC under {owner}: {found:?}");
    found[0]
}

/// Two ComputeNic vertices (0 and 1) joined by one direct cable, under a
/// global reachability scope.
pub fn direct_pair() -> (tempfile::TempDir, std::sync::Arc<fabric_graph::FabricGraph>) {
    use fabric_graph::{
        EdgeAttrs, EdgeId, EdgeSink, GraphBuilder, HierarchyKind, HierarchyNodeId,
        HierarchyNodeSpec, NodeType, ReachabilityScopeContract, TopologyMetadata, VertexAttrs,
        VertexId,
    };
    let dir = tempfile::TempDir::new().unwrap();
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "direct-pair".into(),
            num_vertices: 2,
            estimated_edges: 1,
        },
    )
    .unwrap();
    let root = HierarchyNodeId::from_stable_name("direct-pair-root");
    let owners = [
        HierarchyNodeId::from_stable_name("direct-pair-a"),
        HierarchyNodeId::from_stable_name("direct-pair-b"),
    ];
    let vertices = [VertexId::from_path("port-a"), VertexId::from_path("port-b")];
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(root, None, HierarchyKind::Datacenter, 0, 0, "root"),
                HierarchyNodeSpec::new(owners[0], Some(root), HierarchyKind::Compute, 0, 1, "a"),
                HierarchyNodeSpec::new(owners[1], Some(root), HierarchyKind::Compute, 1, 2, "b"),
            ],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for index in 0..2 {
        builder
            .add_vertex(
                vertices[index],
                VertexAttrs::new(NodeType::ComputeNic, ["port-a", "port-b"][index])
                    .with_parent_id(owners[index]),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    builder
        .add_edge(
            EdgeId::from_vertices(vertices[0], vertices[1], 0),
            vertices[0],
            vertices[1],
            EdgeAttrs::new("direct-test-cable", 0, 100),
        )
        .unwrap();
    builder.finish().unwrap();
    let graph = std::sync::Arc::new(fabric_graph::FabricGraph::open(dir.path()).unwrap());
    (dir, graph)
}

/// Disable every source and step until no packet is queued or in flight.
///
/// # Panics
/// If the network has not drained after `max_ticks` further ticks.
pub fn drain(
    engine: &mut fabric_sim::engine::SimEngine<fabric_sim::machines::UnifiedSm>,
    max_ticks: u64,
) {
    use fabric_sim::machines::traffic_source::SourceConfig;
    use fabric_sim::machines::TAG_SOURCE;
    for config in engine.configs_mut() {
        if config.tag == TAG_SOURCE {
            let inner: &mut SourceConfig =
                bytemuck::from_bytes_mut(&mut config.data[..std::mem::size_of::<SourceConfig>()]);
            inner.send_interval = 0;
        }
    }
    for _ in 0..max_ticks {
        let balance = engine.packet_balance();
        if balance.queued + balance.in_flight == 0 {
            return;
        }
        engine.step();
    }
    let balance = engine.packet_balance();
    assert_eq!(
        balance.queued + balance.in_flight,
        0,
        "network did not drain in {max_ticks} ticks: {balance:?}"
    );
}

/// Declared reachability scope of a [`two_tier`] fixture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TwoTierScope {
    /// Every NIC must reach every other NIC.
    Global,
    /// One domain per plane, holding that plane's NICs.
    PerPlane,
    /// Every NIC is its own domain, as machine-scope designs declare.
    Singletons,
}

/// A typed synthetic leaf-spine fabric of `planes` disjoint planes. Each plane
/// has `leaves` Leaf-tier switches with `nics_per_leaf` single-NIC computes
/// each, and `spines` Spine-tier switches; leaf uplink `u` goes to spine
/// `u % spines`. Every switch has a crossbar joining its ports. Vertices are
/// ordered NICs, then leaf ports, then spine ports, so NodeType runs stay
/// contiguous; each switch's crossbar follows its ports.
pub fn two_tier(
    leaves: usize,
    nics_per_leaf: usize,
    spines: usize,
    uplinks_per_leaf: usize,
    planes: usize,
    scope: TwoTierScope,
) -> (tempfile::TempDir, std::sync::Arc<fabric_graph::FabricGraph>) {
    use fabric_graph::{
        HierarchyKind, HierarchyNodeId, HierarchyNodeSpec, NodeType, ReachabilityDomain,
        ReachabilityScopeContract, SwitchTierAssignment, SwitchTierRole, VertexId,
    };
    let root = HierarchyNodeId::from_stable_name("two-tier-root");
    let mut nodes = vec![HierarchyNodeSpec::new(
        root,
        None,
        HierarchyKind::Datacenter,
        0,
        0,
        "root",
    )];
    let mut add_node = |name: &str, kind: HierarchyKind, tier: Option<SwitchTierAssignment>| {
        let id = HierarchyNodeId::from_stable_name(name);
        let order = nodes.len() as u32;
        nodes.push(
            HierarchyNodeSpec::new(id, Some(root), kind, order - 1, order, name)
                .with_switch_tier(tier),
        );
        id
    };
    let leaf_tier = || {
        Some(SwitchTierAssignment {
            ordinal: 0,
            role: SwitchTierRole::Leaf,
            name: "leaf".into(),
        })
    };
    let spine_tier = || {
        Some(SwitchTierAssignment {
            ordinal: 1,
            role: SwitchTierRole::Spine,
            name: "spine".into(),
        })
    };

    // (path, node type, owner)
    let mut vertices: Vec<(String, NodeType, HierarchyNodeId)> = Vec::new();
    // (a, b, cable name)
    let mut cables: Vec<(String, String, String)> = Vec::new();
    // (port, crossbar, owner)
    let mut forwarding: Vec<(String, String, HierarchyNodeId)> = Vec::new();
    let mut domains: Vec<Vec<VertexId>> = Vec::new();

    for plane in 0..planes {
        let mut members = Vec::new();
        for leaf in 0..leaves {
            for n in 0..nics_per_leaf {
                let host = format!("p{plane}/host{leaf}_{n}");
                let owner = add_node(&host, HierarchyKind::Compute, None);
                let nic = format!("{host}/nic0");
                members.push(VertexId::from_path(&nic));
                vertices.push((nic.clone(), NodeType::ComputeNic, owner));
                cables.push((
                    nic,
                    format!("p{plane}/leaf{leaf}/p{n}"),
                    format!("p{plane}/host{leaf}_{n}/cable"),
                ));
            }
        }
        domains.push(members);
    }
    let mut switch =
        |name: String,
         node_type: NodeType,
         tier: Option<SwitchTierAssignment>,
         ports: usize,
         vertices: &mut Vec<(String, NodeType, HierarchyNodeId)>| {
            let owner = add_node(&name, HierarchyKind::Switch, tier);
            let crossbar = format!("{name}#crossbar");
            for p in 0..ports {
                let port = format!("{name}/p{p}");
                vertices.push((port.clone(), node_type, owner));
                forwarding.push((port, crossbar.clone(), owner));
            }
            vertices.push((crossbar, NodeType::CrossbarPort, owner));
        };
    for plane in 0..planes {
        for leaf in 0..leaves {
            switch(
                format!("p{plane}/leaf{leaf}"),
                NodeType::LeafPort,
                leaf_tier(),
                nics_per_leaf + uplinks_per_leaf,
                &mut vertices,
            );
        }
    }
    let mut spine_ports = vec![0usize; spines];
    let mut uplinks = Vec::new();
    for leaf in 0..leaves {
        for u in 0..uplinks_per_leaf {
            let spine = u % spines;
            uplinks.push((leaf, u, spine, spine_ports[spine]));
            spine_ports[spine] += 1;
        }
    }
    for plane in 0..planes {
        for (spine, &ports) in spine_ports.iter().enumerate() {
            switch(
                format!("p{plane}/spine{spine}"),
                NodeType::SpinePort,
                spine_tier(),
                ports,
                &mut vertices,
            );
        }
        for &(leaf, u, spine, port) in &uplinks {
            cables.push((
                format!("p{plane}/leaf{leaf}/p{}", nics_per_leaf + u),
                format!("p{plane}/spine{spine}/p{port}"),
                format!("p{plane}/leaf{leaf}/uplink{u}"),
            ));
        }
    }

    let contract = match scope {
        TwoTierScope::Global => ReachabilityScopeContract::Global,
        TwoTierScope::PerPlane => ReachabilityScopeContract::Domains(
            domains.into_iter().map(ReachabilityDomain::new).collect(),
        ),
        TwoTierScope::Singletons => ReachabilityScopeContract::Domains(
            domains
                .into_iter()
                .flatten()
                .map(|nic| ReachabilityDomain::new(vec![nic]))
                .collect(),
        ),
    };
    assemble("two-tier", nodes, &vertices, &cables, &forwarding, contract)
}

/// Build a typed graph from explicit hierarchy rows, vertices
/// `(path, node type, owner)`, cables `(a, b, cable name)` and crossbar
/// forwarding edges `(port, crossbar, owner)`.
pub fn assemble(
    name: &str,
    nodes: Vec<fabric_graph::HierarchyNodeSpec>,
    vertices: &[(
        String,
        fabric_graph::NodeType,
        fabric_graph::HierarchyNodeId,
    )],
    cables: &[(String, String, String)],
    forwarding: &[(String, String, fabric_graph::HierarchyNodeId)],
    contract: fabric_graph::ReachabilityScopeContract,
) -> (tempfile::TempDir, std::sync::Arc<fabric_graph::FabricGraph>) {
    use fabric_graph::{
        EdgeAttrs, EdgeId, EdgeSink, GraphBuilder, TopologyMetadata, VertexAttrs, VertexId,
    };
    let dir = tempfile::TempDir::new().unwrap();
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: name.into(),
            num_vertices: vertices.len() as u64,
            estimated_edges: (cables.len() + forwarding.len()) as u64,
        },
    )
    .unwrap();
    builder.set_typed_identity(nodes, contract).unwrap();
    for (path, node_type, owner) in vertices {
        builder
            .add_vertex(
                VertexId::from_path(path),
                VertexAttrs::new(*node_type, path.as_str()).with_parent_id(*owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for (a, b, cable) in cables {
        let (a, b) = (VertexId::from_path(a), VertexId::from_path(b));
        builder
            .add_edge(
                EdgeId::from_vertices(a, b, 0),
                a,
                b,
                EdgeAttrs::new(cable.as_str(), 0, 100),
            )
            .unwrap();
    }
    for (index, (port, crossbar, owner)) in forwarding.iter().enumerate() {
        let (port, crossbar) = (VertexId::from_path(port), VertexId::from_path(crossbar));
        builder
            .add_forwarding_edge(
                EdgeId::from_vertices(port, crossbar, index as u16),
                port,
                crossbar,
                *owner,
            )
            .unwrap();
    }
    builder.finish().unwrap();
    let graph = std::sync::Arc::new(fabric_graph::FabricGraph::open(dir.path()).unwrap());
    (dir, graph)
}

/// Sender NIC `s` on untiered switch A, idle NIC `x` cabled to both A and B,
/// target NIC `t` on B, and a longer switch path A-C-B. Every switch owns
/// GenericPort ports and a crossbar. Returns the graph and `(s, x, t)`.
pub fn dual_homed() -> (
    tempfile::TempDir,
    std::sync::Arc<fabric_graph::FabricGraph>,
    (u32, u32, u32),
) {
    use fabric_graph::{HierarchyKind, HierarchyNodeId, HierarchyNodeSpec, NodeType};
    let root = HierarchyNodeId::from_stable_name("dual-root");
    let mut nodes = vec![HierarchyNodeSpec::new(
        root,
        None,
        HierarchyKind::Datacenter,
        0,
        0,
        "root",
    )];
    let mut node = |name: &str, kind: HierarchyKind| {
        let id = HierarchyNodeId::from_stable_name(name);
        let order = nodes.len() as u32;
        nodes.push(HierarchyNodeSpec::new(
            id,
            Some(root),
            kind,
            order - 1,
            order,
            name,
        ));
        id
    };
    let mut vertices = Vec::new();
    for host in ["s", "x", "t"] {
        let owner = node(host, HierarchyKind::Compute);
        vertices.push((format!("{host}/nic"), NodeType::ComputeNic, owner));
    }
    let mut forwarding = Vec::new();
    for (switch, ports) in [("A", 3), ("B", 3), ("C", 2)] {
        let owner = node(switch, HierarchyKind::Switch);
        for p in 0..ports {
            let port = format!("{switch}/p{p}");
            vertices.push((port.clone(), NodeType::GenericPort, owner));
            forwarding.push((port, format!("{switch}#crossbar"), owner));
        }
        vertices.push((format!("{switch}#crossbar"), NodeType::CrossbarPort, owner));
    }
    let cable = |a: &str, b: &str| (a.to_string(), b.to_string(), format!("{a}--{b}"));
    let cables = vec![
        cable("s/nic", "A/p0"),
        cable("x/nic", "A/p1"),
        cable("x/nic", "B/p0"),
        cable("t/nic", "B/p1"),
        cable("A/p2", "C/p0"),
        cable("C/p1", "B/p2"),
    ];
    let (dir, graph) = assemble(
        "dual-homed",
        nodes,
        &vertices,
        &cables,
        &forwarding,
        fabric_graph::ReachabilityScopeContract::Global,
    );
    let index = |path: &str| graph.vertex_by_path(path).unwrap().index();
    let ends = (index("s/nic"), index("x/nic"), index("t/nic"));
    (dir, graph, ends)
}
