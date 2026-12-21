#![cfg(feature = "graph-lowering")]

use fabric_graph::{
    CableId, EdgeId, EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyNodeId,
    ReachabilityDomain, ReachabilityScopeContract, TopologyMetadata, VertexId,
};
use fabric_model::schema::NodeKind;
use fabric_model::{
    CableMedium, ComputeDef, ConnectionDef, ConnectorDef, FabricDef, GraphHierarchyNodeDef,
    PortDef, PortDirection, SwitchDef,
};

fn exact_fabric() -> FabricDef {
    let root = "opaque-root";
    let switch = "opaque-switch";
    let compute = "opaque-compute";
    let mut fabric = FabricDef::new("lowering-parity");
    fabric.add_switch(SwitchDef {
        name: "display switch".into(),
        path: switch.into(),
        tier: "leaf".into(),
        num_ports: 2,
        ports: vec![
            PortDef {
                index: 0,
                path: "switch-port-alpha".into(),
                direction: PortDirection::Down,
            },
            PortDef {
                index: 1,
                path: "switch-port-beta".into(),
                direction: PortDirection::Up,
            },
        ],
        ..SwitchDef::default()
    });
    fabric.add_compute(ComputeDef {
        name: "display compute".into(),
        path: compute.into(),
        num_nics: 1,
        ports: vec![PortDef {
            index: 0,
            path: "compute-port-omega".into(),
            direction: PortDirection::Up,
        }],
        ..ComputeDef::default()
    });
    fabric.add_connection(ConnectionDef {
        src_path: "compute-port-omega".into(),
        dst_path: "switch-port-alpha".into(),
        positions: 2,
        length_nm: Some(fabric_model::Length::from_cm(375).unwrap()),
        length_unknown: None,
        cable_name: Some("logical-cable".into()),
        segment_cable_ids: vec!["patch-a".into(), "trunk".into(), "patch-b".into()],
        bundle_name: None,
        medium: CableMedium::Fiber,
        mate_key: Some("exact-mate".into()),
        polarity: None,
    });
    fabric.graph_hierarchy = vec![
        GraphHierarchyNodeDef {
            local_id: "authored-root".into(),
            path: root.into(),
            parent_path: None,
            kind: NodeKind::Datacenter,
            logical_plane_ordinal: None,
            sibling_order: 0,
            traversal_order: 0,
        },
        GraphHierarchyNodeDef {
            local_id: "authored-switch".into(),
            path: switch.into(),
            parent_path: Some(root.into()),
            kind: NodeKind::Switch,
            logical_plane_ordinal: None,
            sibling_order: 0,
            traversal_order: 1,
        },
        GraphHierarchyNodeDef {
            local_id: "authored-compute".into(),
            path: compute.into(),
            parent_path: Some(root.into()),
            kind: NodeKind::Compute,
            logical_plane_ordinal: None,
            sibling_order: 1,
            traversal_order: 2,
        },
    ];
    fabric
}

fn builder_for<'a>(fabric: &FabricDef, directory: &'a tempfile::TempDir) -> GraphBuilder {
    let cardinality = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    GraphBuilder::new_with_exact_lowering_capacity(
        directory.path(),
        TopologyMetadata {
            name: fabric.name.clone(),
            num_vertices: cardinality.num_vertices,
            estimated_edges: cardinality.num_edges,
        },
        cardinality.num_cables,
    )
    .unwrap()
}

fn multi_crossbar_fabric() -> FabricDef {
    let root = "determinism-root";
    let mut fabric = FabricDef::new("crossbar-lowering-determinism");
    fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
        local_id: "authored-root".into(),
        path: root.into(),
        parent_path: None,
        kind: NodeKind::Datacenter,
        logical_plane_ordinal: None,
        sibling_order: 0,
        traversal_order: 0,
    });

    for index in 0..16 {
        let path = format!("opaque-switch-{index:02}");
        fabric.add_switch(SwitchDef {
            name: format!("display switch {index}"),
            path: path.clone(),
            tier: "leaf".into(),
            num_ports: 2,
            ports: (0..2)
                .map(|port_index| PortDef {
                    index: port_index,
                    path: format!("{path}.port-{port_index}"),
                    direction: PortDirection::Fabric,
                })
                .collect(),
            ..SwitchDef::default()
        });
        fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
            local_id: format!("authored-switch-{index}"),
            path,
            parent_path: Some(root.into()),
            kind: NodeKind::Switch,
            logical_plane_ordinal: None,
            sibling_order: index,
            traversal_order: index + 1,
        });
    }

    fabric
}

