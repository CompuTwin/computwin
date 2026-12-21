use fabric_graph::{builder::GraphMetadata, types::EdgeBatchRow, types::EdgeCableEvidence};
use fabric_graph::{
    CableId, EdgeAttrs, EdgeId, EdgeSink, FabricGraph, GraphBuilder, HierarchyKind,
    HierarchyNodeId, HierarchyNodeSpec, NodeType, ReachabilityScopeContract, TopologyMetadata,
    VertexAttrs, VertexId,
};
use fabric_model::{
    CableMedium, ComputeDef, ConnectionDef, FabricDef, PortDef, PortDirection, Provenance,
    SwitchDef, Unverified,
};
use fabric_trust::{
    graph_lower_contract, validate_fabricdef_root, validate_lower, validate_lower_graph,
    LowerValidationError, Unmet,
};
use tempfile::TempDir;

fn tiny_fabric() -> FabricDef {
    let mut fabric = FabricDef::new("trust-lower-fixture");

    fabric.add_switch(SwitchDef {
        name: "leaf-0".to_string(),
        path: "leaf-0".to_string(),
        tier: "leaf".to_string(),
        num_ports: 2,
        populated_ports: None,
        ports: vec![
            PortDef {
                index: 0,
                path: "leaf-0.p0".to_string(),
                direction: PortDirection::Down,
            },
            PortDef {
                index: 1,
                path: "leaf-0.p1".to_string(),
                direction: PortDirection::Up,
            },
        ],
        location: None,
        position_3d: None,
        part: None,
        height_u: None,
    });

    fabric.add_compute(ComputeDef {
        name: "compute-0".to_string(),
        path: "compute-0".to_string(),
        num_nics: 1,
        ports: vec![PortDef {
            index: 0,
            path: "compute-0.nic0".to_string(),
            direction: PortDirection::Up,
        }],
        num_nvlink_ports: 0,
        nvlink_ports: Vec::new(),
        location: None,
        position_3d: None,
        part: None,
        height_u: None,
    });

    fabric.add_connection(ConnectionDef {
        src_path: "compute-0.nic0".to_string(),
        dst_path: "leaf-0.p0".to_string(),
        positions: 2,
        length_nm: Some(fabric_model::Length::from_cm(300).unwrap()),
        length_unknown: None,
        cable_name: None,
        segment_cable_ids: Vec::new(),
        bundle_name: None,
        medium: CableMedium::Fiber,
        mate_key: None,
        polarity: None,
    });

    // RT-ARCH-056: port kinds come from the typed resolved tier table.
    fabric.switch_tiers = vec![fabric_model::SwitchTierDef {
        name: "leaf".into(),
        role: fabric_model::SwitchTierRole::Leaf,
    }];

    let root = "trust-lower-fixture-root".to_string();
    fabric.graph_hierarchy = vec![
        fabric_model::GraphHierarchyNodeDef {
            local_id: root.clone(),
            path: root.clone(),
            parent_path: None,
            kind: fabric_model::schema::NodeKind::Datacenter,
            logical_plane_ordinal: None,
            sibling_order: 0,
            traversal_order: 0,
        },
        fabric_model::GraphHierarchyNodeDef {
            local_id: "leaf-0".into(),
            path: "leaf-0".into(),
            parent_path: Some(root.clone()),
            kind: fabric_model::schema::NodeKind::Switch,
            logical_plane_ordinal: None,
            sibling_order: 0,
            traversal_order: 1,
        },
        fabric_model::GraphHierarchyNodeDef {
            local_id: "compute-0".into(),
            path: "compute-0".into(),
            parent_path: Some(root),
            kind: fabric_model::schema::NodeKind::Compute,
            logical_plane_ordinal: None,
            sibling_order: 1,
            traversal_order: 2,
        },
    ];

    fabric
}

fn two_segment_fabric() -> FabricDef {
    let mut fabric = tiny_fabric();
    // Keep each leading segment stable as the GraphIR cable identity so the
    // tail swap below preserves builder-valid cable and failure-domain facts.
    fabric.connections[0].segment_cable_ids =
        vec!["segment-a-head".into(), "segment-a-tail".into()];
    fabric.switches[0].ports[1].direction = PortDirection::Down;

    fabric.add_compute(ComputeDef {
        name: "compute-1".to_string(),
        path: "compute-1".to_string(),
        num_nics: 1,
        ports: vec![PortDef {
            index: 0,
            path: "compute-1.nic0".to_string(),
            direction: PortDirection::Up,
        }],
        num_nvlink_ports: 0,
        nvlink_ports: Vec::new(),
        location: None,
        position_3d: None,
        part: None,
        height_u: None,
    });
    fabric.add_connection(ConnectionDef {
        src_path: "compute-1.nic0".to_string(),
        dst_path: "leaf-0.p1".to_string(),
        positions: 2,
        length_nm: Some(fabric_model::Length::from_cm(300).unwrap()),
        length_unknown: None,
        cable_name: None,
        segment_cable_ids: vec!["segment-b-head".into(), "segment-b-tail".into()],
        bundle_name: None,
        medium: CableMedium::Fiber,
        mate_key: None,
        polarity: None,
    });
    fabric
        .graph_hierarchy
        .push(fabric_model::GraphHierarchyNodeDef {
            local_id: "compute-1".into(),
            path: "compute-1".into(),
            parent_path: Some("trust-lower-fixture-root".into()),
            kind: fabric_model::schema::NodeKind::Compute,
            logical_plane_ordinal: None,
            sibling_order: 2,
            traversal_order: 3,
        });

    fabric
}

