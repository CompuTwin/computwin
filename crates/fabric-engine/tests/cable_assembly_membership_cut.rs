//! RT-ARCH-105 schema 2 membership (RT-ARCH-119 reuse): an assembly that owns
//! authored binary member segments is one failure identity. Cutting it in
//! GraphIR fails exactly its members' connections, each once; cutting one
//! member fails only that member's connection; an unrelated row is untouched.
use fabric_graph::{
    EdgeSink, FabricGraph, GraphBuilder, ReachabilityScopeContract, TopologyMetadata,
};
use fabric_model::cable_assembly::{
    validate_cable_assemblies, AssemblyMember, AssemblyTerminalRole, AssemblyTermination,
    CableAssemblyDef, CableAssemblyTerminal, CABLE_ASSEMBLY_SCHEMA_VERSION,
};
use fabric_model::schema::NodeKind;
use fabric_model::{
    connector_id, CableMedium, ComputeDef, ConnectionDef, ConnectorDef, FabricDef,
    GraphHierarchyNodeDef, PortDef, PortDirection, SwitchDef,
};

fn port(path: String, index: u32, direction: PortDirection) -> PortDef {
    PortDef {
        index,
        path,
        direction,
    }
}

fn end(row: &str, own: &str, peer: &str) -> ConnectorDef {
    ConnectorDef {
        authored_cable_id: Some(row.into()),
        id: connector_id::direct(own, peer),
        connector_type: "LcDuplex".into(),
        bind_port: Some(own.into()),
        parent: None,
        parent_index: None,
        position: None,
        mate_key: Some(row.into()),
        bundle_name: None,
        label: None,
        label_positions: None,
        length_m: Some(1.0),
        part: None,
        medium: Some(CableMedium::Fiber),
    }
}

fn grouped(id: &str) -> CableAssemblyTerminal {
    CableAssemblyTerminal {
        id: id.into(),
        role: AssemblyTerminalRole::Peer,
        connector_type: None,
        positions: 2,
        termination: AssemblyTermination::Grouped {},
    }
}

/// Three rows node{i}.nic0 - leaf0.p{i}; the cartridge owns rows r0 and r1.
fn fabric() -> FabricDef {
    let mut fabric = FabricDef::new("membership-cut-fixture");
    fabric.add_switch(SwitchDef {
        name: "leaf0".into(),
        path: "dc.leaf0".into(),
        tier: "leaf".into(),
        num_ports: 3,
        populated_ports: None,
        ports: (0..3)
            .map(|i| port(format!("dc.leaf0.p{i}"), i, PortDirection::Down))
            .collect(),
        location: None,
        position_3d: None,
        part: None,
        height_u: Some(1),
    });
    for i in 0..3u32 {
        let (nic, leaf, row) = (
            format!("dc.node{i}.nic0"),
            format!("dc.leaf0.p{i}"),
            format!("r{i}"),
        );
        fabric.add_compute(ComputeDef {
            name: format!("node{i}"),
            path: format!("dc.node{i}"),
            num_nics: 1,
            ports: vec![port(nic.clone(), 0, PortDirection::Up)],
            num_nvlink_ports: 0,
            nvlink_ports: Vec::new(),
            location: None,
            position_3d: None,
            part: None,
            height_u: Some(1),
        });
        let mut segments = vec![row.clone()];
        if i < 2 {
            segments.push("cart".into());
        }
        fabric.add_connection(ConnectionDef {
            src_path: nic.clone(),
            dst_path: leaf.clone(),
            positions: 2,
            length_nm: Some(fabric_model::Length::from_cm(100).unwrap()),
            length_unknown: None,
            cable_name: None,
            segment_cable_ids: segments,
            bundle_name: None,
            medium: CableMedium::Fiber,
            mate_key: None,
            polarity: None,
        });
        fabric.add_connector(end(&row, &nic, &leaf));
        fabric.add_connector(end(&row, &leaf, &nic));
    }
    fabric.cable_assemblies = vec![CableAssemblyDef {
        schema_version: CABLE_ASSEMBLY_SCHEMA_VERSION,
        id: "cart".into(),
        part: None,
        medium: CableMedium::Fiber,
        length_nm: None,
        terminals: vec![grouped("node_side"), grouped("leaf_side")],
        strands: Vec::new(),
        members: ["r0", "r1"]
            .iter()
            .map(|row| AssemblyMember {
                segment_cable_id: (*row).into(),
                a_terminal: "node_side".into(),
                b_terminal: "leaf_side".into(),
            })
            .collect(),
    }];
    let nodes = std::iter::once(("leaf0".to_owned(), "dc.leaf0".to_owned(), NodeKind::Switch))
        .chain((0..3).map(|i| (format!("node{i}"), format!("dc.node{i}"), NodeKind::Compute)));
    for (order, (name, path, kind)) in nodes.enumerate() {
        fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
            local_id: name,
            path,
            parent_path: None,
            kind,
            logical_plane_ordinal: None,
            sibling_order: order as u32,
            traversal_order: order as u32,
        });
    }
    fabric
}

fn graph(fabric: &FabricDef) -> (tempfile::TempDir, FabricGraph) {
    let dir = tempfile::TempDir::new().unwrap();
    let cardinality = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        dir.path(),
        TopologyMetadata {
            name: fabric.name.clone(),
            num_vertices: cardinality.num_vertices,
            estimated_edges: cardinality.num_edges,
        },
        cardinality.num_cables,
    )
    .unwrap();
    fabric_engine::lower_fabric_to_graph(fabric, ReachabilityScopeContract::Global, &mut builder)
        .unwrap();
    builder.finish().unwrap();
    let graph = FabricGraph::open(dir.path()).unwrap();
    (dir, graph)
}

#[test]
fn cutting_a_membership_assembly_fails_exactly_its_members_once() {
    let fabric = fabric();
    validate_cable_assemblies(
        &fabric,
        &fabric_model::breakout::CheckedConnectorCatalog::select_builtin().unwrap(),
    )
    .unwrap();
    let (_dir, graph) = graph(&fabric);
    let edges = |cable: &str| graph.fail_cable_by_name(cable).unwrap().edges;
    let (cart, r0, r1, r2) = (edges("cart"), edges("r0"), edges("r1"), edges("r2"));
    assert!(!r0.is_empty() && r0.len() == r1.len() && r1.len() == r2.len());
    assert!(r0.is_disjoint(&r1) && r0.is_disjoint(&r2) && r1.is_disjoint(&r2));
    assert_eq!(cart, &r0 | &r1);
    assert!(cart.is_disjoint(&r2));
}