fn graph_artifact_manifest(fabric: &FabricDef) -> Vec<(std::path::PathBuf, u64, String)> {
    let directory = tempfile::tempdir().unwrap();
    let mut builder = builder_for(fabric, &directory);
    fabric_engine::lower_fabric_to_graph(fabric, ReachabilityScopeContract::Global, &mut builder)
        .unwrap();
    builder.finish().unwrap();
    let graph = FabricGraph::open(directory.path()).unwrap();
    graph
        .artifact_snapshot()
        .entries()
        .iter()
        .filter_map(|entry| {
            entry.file().map(|file| {
                let (size, digest) = file.sha256_digest().unwrap();
                (entry.relative_path().to_path_buf(), size, digest)
            })
        })
        .collect()
}

fn connector(id: &str, bind_port: &str, parent: &str, mate_key: &str) -> ConnectorDef {
    ConnectorDef {
        authored_cable_id: None,
        id: id.into(),
        connector_type: "MPO8".into(),
        bind_port: Some(bind_port.into()),
        parent: Some(parent.into()),
        parent_index: Some(0),
        position: None,
        mate_key: Some(mate_key.into()),
        bundle_name: None,
        label: None,
        label_positions: None,
        length_m: Some(1.25),
        part: None,
        medium: Some(CableMedium::Fiber),
    }
}

#[test]
fn exact_lowering_preserves_metadata_hierarchy_vertices_edges_cables_and_scope() {
    let fabric = exact_fabric();
    let compute_port = VertexId::from_path("compute-port-omega");
    let scope =
        ReachabilityScopeContract::Domains(vec![ReachabilityDomain::new(vec![compute_port])]);
    let directory = tempfile::tempdir().unwrap();
    let mut builder = builder_for(&fabric, &directory);
    fabric_engine::lower_fabric_to_graph(&fabric, scope, &mut builder).unwrap();
    let metadata = builder.finish().unwrap();
    let graph = FabricGraph::open(directory.path()).unwrap();

    assert_eq!(metadata.name, fabric.name);
    assert_eq!(metadata.num_vertices, 4);
    assert_eq!(metadata.num_edges, 4);
    assert_eq!(metadata.hierarchy_nodes, 3);
    assert_eq!(metadata.reachability_domains, 1);

    for path in [
        "switch-port-alpha",
        "switch-port-beta",
        "compute-port-omega",
        "opaque-switch#crossbar",
    ] {
        let vertex = graph
            .vertex_by_path(path)
            .unwrap_or_else(|| panic!("missing {path}"));
        assert_eq!(vertex.id(), VertexId::from_path(path));
    }

    let switch = graph
        .hierarchy_node(HierarchyNodeId::from_stable_name("opaque-switch"))
        .unwrap()
        .unwrap();
    assert_eq!(switch.kind(), HierarchyKind::Switch);
    assert_eq!(switch.parent().unwrap().label(), "opaque-root");
    assert_eq!(switch.sibling_order(), 0);
    assert_eq!(switch.traversal_order(), 1);

    let persisted_scope = graph.reachability_scope().unwrap();
    assert!(!persisted_scope.is_global());
    assert_eq!(persisted_scope.domain_count(), 1);
    let compute_index = graph.vertex_by_id(compute_port).unwrap().index();
    assert_eq!(persisted_scope.domain(0), Some(&[compute_index][..]));
    assert_eq!(persisted_scope.domain_of(compute_index), Some(0));

    let switch_port = VertexId::from_path("switch-port-alpha");
    let second_switch_port = VertexId::from_path("switch-port-beta");
    let crossbar = VertexId::from_path("opaque-switch#crossbar");
    let expected_edges = [
        EdgeId::from_vertices(compute_port, switch_port, 0),
        EdgeId::from_vertices(compute_port, switch_port, 1),
        EdgeId::from_vertices(switch_port, crossbar, 0),
        EdgeId::from_vertices(second_switch_port, crossbar, 1),
    ];
    for edge in expected_edges {
        assert!(
            graph.edge_by_id(edge).is_some(),
            "missing stable edge {edge:?}"
        );
    }
    let expected_failure_domain = CableId::from_name(
        "computwin.graph.failure-domain.segment-set.v1|3|7:patch-a|7:patch-b|5:trunk",
    );
    for strand in 0..2 {
        let edge = graph
            .edge_by_id(EdgeId::from_vertices(compute_port, switch_port, strand))
            .unwrap();
        assert_eq!(edge.cable_id(), Some(expected_failure_domain));
    }

    let mut actual_cables = graph.cable_ids();
    actual_cables.sort_unstable();
    let mut expected_cables = ["patch-a", "trunk", "patch-b"]
        .map(CableId::from_name)
        .to_vec();
    expected_cables.sort_unstable();
    assert_eq!(actual_cables, expected_cables);
    assert_eq!(graph.fail_cable_by_name("trunk").unwrap().edges.len(), 2);
}