fn build_graph(fabric: &FabricDef) -> (TempDir, FabricGraph) {
    let dir = tempfile::tempdir().expect("temp graph dir");
    let cardinality =
        fabric_engine::graph_lowering_cardinality(fabric).expect("exact GraphIR cardinality");
    let metadata = TopologyMetadata {
        name: fabric.name.clone(),
        num_vertices: cardinality.num_vertices,
        estimated_edges: cardinality.num_edges,
    };
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        dir.path(),
        metadata,
        cardinality.num_cables,
    )
    .expect("graph builder");
    fabric_engine::lower_fabric_to_graph(
        fabric,
        fabric_graph::ReachabilityScopeContract::Global,
        &mut builder,
    )
    .expect("lower fabric to GraphIR");
    builder.finish().expect("finish graph");
    let graph = FabricGraph::open(dir.path()).expect("open graph");
    (dir, graph)
}

struct EdgeMutationSink<F> {
    inner: GraphBuilder,
    mutate: F,
}

impl<F> EdgeSink for EdgeMutationSink<F>
where
    F: FnMut(&mut EdgeId, &mut EdgeAttrs),
{
    fn set_typed_identity(
        &mut self,
        hierarchy: Vec<HierarchyNodeSpec>,
        reachability_scope: ReachabilityScopeContract,
    ) -> fabric_graph::Result<()> {
        self.inner.set_typed_identity(hierarchy, reachability_scope)
    }

    fn add_vertex(&mut self, id: VertexId, attrs: VertexAttrs) -> fabric_graph::Result<()> {
        self.inner.add_vertex(id, attrs)
    }

    fn add_forwarding_edge(
        &mut self,
        id: EdgeId,
        a: VertexId,
        b: VertexId,
        owner: HierarchyNodeId,
    ) -> fabric_graph::Result<()> {
        self.inner.add_forwarding_edge(id, a, b, owner)
    }

    fn add_edge(
        &mut self,
        mut id: EdgeId,
        a: VertexId,
        b: VertexId,
        mut attrs: EdgeAttrs,
    ) -> fabric_graph::Result<()> {
        (self.mutate)(&mut id, &mut attrs);
        self.inner.add_edge(id, a, b, attrs)
    }

    fn add_edge_batch(
        &mut self,
        cable: EdgeCableEvidence<'_>,
        rows: &mut dyn Iterator<Item = EdgeBatchRow>,
    ) -> fabric_graph::Result<()> {
        for row in rows {
            let mut id = row.id;
            let mut attrs = EdgeAttrs {
                cable_id: CableId::from_name(cable.cable_name),
                cable_name: Some(cable.cable_name.to_string()),
                segment_cable_names: cable
                    .segment_cable_names
                    .iter()
                    .map(|name| (*name).to_string())
                    .collect(),
                medium: row.medium,
                strand_index: row.strand_index,
                length_nm: row.length_nm,
                status: row.status,
                wavelength_nm: row.wavelength_nm,
            };
            (self.mutate)(&mut id, &mut attrs);
            self.inner.add_edge(id, row.a, row.b, attrs)?;
        }
        Ok(())
    }

    fn vertices_complete(&mut self) -> fabric_graph::Result<()> {
        self.inner.vertices_complete()
    }

    fn finish(&mut self) -> fabric_graph::Result<GraphMetadata> {
        self.inner.finish()
    }
}

fn build_graph_with_edge_mutation(
    fabric: &FabricDef,
    mutate: impl FnMut(&mut EdgeId, &mut EdgeAttrs),
) -> (TempDir, FabricGraph) {
    let dir = tempfile::tempdir().expect("temp graph dir");
    let cardinality =
        fabric_engine::graph_lowering_cardinality(fabric).expect("GraphIR cardinality");
    let metadata = TopologyMetadata {
        name: fabric.name.clone(),
        num_vertices: cardinality.num_vertices,
        estimated_edges: cardinality.num_edges,
    };
    let mut sink = EdgeMutationSink {
        inner: GraphBuilder::new_with_exact_lowering_capacity(
            dir.path(),
            metadata,
            cardinality.num_cables,
        )
        .expect("graph builder"),
        mutate,
    };
    fabric_engine::lower_fabric_to_graph(fabric, ReachabilityScopeContract::Global, &mut sink)
        .expect("lower mutated GraphIR fixture");
    sink.inner.finish().expect("finish graph");
    let graph = FabricGraph::open(dir.path()).expect("open graph");
    (dir, graph)
}

fn unverified<T>(value: T, source: &str) -> Unverified<T> {
    Unverified::new(
        value,
        Provenance::with_source("lower-validation-test", source),
    )
}

#[derive(Clone, Copy, Debug)]
enum ForwardingMutation {
    MissingEdges,
    MissingHub,
    DuplicatePort,
    WrongPort,
    WrongOwner,
    ExtraHub,
}

