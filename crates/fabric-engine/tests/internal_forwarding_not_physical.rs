//! RT-ARCH-036: same-device forwarding is a typed GraphIR relation. It has an
//! exact owner and no cable identity, so it never becomes a cable registry
//! row, a cable-cut candidate or a materialized (schedule) cable, while path
//! traversal still crosses it.
#![cfg(feature = "graph-lowering")]

use fabric_graph::{
    EdgeRelation, EdgeSink, FabricGraph, GraphBuilder, HierarchyNodeId, ReachabilityScopeContract,
    TopologyMetadata,
};
use fabric_model::schema::NodeKind;
use fabric_model::{
    CableMedium, ComputeDef, ConnectionDef, FabricDef, GraphHierarchyNodeDef, PortDef,
    PortDirection, SwitchDef,
};

fn port(index: u32, path: &str) -> PortDef {
    PortDef {
        index,
        path: path.into(),
        direction: PortDirection::Fabric,
    }
}

/// One switch, two hosts, two authored cables. Host A reaches host B only
/// through the switch's internal forwarding hub.
fn one_switch_fabric() -> FabricDef {
    let mut fabric = FabricDef::new("one-switch-forwarding");
    fabric.add_switch(SwitchDef {
        name: "switch".into(),
        path: "sw".into(),
        tier: "leaf".into(),
        num_ports: 2,
        ports: vec![port(0, "sw-a"), port(1, "sw-b")],
        ..SwitchDef::default()
    });
    for host in ["host-a", "host-b"] {
        fabric.add_compute(ComputeDef {
            name: host.into(),
            path: host.into(),
            num_nics: 1,
            ports: vec![port(0, &format!("{host}-nic"))],
            ..ComputeDef::default()
        });
    }
    for (host, switch_port, cable) in [("host-a", "sw-a", "cable-a"), ("host-b", "sw-b", "cable-b")]
    {
        fabric.add_connection(ConnectionDef {
            src_path: format!("{host}-nic"),
            dst_path: switch_port.into(),
            positions: 2,
            length_nm: Some(fabric_model::Length::from_cm(300).unwrap()),
            length_unknown: None,
            cable_name: Some(cable.into()),
            segment_cable_ids: Vec::new(),
            bundle_name: None,
            medium: CableMedium::Fiber,
            mate_key: None,
            polarity: None,
        });
    }
    // Physical connector ends for the two authored cables; materialized
    // (schedule) cables are exactly these mate pairs.
    for (host, switch_port, cable) in [("host-a", "sw-a", "cable-a"), ("host-b", "sw-b", "cable-b")]
    {
        for (end, bind) in [
            ("host", format!("{host}-nic")),
            ("switch", switch_port.into()),
        ] {
            fabric.connectors.push(fabric_model::ConnectorDef {
                authored_cable_id: None,
                id: format!("{cable}-{end}").as_str().into(),
                connector_type: "LcDuplex".into(),
                bind_port: Some(bind),
                parent: None,
                parent_index: None,
                position: None,
                mate_key: Some(cable.into()),
                bundle_name: None,
                label: None,
                label_positions: None,
                length_m: Some(3.0),
                part: None,
                medium: Some(CableMedium::Fiber),
            });
        }
    }
    let node = |path: &str, parent: Option<&str>, kind, order: u32| GraphHierarchyNodeDef {
        local_id: format!("n{order}"),
        path: path.into(),
        parent_path: parent.map(Into::into),
        kind,
        logical_plane_ordinal: None,
        sibling_order: order.saturating_sub(1),
        traversal_order: order,
    };
    fabric.graph_hierarchy = vec![
        node("root", None, NodeKind::Datacenter, 0),
        node("sw", Some("root"), NodeKind::Switch, 1),
        node("host-a", Some("root"), NodeKind::Compute, 2),
        node("host-b", Some("root"), NodeKind::Compute, 3),
    ];
    fabric
}

fn lower(fabric: &FabricDef) -> (tempfile::TempDir, FabricGraph) {
    let cardinality = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        directory.path(),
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
    let graph = FabricGraph::open(directory.path()).unwrap();
    (directory, graph)
}

#[test]
fn forwarding_has_exact_owner_and_no_physical_identity() {
    let fabric = one_switch_fabric();
    let (_directory, graph) = lower(&fabric);
    let owner = HierarchyNodeId::from_stable_name("sw");
    let mut forwarding = 0;
    let mut physical = 0;
    for edge in graph.edges() {
        match edge.relation() {
            EdgeRelation::InternalForwarding { owner: actual } => {
                forwarding += 1;
                assert_eq!(actual, owner);
                assert!(edge.attrs().is_none());
                assert!(edge.cable_id().is_none());
                assert!(edge.length_nm().is_none());
            }
            EdgeRelation::PhysicalCable => {
                physical += 1;
                assert!(edge.cable_id().is_some());
            }
            other => panic!("unexpected relation {other:?}"),
        }
    }
    assert_eq!(forwarding, 2, "one hub edge per switch port");
    assert_eq!(physical, 4, "two authored cables with two strands each");
}

#[test]
fn cable_registry_cuts_and_schedule_rows_contain_only_authored_cables() {
    let fabric = one_switch_fabric();
    let (_directory, graph) = lower(&fabric);

    // Cable-cut candidates are exactly the persisted registry.
    let registry = graph.cable_ids();
    assert_eq!(registry.len(), 2, "{registry:?}");
    for name in ["cable-a", "cable-b"] {
        assert_eq!(graph.fail_cable_by_name(name).unwrap().edges.len(), 2);
    }
    let simulator = fabric_analysis::FailureSimulator::new(&graph).unwrap();
    for cable in &registry {
        let impact = simulator.simulate_cable_cut(*cable).unwrap();
        assert!(impact.causes_partition, "each authored cable is a real cut");
    }
    let batch = fabric_analysis::failure::BatchFailureAnalysis::new(&graph)
        .unwrap()
        .analyze_all_cable_failures()
        .unwrap();
    assert!(batch.iter().all(|(cable, _)| registry.contains(cable)));

    // Schedule rows are derived from materialized cables, which have no
    // forwarding representation at all.
    let materialized =
        fabric_engine::materialization::materialize(&fabric, Default::default()).unwrap();
    assert_eq!(
        materialized.cables.len(),
        2,
        "one materialized cable per authored mate pair, none for forwarding"
    );
}

#[test]
fn traversal_crosses_same_owner_forwarding() {
    let fabric = one_switch_fabric();
    let (_directory, graph) = lower(&fabric);
    let a = graph.vertex_by_path("host-a-nic").unwrap().index();
    let b = graph.vertex_by_path("host-b-nic").unwrap().index();
    let reach = fabric_analysis::bfs_reachable(&graph, a);
    assert!(
        reach.is_reachable(b),
        "host B is reachable only through the hub"
    );
    let hub = graph.vertex_by_path("sw#crossbar").unwrap().index();
    let mut failed = fabric_graph::FailureSet::new();
    failed.vertices.insert(hub);
    let without_hub = fabric_analysis::bfs_reachable_excluding(&graph, a, &failed);
    assert!(
        !without_hub.is_reachable(b),
        "the only A-B path is internal forwarding"
    );
}