#[test]
fn repeated_crossbar_lowering_is_byte_identical() {
    let fabric = multi_crossbar_fabric();
    let expected = graph_artifact_manifest(&fabric);

    for _ in 0..4 {
        assert_eq!(
            graph_artifact_manifest(&fabric),
            expected,
            "lowering one identical FabricDef must emit byte-identical GraphIR artifacts",
        );
    }
}

#[test]
fn published_cardinality_matches_connection_backed_switch_and_nvlink_crossbars() {
    let mut fabric = exact_fabric();
    fabric.computes[0].num_nvlink_ports = 1;
    fabric.computes[0].nvlink_ports.push(PortDef {
        index: 0,
        path: "compute-nvlink-zero".into(),
        direction: PortDirection::Fabric,
    });

    assert_eq!(fabric.count_vertices(), 4, "base count excludes crossbars");
    assert_eq!(fabric.count_edges(), Ok(2), "base count excludes crossbars");
    let cardinality = fabric_engine::graph_lowering_cardinality(&fabric).unwrap();
    assert_eq!(cardinality.num_vertices, 6);
    assert_eq!(cardinality.num_edges, 6);
    assert_eq!(cardinality.num_cables, 4);

    let directory = tempfile::tempdir().unwrap();
    let mut builder = builder_for(&fabric, &directory);
    fabric_engine::lower_fabric_to_graph(&fabric, ReachabilityScopeContract::Global, &mut builder)
        .unwrap();
    let metadata = builder.finish().unwrap();
    let graph = FabricGraph::open(directory.path()).unwrap();

    assert_eq!(metadata.num_vertices, cardinality.num_vertices);
    assert_eq!(metadata.num_edges, cardinality.num_edges);
    assert_eq!(metadata.num_cables, cardinality.num_cables);
    assert_eq!(graph.num_vertices(), cardinality.num_vertices);
    assert_eq!(graph.num_edges(), cardinality.num_edges);
    assert!(graph.vertex_by_path("opaque-switch#crossbar").is_some());
    assert!(graph.vertex_by_path("opaque-compute#crossbar").is_some());
}