// Rebuild independently of the producer's exact row plan: the trust validator
// must reject corrupt forwarding even when graph storage is internally valid.
fn graph_with_forwarding_mutation(
    mutation: ForwardingMutation,
) -> (TempDir, fabric_graph::Result<FabricGraph>) {
    let fabric = tiny_fabric();
    let (_original_dir, original) = build_graph(&fabric);
    let dir = tempfile::tempdir().unwrap();
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: fabric.name.clone(),
            num_vertices: 5,
            estimated_edges: 5,
        },
    )
    .unwrap();
    let root = HierarchyNodeId::from_stable_name("root");
    let leaf = HierarchyNodeId::from_stable_name("leaf-0");
    let compute = HierarchyNodeId::from_stable_name("compute-0");
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(root, None, HierarchyKind::Datacenter, 0, 0, "root"),
                // The tiny fabric's one leaf tier, as the producer writes it:
                // its LeafPorts need a tiered owner (RT-ARCH-763).
                HierarchyNodeSpec::new(leaf, Some(root), HierarchyKind::Switch, 0, 1, "leaf-0")
                    .with_switch_tier(Some(fabric_graph::SwitchTierAssignment {
                        ordinal: 0,
                        role: fabric_graph::SwitchTierRole::Leaf,
                        name: "leaf".into(),
                    })),
                HierarchyNodeSpec::new(
                    compute,
                    Some(root),
                    HierarchyKind::Compute,
                    1,
                    2,
                    "compute-0",
                ),
            ],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    for vertex in original.vertices() {
        let is_hub = vertex.node_type() == NodeType::CrossbarPort;
        if is_hub && matches!(mutation, ForwardingMutation::MissingHub) {
            continue;
        }
        let parent = if is_hub && matches!(mutation, ForwardingMutation::WrongOwner) {
            compute
        } else {
            vertex.parent_device().unwrap().id()
        };
        builder
            .add_vertex(
                vertex.id(),
                VertexAttrs::new(vertex.node_type(), vertex.path()).with_parent_id(parent),
            )
            .unwrap();
    }
    if matches!(mutation, ForwardingMutation::ExtraHub) {
        builder
            .add_vertex(
                VertexId::from_path("extra-hub"),
                VertexAttrs::new(NodeType::CrossbarPort, "extra-hub").with_parent_id(leaf),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for edge in original.edges() {
        let (a, b) = edge.endpoints().unwrap();
        let hub = [a, b]
            .into_iter()
            .find(|v| v.node_type() == NodeType::CrossbarPort);
        if let Some(hub) = hub {
            if matches!(
                mutation,
                ForwardingMutation::MissingEdges | ForwardingMutation::MissingHub
            ) {
                continue;
            }
            let port = if a.index() == hub.index() { b } else { a };
            let replacement = match mutation {
                ForwardingMutation::DuplicatePort => Some("leaf-0.p0"),
                ForwardingMutation::WrongPort if port.path() == "leaf-0.p1" => {
                    Some("compute-0.nic0")
                }
                _ => None,
            };
            if let Some(path) = replacement {
                let id = VertexId::from_path(path);
                builder
                    .add_forwarding_edge(
                        EdgeId::from_vertices(id, hub.id(), edge.index() as u16),
                        id,
                        hub.id(),
                        HierarchyNodeId::from_stable_name("leaf-0"),
                    )
                    .unwrap();
                continue;
            }
        }
        match edge.relation() {
            fabric_graph::EdgeRelation::PhysicalCable => builder
                .add_edge(edge.id(), a.id(), b.id(), edge.attrs().unwrap())
                .unwrap(),
            fabric_graph::EdgeRelation::InternalLink { owner, identity } => builder
                .add_internal_link(a.id(), b.id(), owner, &identity)
                .unwrap(),
            fabric_graph::EdgeRelation::InternalForwarding { owner } => builder
                .add_forwarding_edge(edge.id(), a.id(), b.id(), owner)
                .unwrap(),
        }
    }
    builder.finish().unwrap();
    let graph = FabricGraph::open(dir.path());
    (dir, graph)
}

#[test]
fn forwarding_mutations_cannot_mint_lower_witnesses() {
    for mutation in [
        ForwardingMutation::MissingEdges,
        ForwardingMutation::MissingHub,
        ForwardingMutation::DuplicatePort,
        ForwardingMutation::WrongPort,
        ForwardingMutation::WrongOwner,
        ForwardingMutation::ExtraHub,
    ] {
        let (_dir, graph) = graph_with_forwarding_mutation(mutation);
        let graph = match graph {
            Ok(graph) => graph,
            Err(error) => {
                assert!(matches!(
                    mutation,
                    ForwardingMutation::WrongPort | ForwardingMutation::WrongOwner
                ));
                assert!(error.to_string().contains("same-owner"), "{error}");
                continue;
            }
        };
        let root = validate_fabricdef_root(
            fabric_trust::FabricDefRootSource::Generated,
            &crate::lower_validation::checked_connector_catalog(),
            unverified(tiny_fabric(), "source"),
        )
        .unwrap();
        assert!(
            validate_lower_graph(&root, unverified(graph, "corrupt forwarding")).is_err(),
            "accepted {mutation:?}"
        );
    }
}

#[test]
fn faithful_compute_forwarding_and_grouped_devices_mint() {
    let mut fabric = tiny_fabric();
    fabric.computes[0].num_nvlink_ports = 2;
    fabric.computes[0].nvlink_ports = (0..2)
        .map(|index| PortDef {
            index,
            path: format!("compute-0.nv{index}"),
            direction: PortDirection::Up,
        })
        .collect();
    fabric.groups.push(fabric_model::GroupDef {
        name: "group".into(),
        switches: std::mem::take(&mut fabric.switches),
        computes: std::mem::take(&mut fabric.computes),
    });
    let (_dir, graph) = build_graph(&fabric);
    let root = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::lower_validation::checked_connector_catalog(),
        unverified(fabric, "grouped NVLink source"),
    )
    .unwrap();
    validate_lower_graph(&root, unverified(graph, "faithful forwarding")).unwrap();
}

#[test]
fn faithful_lowering_mints_validated_graph() {
    let fabric = tiny_fabric();
    let (_dir, graph) = build_graph(&fabric);

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::lower_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let trusted_graph = validate_lower_graph(&trusted_fabric, unverified(graph, "faithful-graph"))
        .expect("faithful graph should validate");

    assert_eq!(trusted_graph.receipt().links().len(), 2);
    assert_eq!(
        trusted_graph.receipt().links()[1].obligation,
        "lower.fabricdef_to_fabricgraph"
    );
    assert_eq!(trusted_graph.get().num_edges(), 4);
}

#[test]
fn faithful_partially_populated_switch_preserves_the_complete_port_bank() {
    let mut fabric = tiny_fabric();
    fabric.switches[0].populated_ports = Some(1);
    let (_dir, graph) = build_graph(&fabric);
    assert!(
        graph.vertex_by_path("leaf-0.p1").is_some(),
        "the declared but unpopulated spare port remains part of GraphIR"
    );

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::lower_validation::checked_connector_catalog(),
        unverified(fabric, "partially populated fabric"),
    )
    .expect("valid FabricDef root");
    validate_lower_graph(
        &trusted_fabric,
        unverified(graph, "faithful complete switch port bank"),
    )
    .expect("populated_ports must not be mistaken for total endpoint-bank cardinality");
}

#[test]
fn faithful_multisegment_physical_route_mints_validated_graph() {
    let mut fabric = tiny_fabric();
    fabric.connections[0].segment_cable_ids =
        vec!["target-patch".into(), "trunk".into(), "source-patch".into()];
    let (_dir, graph) = build_graph(&fabric);

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::lower_validation::checked_connector_catalog(),
        unverified(fabric, "multisegment fabric"),
    )
    .expect("valid FabricDef root");
    validate_lower_graph(
        &trusted_fabric,
        unverified(graph, "faithful multisegment graph"),
    )
    .expect("complete sorted public segment membership should validate");
}

#[test]
fn faithful_zero_strand_connection_mints_an_empty_edge_obligation() {
    let mut fabric = tiny_fabric();
    fabric.connections[0].positions = 0;
    fabric.connections[0].segment_cable_ids = vec!["documented-zero-strand-segment".into()];
    let (_dir, graph) = build_graph(&fabric);
    let graph_contract = graph_lower_contract(&graph).expect("read GraphIR contract");
    assert!(
        graph_contract.design_edges().is_empty(),
        "zero strands must emit no design edge"
    );

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::lower_validation::checked_connector_catalog(),
        unverified(fabric, "zero-strand fabric"),
    )
    .expect("valid FabricDef root");
    validate_lower_graph(
        &trusted_fabric,
        unverified(graph, "faithful empty edge obligation"),
    )
    .expect("valid zero-strand source evidence should mint its empty edge projection");
}

#[test]
fn invalid_zero_strand_segment_evidence_still_fails_closed() {
    let mut fabric = tiny_fabric();
    fabric.connections[0].positions = 0;
    fabric.connections[0].segment_cable_ids = vec!["duplicate".into(), "duplicate".into()];
    let mut graph_source = fabric.clone();
    graph_source.connections[0].segment_cable_ids.clear();
    let (_dir, graph) = build_graph(&graph_source);

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::lower_validation::checked_connector_catalog(),
        unverified(fabric, "invalid zero-strand fabric"),
    )
    .expect("hash-rooted FabricDef");
    let error = match validate_lower_graph(
        &trusted_fabric,
        unverified(graph, "empty graph cannot erase invalid source evidence"),
    ) {
        Ok(_) => panic!("invalid source segments must be checked even when there is no edge loop"),
        Err(error) => error,
    };
    let LowerValidationError::Unmet(unmet) = error else {
        panic!("expected unmet lower obligation, got {error:?}");
    };
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            Unmet::InvalidSourcePhysicalEvidence { reason, .. }
                if reason.contains("duplicate physical cable segment")
        )),
        "invalid zero-strand source evidence was not reported: {unmet:?}"
    );
}

#[test]
fn missing_design_edge_rejects_mint() {
    let fabric = tiny_fabric();
    let mut graph_source = fabric.clone();
    graph_source.connections.clear();
    let (_dir, graph) = build_graph(&graph_source);

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::lower_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let err = match validate_lower_graph(&trusted_fabric, unverified(graph, "missing-edge-graph")) {
        Ok(_) => panic!("missing graph edge must not mint a witness"),
        Err(err) => err,
    };

    let LowerValidationError::Unmet(unmet) = err else {
        panic!("expected unmet lower obligation, got {err:?}");
    };

    assert!(
        unmet.iter().any(|item| matches!(
            item,
            Unmet::MissingEdge {
                endpoint_pair,
                expected: 2,
                actual: 0,
            } if endpoint_pair
                == &("compute-0.nic0".to_string(), "leaf-0.p0".to_string())
        )),
        "missing edge obligation not reported: {unmet:?}"
    );
}

#[test]
fn extra_strand_reports_exact_phantom_multiplicity() {
    let fabric = tiny_fabric();
    let mut graph_source = fabric.clone();
    graph_source.connections[0].positions = 3;
    let (_dir, graph) = build_graph(&graph_source);

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::lower_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let err = match validate_lower_graph(&trusted_fabric, unverified(graph, "extra-strand-graph")) {
        Ok(_) => panic!("an extra physical strand must not mint a lower witness"),
        Err(error) => error,
    };
    let LowerValidationError::Unmet(unmet) = err else {
        panic!("expected unmet lower obligation, got {err:?}");
    };

    assert!(
        unmet.iter().any(|item| matches!(
            item,
            Unmet::PhantomEdge {
                endpoint_pair,
                expected: 2,
                actual: 3,
            } if endpoint_pair
                == &("compute-0.nic0".to_string(), "leaf-0.p0".to_string())
        )),
        "extra strand obligation not reported exactly: {unmet:?}"
    );
}