#[test]
fn published_cardinality_matches_connector_backed_strands_and_crossbars() {
    let mut fabric = exact_fabric();
    fabric.connections.clear();
    fabric.switches[0].height_u = Some(1);
    fabric.computes[0].height_u = Some(1);
    fabric.connectors = vec![
        connector(
            "connector-a",
            "compute-port-omega",
            "opaque-compute",
            "connector-cable",
        ),
        connector(
            "connector-b",
            "switch-port-alpha",
            "opaque-switch",
            "connector-cable",
        ),
    ];

    let cardinality = fabric_engine::graph_lowering_cardinality(&fabric).unwrap();
    assert_eq!(cardinality.num_vertices, 4);
    assert_eq!(cardinality.num_edges, 10);
    assert_eq!(cardinality.num_cables, 1);

    let directory = tempfile::tempdir().unwrap();
    let mut builder = builder_for(&fabric, &directory);
    fabric_engine::lower_fabric_to_graph(&fabric, ReachabilityScopeContract::Global, &mut builder)
        .unwrap();
    let metadata = builder.finish().unwrap();
    let graph = FabricGraph::open(directory.path()).unwrap();

    assert_eq!(metadata.num_vertices, cardinality.num_vertices);
    assert_eq!(metadata.num_edges, cardinality.num_edges);
    assert_eq!(metadata.num_cables, cardinality.num_cables);
    assert_eq!(graph.num_vertices(), cardinality.num_vertices);
    assert_eq!(graph.num_edges(), cardinality.num_edges);
}

#[test]
fn connector_mate_key_cannot_alias_crossbar_cable_identity() {
    let mut fabric = exact_fabric();
    fabric.connections.clear();
    fabric.switches[0].path = "sw".into();
    fabric.switches[0].height_u = Some(1);
    fabric.computes[0].height_u = Some(1);
    fabric.graph_hierarchy[1].path = "sw".into();
    fabric.connectors = vec![
        connector(
            "connector-a",
            "compute-port-omega",
            "opaque-compute",
            "CROSSBAR:sw",
        ),
        connector("connector-b", "switch-port-alpha", "sw", "CROSSBAR:sw"),
    ];

    let materialized =
        fabric_engine::materialization::materialize(&fabric, Default::default()).unwrap();
    assert_eq!(materialized.cables.len(), 1);
    assert_eq!(materialized.cables[0].mate_key, "CROSSBAR:sw");
    assert!(
        materialized.cables[0].id.starts_with("direct."),
        "the emitted cable identity uses the fixed lowercase kind namespace"
    );
    assert_ne!(materialized.cables[0].id, materialized.cables[0].mate_key);
    let emitted_cable_id = materialized.cables[0].id.clone();

    let cardinality = fabric_engine::graph_lowering_cardinality(&fabric).unwrap();
    assert_eq!(cardinality.num_vertices, 4);
    assert_eq!(cardinality.num_edges, 10);
    assert_eq!(
        cardinality.num_cables, 1,
        "only the emitted physical cable identity enters the registry"
    );

    let directory = tempfile::tempdir().unwrap();
    let mut builder = builder_for(&fabric, &directory);
    fabric_engine::lower_fabric_to_graph(&fabric, ReachabilityScopeContract::Global, &mut builder)
        .unwrap();
    let metadata = builder.finish().unwrap();
    let graph = FabricGraph::open(directory.path()).unwrap();

    assert_eq!(metadata.num_cables, cardinality.num_cables);
    assert_eq!(graph.cable_ids().len() as u64, cardinality.num_cables);
    assert!(graph.fail_cable_by_name("CROSSBAR:sw").is_err());
    assert_eq!(
        graph
            .fail_cable_by_name(&emitted_cable_id)
            .unwrap()
            .edges
            .len(),
        8,
        "the locale-encoded physical cable contains its eight connector strands"
    );
}