#[test]
fn changed_physical_length_cannot_mint_lower_witness() {
    let fabric = tiny_fabric();
    let mut graph_source = fabric.clone();
    graph_source.connections[0].length_nm = Some(fabric_model::Length::from_nm(
        graph_source.connections[0].length_nm.unwrap().nm() + 1,
    ));
    let (_dir, graph) = build_graph(&graph_source);

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::lower_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let err = match validate_lower_graph(
        &trusted_fabric,
        unverified(graph, "graph with changed physical edge length"),
    ) {
        Ok(_) => panic!("a changed physical length must not mint a lower witness"),
        Err(err) => err,
    };
    let LowerValidationError::Unmet(unmet) = err else {
        panic!("expected unmet lower obligation, got {err:?}");
    };

    assert!(
        unmet.iter().any(|item| matches!(
            item,
            Unmet::PhysicalEdgeFactMismatch {
                field: "length_nm",
                expected,
                actual,
                ..
            } if expected == "3000000000" && actual == "3000000001"
        )),
        "exact length mismatch was not reported: {unmet:?}"
    );
}

#[test]
fn deleted_declared_spare_port_cannot_mint_lower_witness() {
    let fabric = tiny_fabric();
    let mut graph_source = fabric.clone();
    graph_source.switches[0].num_ports = 1;
    graph_source.switches[0]
        .ports
        .retain(|port| port.path != "leaf-0.p1");
    let (_dir, graph) = build_graph(&graph_source);
    assert!(
        graph.vertex_by_path("leaf-0.p1").is_none(),
        "fixture graph must omit the declared source port"
    );

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::lower_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let err = match validate_lower_graph(
        &trusted_fabric,
        unverified(graph, "graph with a deleted declared spare port"),
    ) {
        Ok(_) => panic!("a deleted declared spare port must not mint a lower witness"),
        Err(err) => err,
    };
    let LowerValidationError::Unmet(unmet) = err else {
        panic!("expected unmet lower obligation, got {err:?}");
    };

    assert!(
        unmet
            .iter()
            .any(|item| matches!(item, Unmet::MissingPort { path } if path == "leaf-0.p1")),
        "deleted exact source port was not reported: {unmet:?}"
    );
}

#[test]
fn changed_logical_cable_identity_cannot_mint_lower_witness() {
    let fabric = tiny_fabric();
    let mut graph_source = fabric.clone();
    graph_source.connections[0].cable_name = Some("substituted-cable".into());
    let (_dir, graph) = build_graph(&graph_source);

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::lower_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let err = match validate_lower_graph(
        &trusted_fabric,
        unverified(graph, "graph with changed logical cable identity"),
    ) {
        Ok(_) => panic!("a changed logical cable identity must not mint a lower witness"),
        Err(err) => err,
    };
    let LowerValidationError::Unmet(unmet) = err else {
        panic!("expected unmet lower obligation, got {err:?}");
    };

    assert!(
        unmet.iter().any(|item| matches!(
            item,
            Unmet::PhysicalEdgeFactMismatch {
                field: "logical cable identity",
                ..
            }
        )),
        "exact cable-identity mismatch was not reported: {unmet:?}"
    );
}

#[test]
fn changed_public_segment_membership_cannot_mint_lower_witness() {
    let fabric = two_segment_fabric();
    let (_dir, graph) = build_graph_with_edge_mutation(&fabric, |_id, attrs| {
        if attrs.length_nm != Some(0) {
            for segment in &mut attrs.segment_cable_names {
                match segment.as_str() {
                    "segment-a-tail" => *segment = "segment-b-tail".into(),
                    "segment-b-tail" => *segment = "segment-a-tail".into(),
                    _ => {}
                }
            }
        }
    });

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::lower_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let err = match validate_lower_graph(
        &trusted_fabric,
        unverified(graph, "graph with changed public segment membership"),
    ) {
        Ok(_) => panic!("changed public segment membership must not mint a lower witness"),
        Err(err) => err,
    };
    let LowerValidationError::Unmet(unmet) = err else {
        panic!("expected unmet lower obligation, got {err:?}");
    };

    assert!(
        unmet.iter().any(|item| matches!(
            item,
            Unmet::PhysicalEdgeFactMismatch {
                field: "public segment membership",
                ..
            }
        )),
        "exact public-segment mismatch was not reported: {unmet:?}"
    );
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            Unmet::PhysicalEdgeFactMismatch {
                field: "public segment membership",
                actual,
                ..
            } if actual == "[\"segment-a-tail\", \"segment-b-head\"]"
        )),
        "actual segment diagnostics must remain canonically sorted on the failure path: {unmet:?}"
    );
}

#[test]
fn changed_strand_ordinal_cannot_mint_lower_witness() {
    let fabric = tiny_fabric();
    let (_dir, graph) = build_graph_with_edge_mutation(&fabric, |_id, attrs| {
        if attrs.length_nm != Some(0) && attrs.strand_index == 0 {
            attrs.strand_index = 7;
        }
    });

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::lower_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let err = match validate_lower_graph(
        &trusted_fabric,
        unverified(graph, "graph with changed strand ordinal"),
    ) {
        Ok(_) => panic!("a changed strand ordinal must not mint a lower witness"),
        Err(err) => err,
    };
    let LowerValidationError::Unmet(unmet) = err else {
        panic!("expected unmet lower obligation, got {err:?}");
    };

    assert!(
        unmet.iter().any(|item| matches!(
            item,
            Unmet::PhysicalEdgeFactMismatch {
                field: "strand ordinal" | "stable edge identity",
                ..
            }
        )),
        "exact strand-ordinal mismatch was not reported: {unmet:?}"
    );
}

#[test]
fn parallel_same_endpoint_connections_fail_closed() {
    let mut fabric = tiny_fabric();
    let graph_source = fabric.clone();
    // A distinct authored identity makes this a genuine parallel cable rather
    // than a duplicate semantic identity, which the root rejects outright.
    let mut parallel = fabric.connections[0].clone();
    parallel.cable_name = Some("parallel-second-cable".into());
    parallel.segment_cable_ids.clear();
    fabric.connections.push(parallel);
    let (_dir, graph) = build_graph(&graph_source);

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::lower_validation::checked_connector_catalog(),
        unverified(fabric, "parallel fabric"),
    )
    .expect("hash-rooted FabricDef");
    let err = match validate_lower_graph(
        &trusted_fabric,
        unverified(graph, "GraphIR cannot distinguish parallel source rows"),
    ) {
        Ok(_) => panic!("unrepresentable parallel endpoint connections must fail closed"),
        Err(err) => err,
    };
    let LowerValidationError::Unmet(unmet) = err else {
        panic!("expected unmet lower obligation, got {err:?}");
    };

    assert!(
        unmet.iter().any(|item| matches!(
            item,
            Unmet::AmbiguousSourceConnections {
                endpoint_pair,
                connections: 2,
            } if endpoint_pair
                == &("compute-0.nic0".to_string(), "leaf-0.p0".to_string())
        )),
        "parallel endpoint representation limit did not fail closed: {unmet:?}"
    );
}

#[test]
fn changed_port_type_cannot_mint_lower_witness() {
    let fabric = tiny_fabric();
    let mut graph_source = fabric.clone();
    // RT-ARCH-056: the typed tier role, never the tier label, selects the
    // persisted port kind.
    graph_source.switch_tiers[0].role = fabric_model::SwitchTierRole::Spine;
    let (_dir, graph) = build_graph(&graph_source);

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::lower_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let err = match validate_lower_graph(
        &trusted_fabric,
        unverified(graph, "graph with changed typed port kind"),
    ) {
        Ok(_) => panic!("a changed typed port kind must not mint a lower witness"),
        Err(err) => err,
    };
    let LowerValidationError::Unmet(unmet) = err else {
        panic!("expected unmet lower obligation, got {err:?}");
    };

    assert!(
        unmet.iter().any(|item| matches!(
            item,
            Unmet::PortTypeMismatch {
                path,
                expected: NodeType::LeafPort,
                actual: NodeType::SpinePort,
            } if path == "leaf-0.p0" || path == "leaf-0.p1"
        )),
        "typed port mismatch was not reported: {unmet:?}"
    );
}

/// RT-ARCH-056: the persisted tier table binds the FabricDef table exactly. A
/// renamed tier keeps every port kind and ordinal, so only the table relation
/// can reject it; a graph without its tier identity files cannot mint.
#[test]
fn switch_tier_table_cannot_mint_lower_witness_when_changed_or_missing() {
    let fabric = tiny_fabric();
    let mut graph_source = fabric.clone();
    graph_source.switch_tiers[0].name = "renamed".into();
    graph_source.switches[0].tier = "renamed".into();
    let (_dir, graph) = build_graph(&graph_source);
    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::lower_validation::checked_connector_catalog(),
        unverified(fabric.clone(), "fabric"),
    )
    .expect("valid FabricDef root");
    let Err(LowerValidationError::Unmet(unmet)) =
        validate_lower_graph(&trusted_fabric, unverified(graph, "renamed tier table"))
    else {
        panic!("a renamed tier table must not mint a lower witness");
    };
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            Unmet::HierarchyMismatch { reason } if reason.starts_with("switch tier table")
        )),
        "tier table mismatch was not reported: {unmet:?}"
    );

    let (dir, graph) = build_graph(&fabric);
    drop(graph);
    for file in fabric_graph::SWITCH_TIER_EVIDENCE_FILES {
        std::fs::remove_file(dir.path().join(file)).expect("remove tier evidence");
    }
    let meta_path = dir.path().join("meta.json");
    let mut meta: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&meta_path).unwrap()).unwrap();
    meta["version"] = 2.into();
    std::fs::write(&meta_path, serde_json::to_vec(&meta).unwrap()).unwrap();
    assert!(
        FabricGraph::open(dir.path()).is_err(),
        "another graph format must be rejected before minting a lower witness"
    );
}

#[test]
fn count_only_switch_ports_cannot_mint_lower_witness() {
    // RT-ARCH-049/033: a count-only bank is rejected by lowering and by the
    // root obligation set before any lower witness could be requested. The
    // lower validator keeps its own independent bank check: comparing the
    // count-only source against a graph that exposes the explicit identities
    // still reports both the bank mismatch and the phantom vertex.
    let explicit = tiny_fabric();
    let (_dir, graph) = build_graph(&explicit);
    assert!(graph.vertex_by_path("leaf-0.p0").is_some());

    let mut fabric = explicit.clone();
    fabric.switches[0].ports.clear();
    assert!(
        fabric_engine::graph_lowering_cardinality(&fabric).is_err(),
        "lowering must not size a count-only bank"
    );
    assert!(
        validate_fabricdef_root(
            fabric_trust::FabricDefRootSource::Generated,
            &crate::lower_validation::checked_connector_catalog(),
            unverified(fabric.clone(), "count-only fabric"),
        )
        .is_err(),
        "a count-only FabricDef must not receive root.fabricdef"
    );

    let unmet = validate_lower(&fabric, &graph).expect("lower comparison runs");
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            Unmet::PortBankCardinalityMismatch {
                owner,
                declared: 2,
                explicit: 0,
                ..
            } if owner == "leaf-0"
        )),
        "count-only source bank was not rejected: {unmet:?}"
    );
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            Unmet::PhantomPort { path, .. } if path == "leaf-0.p0"
        )),
        "unwitnessed graph identity was not rejected: {unmet:?}"
    );
}