#[test]
fn any_connection_rows_take_exact_precedence_over_connector_backed_strands() {
    let mut fabric = exact_fabric();
    fabric.connections[0].positions = 0;
    fabric.connectors = vec![
        connector(
            "ignored-connector-a",
            "compute-port-omega",
            "opaque-compute",
            "ignored-connector-cable",
        ),
        connector(
            "ignored-connector-b",
            "switch-port-alpha",
            "opaque-switch",
            "ignored-connector-cable",
        ),
    ];

    let cardinality = fabric_engine::graph_lowering_cardinality(&fabric).unwrap();
    assert_eq!(cardinality.num_vertices, 4);
    assert_eq!(
        cardinality.num_edges, 2,
        "only the switch crossbar emits edges"
    );
    assert_eq!(
        cardinality.num_cables, 0,
        "zero-strand connection rows emit no cable identities"
    );

    let directory = tempfile::tempdir().unwrap();
    let mut builder = builder_for(&fabric, &directory);
    fabric_engine::lower_fabric_to_graph(&fabric, ReachabilityScopeContract::Global, &mut builder)
        .unwrap();
    let metadata = builder.finish().unwrap();
    assert_eq!(metadata.num_vertices, cardinality.num_vertices);
    assert_eq!(metadata.num_edges, cardinality.num_edges);
    assert_eq!(metadata.num_cables, cardinality.num_cables);
}

#[test]
fn explicit_ports_without_the_emission_predicate_do_not_gain_crossbars() {
    let mut fabric = exact_fabric();
    fabric.connections.clear();
    fabric.switches[0].num_ports = 1;
    fabric.switches[0].ports.truncate(1);
    fabric.computes[0].ports.push(PortDef {
        index: 1,
        path: "compute-port-sigma".into(),
        direction: PortDirection::Up,
    });
    fabric.computes[0].num_nics = 2;
    fabric.computes[0].num_nvlink_ports = 0;

    let cardinality = fabric_engine::graph_lowering_cardinality(&fabric).unwrap();
    assert_eq!(cardinality.num_vertices, 3);
    assert_eq!(cardinality.num_edges, 0);

    let directory = tempfile::tempdir().unwrap();
    let mut builder = builder_for(&fabric, &directory);
    fabric_engine::lower_fabric_to_graph(&fabric, ReachabilityScopeContract::Global, &mut builder)
        .unwrap();
    builder.finish().unwrap();
    let graph = FabricGraph::open(directory.path()).unwrap();
    assert!(graph.vertex_by_path("opaque-switch#crossbar").is_none());
    assert!(graph.vertex_by_path("opaque-compute#crossbar").is_none());
    assert_eq!(graph.num_vertices(), cardinality.num_vertices);
    assert_eq!(graph.num_edges(), cardinality.num_edges);
}

#[test]
fn published_cardinality_rejects_graphir_u32_vertex_overflow() {
    let mut fabric = FabricDef::new("cardinality-overflow");
    fabric.add_switch(SwitchDef {
        name: "oversized".into(),
        path: "oversized".into(),
        tier: "leaf".into(),
        num_ports: u32::MAX,
        ports: Vec::new(),
        ..SwitchDef::default()
    });

    // RT-ARCH-049: a scalar count without explicit PortDefs is rejected before
    // sizing; the u32 row guard itself is covered by the lowering unit test
    // `graph_row_cardinality_rejects_u32_vertex_overflow`.
    let error = fabric_engine::graph_lowering_cardinality(&fabric)
        .expect_err("a count-only bank has no lowering cardinality")
        .to_string();
    assert!(error.contains("explicit PortDef"), "{error}");
}