#[test]
fn equal_total_rewire_reports_exact_missing_and_phantom_pairs() {
    let fabric = tiny_fabric();
    let mut graph_source = fabric.clone();
    graph_source.connections[0].dst_path = "leaf-0.p1".to_string();
    let (_dir, graph) = build_graph(&graph_source);

    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::lower_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let err = match validate_lower_graph(&trusted_fabric, unverified(graph, "rewired-graph")) {
        Ok(_) => panic!("an equal-cardinality endpoint rewire must not mint a lower witness"),
        Err(error) => error,
    };
    let LowerValidationError::Unmet(unmet) = err else {
        panic!("expected unmet lower obligation, got {err:?}");
    };

    assert!(
        !unmet
            .iter()
            .any(|item| matches!(item, Unmet::EdgeTotalMismatch { .. })),
        "rewire keeps the total cardinality equal: {unmet:?}"
    );
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            Unmet::MissingEdge {
                endpoint_pair,
                expected: 2,
                actual: 0,
            } if endpoint_pair
                == &("compute-0.nic0".to_string(), "leaf-0.p0".to_string())
        )),
        "rewire must report the exact missing pair: {unmet:?}"
    );
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            Unmet::PhantomEdge {
                endpoint_pair,
                expected: 0,
                actual: 2,
            } if endpoint_pair
                == &("compute-0.nic0".to_string(), "leaf-0.p1".to_string())
        )),
        "rewire must report the exact phantom pair: {unmet:?}"
    );
}

#[test]
fn crossbar_accounting_uses_typed_node_kind_not_display_path() {
    let dir = tempfile::tempdir().expect("temp graph dir");
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "opaque-crossbar-label".into(),
            num_vertices: 2,
            estimated_edges: 1,
        },
    )
    .expect("graph builder");
    let root = HierarchyNodeId::from_stable_name("root");
    let left_owner = HierarchyNodeId::from_stable_name("left-owner");
    let right_owner = HierarchyNodeId::from_stable_name("right-owner");
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(root, None, HierarchyKind::Datacenter, 0, 0, "root"),
                HierarchyNodeSpec::new(
                    left_owner,
                    Some(root),
                    HierarchyKind::Switch,
                    0,
                    1,
                    "left-owner",
                ),
                HierarchyNodeSpec::new(
                    right_owner,
                    Some(root),
                    HierarchyKind::Switch,
                    1,
                    2,
                    "right-owner",
                ),
            ],
            ReachabilityScopeContract::Global,
        )
        .expect("typed identity");
    let left_path = "opaque#crossbar-display-only";
    let right_path = "opaque-peer";
    let left = VertexId::from_path(left_path);
    let right = VertexId::from_path(right_path);
    builder
        .add_vertex(
            left,
            VertexAttrs::new(NodeType::GenericPort, left_path).with_parent_id(left_owner),
        )
        .unwrap();
    builder
        .add_vertex(
            right,
            VertexAttrs::new(NodeType::GenericPort, right_path).with_parent_id(right_owner),
        )
        .unwrap();
    builder.vertices_complete().unwrap();
    builder
        .add_edge(
            EdgeId::from_path(left_path, right_path, 0),
            left,
            right,
            EdgeAttrs::new("exact-cable", 0, 100),
        )
        .unwrap();
    builder.finish().unwrap();
    let graph = FabricGraph::open(dir.path()).unwrap();

    let contract = graph_lower_contract(&graph).unwrap();
    assert_eq!(contract.crossbar_edges(), 0);
    assert_eq!(
        contract
            .design_edges()
            .get(&(left_path.to_string(), right_path.to_string(),)),
        Some(&1)
    );
}

/// RT-ARCH-089: rows for a two-cage connector profile table on `tiny_fabric`,
/// one face per cage, under an exact connector catalog.
fn profile_rows(
    catalog: &std::collections::BTreeMap<String, fabric_model::breakout::ConnectorSpec>,
    profile: &str,
) -> fabric_graph::ConnectorProfileEvidenceRows {
    let profiles = catalog.keys().cloned().collect::<Vec<_>>();
    let ordinal = profiles.iter().position(|name| name == profile).unwrap() as u32;
    let pairs = catalog[profile].active_pair_count().unwrap();
    let face = |cage: u32| fabric_graph::PackedConnectorFaceProfile {
        cage,
        face_ordinal: 0,
        profile: ordinal,
        active_pairs: pairs,
        cage_capacity_gbps: 400,
        port_start: cage,
        port_count: 1,
        reserved: 0,
    };
    fabric_graph::ConnectorProfileEvidenceRows {
        connector_catalog_canonical_json: fabric_trust::connector_catalog_canonical_json(catalog)
            .unwrap(),
        connector_catalog_digest: fabric_trust::connector_catalog_digest(catalog).unwrap(),
        profiles,
        cage_count: 2,
        faces: vec![face(0), face(1)],
        face_ports: vec![
            VertexId::from_path("compute-0.nic0"),
            VertexId::from_path("leaf-0.p0"),
        ],
    }
}

fn lower_receipt_hash(
    rows: Option<&fabric_graph::ConnectorProfileEvidenceRows>,
) -> (TempDir, fabric_trust::Validated<FabricGraph>, String) {
    let fabric = tiny_fabric();
    let (dir, graph) = build_graph(&fabric);
    let graph = match rows {
        Some(rows) => {
            drop(graph);
            fabric_graph::write_connector_profile_evidence(dir.path(), rows)
                .expect("write profile table");
            FabricGraph::open(dir.path()).expect("reopen graph with profile table")
        }
        None => graph,
    };
    let root = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::lower_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let validated =
        validate_lower_graph(&root, unverified(graph, "graph")).expect("lowering validates");
    let hash = validated.receipt().last_out_hash().as_str().to_owned();
    (dir, validated, hash)
}

#[test]
fn graphir_receipt_binds_connector_catalog_and_profile_table() {
    let catalog = fabric_model::breakout::default_connector_catalog();
    let lc = profile_rows(&catalog, "LcDuplex");
    let mpo8 = profile_rows(&catalog, "Mpo8");
    let mut reduced_catalog = catalog.clone();
    assert!(reduced_catalog.remove("Mpo32").is_some());
    let other_commitment = profile_rows(&reduced_catalog, "LcDuplex");
    assert_ne!(
        other_commitment.connector_catalog_digest,
        lc.connector_catalog_digest
    );

    // Negative control: a FabricDef-root lowering without a checked
    // resolved-expansion predecessor carries no profile binding, so exact
    // lane queries on it have no evidence to consume.
    let (_absent_dir, absent, absent_hash) = lower_receipt_hash(None);
    assert!(absent.get().connector_profile_evidence().is_none());

    let (dir, bound, bound_hash) = lower_receipt_hash(Some(&lc));
    let evidence = bound
        .get()
        .connector_profile_evidence()
        .expect("table is retained under the receipt");
    assert_eq!(
        evidence.connector_catalog_digest(),
        lc.connector_catalog_digest
    );
    let (_, _, repeat_hash) = lower_receipt_hash(Some(&lc));
    let (_, _, pair_hash) = lower_receipt_hash(Some(&mpo8));
    let (_, _, catalog_hash) = lower_receipt_hash(Some(&other_commitment));

    assert_eq!(
        bound_hash, repeat_hash,
        "the receipt digest is deterministic"
    );
    assert_ne!(
        bound_hash, absent_hash,
        "the receipt binds the table's presence"
    );
    assert_ne!(
        bound_hash, pair_hash,
        "the receipt binds profile identity and pair count"
    );
    assert_ne!(
        bound_hash, catalog_hash,
        "the receipt binds the connector-catalog commitment"
    );

    // A table rewritten after minting (LcDuplex -> Sn: also one pair, so the
    // table remains internally valid) no longer matches the receipt.
    let sn = lc.profiles.iter().position(|name| name == "Sn").unwrap() as u32;
    let rows_path = dir.path().join("identity/connector_face_profiles.bin");
    let mut bytes = std::fs::read(&rows_path).unwrap();
    bytes[8..12].copy_from_slice(&sn.to_le_bytes());
    std::fs::write(&rows_path, bytes).unwrap();
    assert!(
        bound.get().verify_retained_files_unchanged().is_err(),
        "the minted witness detects the rewritten table"
    );
    drop(bound);
    let reopened = FabricGraph::open(dir.path()).expect("rewritten table is self-consistent");
    assert_eq!(
        reopened
            .connector_profile_evidence()
            .unwrap()
            .faces()
            .next()
            .unwrap()
            .profile,
        "Sn"
    );
    assert_ne!(
        fabric_trust::graph_artifact_digest(&reopened).unwrap(),
        bound_hash,
        "a reopen compares against the receipt digest and rejects the mismatch"
    );
}

/// RT-ARCH-361: the explicitly constructed and checked built-in connector
/// catalog this test binds at every FabricDef trust root.
fn checked_connector_catalog() -> fabric_model::connector_geometry::CheckedConnectorCatalog {
    fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin()
        .expect("built-in connector catalog is checked")
}

#[test]
fn changed_physical_medium_cannot_mint_lower_witness() {
    let fabric = two_segment_fabric();
    let (_dir, graph) = build_graph_with_edge_mutation(&fabric, |_id, attrs| {
        attrs.medium = fabric_graph::physical::CableMedium::Copper;
    });
    let trusted = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::lower_validation::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .unwrap();
    assert!(
        validate_lower_graph(&trusted, unverified(graph, "wrong medium")).is_err(),
        "changed cable substance must not mint a lower witness"
    );
}

/// RT-ARCH-846: the groups of the lowering check run side by side; with one fault in the
/// hierarchy group and one in the edge group the report is the serial one, in a pool of one
/// thread and in a pool of eight: the same list, hierarchy before edges.
#[test]
fn two_lowering_faults_are_reported_in_the_serial_order_in_one_and_in_eight_threads() {
    let fabric = tiny_fabric();
    let mut graph_source = fabric.clone();
    graph_source.switch_tiers[0].name = "renamed".into();
    graph_source.switches[0].tier = "renamed".into();
    graph_source.connections[0].positions = 3;
    let report = |threads: usize| {
        let (_dir, graph) = build_graph(&graph_source);
        let trusted_fabric = validate_fabricdef_root(
            fabric_trust::FabricDefRootSource::Generated,
            &checked_connector_catalog(),
            unverified(fabric.clone(), "fabric"),
        )
        .expect("valid FabricDef root");
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        pool.install(|| validate_lower_graph(&trusted_fabric, unverified(graph, "two faults")))
    };
    let Err(LowerValidationError::Unmet(serial)) = report(1) else {
        panic!("two faults must not mint a lower witness");
    };
    let Err(LowerValidationError::Unmet(side_by_side)) = report(8) else {
        panic!("two faults must not mint a lower witness");
    };
    assert_eq!(serial, side_by_side);
    let tier = serial
        .iter()
        .position(|item| {
            matches!(item, Unmet::HierarchyMismatch { reason } if reason.starts_with("switch tier table"))
        })
        .expect("the tier table fault is reported");
    let phantom = serial
        .iter()
        .position(|item| matches!(item, Unmet::PhantomEdge { .. }))
        .expect("the extra strand is reported");
    assert!(tier < phantom, "{serial:?}");
}