#[test]
fn shared_exact_direct_segment_unifies_breakout_lane_failure_domain() {
    let mut fabric = exact_fabric();
    fabric.computes[0].num_nics = 2;
    fabric.computes[0].ports.push(PortDef {
        index: 1,
        path: "compute-port-sigma".into(),
        direction: PortDirection::Up,
    });
    fabric.connections = vec![
        ConnectionDef {
            src_path: "compute-port-omega".into(),
            dst_path: "switch-port-alpha".into(),
            positions: 1,
            length_nm: Some(fabric_model::Length::from_cm(375).unwrap()),
            length_unknown: None,
            cable_name: None,
            segment_cable_ids: vec!["direct-public-segment".into()],
            bundle_name: None,
            medium: CableMedium::Fiber,
            mate_key: Some("lane-a".into()),
            polarity: None,
        },
        ConnectionDef {
            src_path: "compute-port-sigma".into(),
            dst_path: "switch-port-beta".into(),
            positions: 1,
            length_nm: Some(fabric_model::Length::from_cm(375).unwrap()),
            length_unknown: None,
            cable_name: None,
            segment_cable_ids: vec!["direct-public-segment".into()],
            bundle_name: None,
            medium: CableMedium::Fiber,
            mate_key: Some("lane-b".into()),
            polarity: None,
        },
    ];

    let cardinality = fabric_engine::graph_lowering_cardinality(&fabric).unwrap();
    assert_eq!(
        cardinality.num_cables, 1,
        "only the shared public physical segment enters the registry"
    );

    let directory = tempfile::tempdir().unwrap();
    let mut builder = builder_for(&fabric, &directory);
    fabric_engine::lower_fabric_to_graph(&fabric, ReachabilityScopeContract::Global, &mut builder)
        .expect("exact shared physical membership must override endpoint/mate identities");
    builder.finish().unwrap();
    let graph = FabricGraph::open(directory.path()).unwrap();

    assert_eq!(
        graph
            .fail_cable_by_name("direct-public-segment")
            .unwrap()
            .edges
            .len(),
        2,
        "one exact direct cable cut must remove both logical breakout lanes"
    );
}

#[test]
fn authored_connection_identity_equal_to_crossbar_identity_is_counted_once() {
    let mut fabric = exact_fabric();
    fabric.connections[0].cable_name = Some("CROSSBAR:opaque-switch".into());
    fabric.connections[0].segment_cable_ids.clear();

    let cardinality = fabric_engine::graph_lowering_cardinality(&fabric).unwrap();
    assert_eq!(
        cardinality.num_cables, 1,
        "only the authored physical cable enters the registry; typed forwarding has no CableId"
    );

    let directory = tempfile::tempdir().unwrap();
    let mut builder = builder_for(&fabric, &directory);
    fabric_engine::lower_fabric_to_graph(&fabric, ReachabilityScopeContract::Global, &mut builder)
        .unwrap();
    let metadata = builder.finish().unwrap();
    let graph = FabricGraph::open(directory.path()).unwrap();

    assert_eq!(metadata.num_cables, cardinality.num_cables);
    assert_eq!(graph.cable_ids().len() as u64, cardinality.num_cables);
    assert_eq!(
        graph
            .fail_cable_by_name("CROSSBAR:opaque-switch")
            .unwrap()
            .edges
            .len(),
        2,
        "the physical cut excludes logical forwarding despite matching display names"
    );
}

#[test]
fn lowering_rejects_missing_identity_instead_of_selecting_a_legacy_writer() {
    let mut fabric = exact_fabric();
    fabric.graph_hierarchy.clear();
    let directory = tempfile::tempdir().unwrap();
    let mut builder = builder_for(&fabric, &directory);
    let error = fabric_engine::lower_fabric_to_graph(
        &fabric,
        ReachabilityScopeContract::Global,
        &mut builder,
    )
    .expect_err("missing identity evidence must fail before any legacy write")
    .to_string();
    assert!(error.contains("hierarchy evidence"), "{error}");
}

#[test]
fn lowering_rejects_unknown_neutral_connector_geometry() {
    let mut fabric = exact_fabric();
    let directory = tempfile::tempdir().unwrap();
    let mut builder = builder_for(&fabric, &directory);
    fabric.add_connector(fabric_model::ConnectorDef {
        authored_cable_id: None,
        id: "unknown-connector".into(),
        connector_type: "mystery-shape".into(),
        bind_port: Some("compute-port-omega".into()),
        parent: Some("opaque-compute".into()),
        parent_index: Some(0),
        position: None,
        mate_key: None,
        bundle_name: None,
        label: None,
        label_positions: None,
        length_m: None,
        part: None,
        medium: None,
    });
    let error = fabric_engine::lower_fabric_to_graph(
        &fabric,
        ReachabilityScopeContract::Global,
        &mut builder,
    )
    .expect_err("unknown connector geometry must fail at the adapter boundary")
    .to_string();
    assert!(error.contains("unknown-connector"), "{error}");
    assert!(error.contains("unknown connector type"), "{error}");
}
