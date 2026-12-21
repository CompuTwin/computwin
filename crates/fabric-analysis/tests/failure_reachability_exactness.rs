use fabric_analysis::{FailureSimulator, ParallelAnalysis};
use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, FailureSet, GraphBuilder, HierarchyKind,
    HierarchyNodeId, HierarchyNodeSpec, NodeType, ReachabilityDomain, ReachabilityScopeContract,
    SwitchTierAssignment, SwitchTierRole, Tier, TopologyMetadata, VertexAttrs, VertexId,
};
use tempfile::TempDir;

/// Leaf tier for a Switch that owns LeafPort vertices: role-typed ports need
/// a tiered owner (RT-ARCH-763).
fn leaf_tier() -> Option<SwitchTierAssignment> {
    Some(SwitchTierAssignment {
        ordinal: 0,
        role: SwitchTierRole::Leaf,
        name: "leaf".into(),
    })
}

fn build_compute_star(compute_count: u32, isolated_index: u32) -> (FabricGraph, TempDir) {
    let directory = TempDir::new().expect("temporary graph");
    let compute_owner = HierarchyNodeId::from_stable_name("exact-failure-computes");
    let switch_owner = HierarchyNodeId::from_stable_name("exact-failure-leaf");
    let mut builder = GraphBuilder::new(
        directory.path(),
        TopologyMetadata {
            name: "exact-failure-reachability".into(),
            num_vertices: u64::from(compute_count) + 1,
            estimated_edges: u64::from(compute_count - 1),
        },
    )
    .unwrap();
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(
                    compute_owner,
                    None,
                    HierarchyKind::Compute,
                    0,
                    0,
                    "compute-owner",
                ),
                HierarchyNodeSpec::new(
                    switch_owner,
                    None,
                    HierarchyKind::Switch,
                    1,
                    1,
                    "leaf-owner",
                )
                .with_switch_tier(leaf_tier()),
            ],
            ReachabilityScopeContract::Global,
        )
        .unwrap();

    let compute_ids = (0..compute_count)
        .map(|index| {
            let id = VertexId::from_path(&format!("compute-{index}"));
            builder
                .add_vertex(
                    id,
                    VertexAttrs::new(NodeType::ComputeNic, format!("compute-{index}"))
                        .with_parent_id(compute_owner),
                )
                .unwrap();
            id
        })
        .collect::<Vec<_>>();
    let leaf_id = VertexId::from_path("leaf-0");
    builder
        .add_vertex(
            leaf_id,
            VertexAttrs::new(NodeType::LeafPort, "leaf-0").with_parent_id(switch_owner),
        )
        .unwrap();
    builder.vertices_complete().unwrap();

    for (index, &compute_id) in compute_ids.iter().enumerate() {
        if index as u32 == isolated_index {
            continue;
        }
        builder
            .add_edge(
                EdgeId::from_vertices(compute_id, leaf_id, 0),
                compute_id,
                leaf_id,
                EdgeAttrs::new(format!("cable-{index}"), 2, 100),
            )
            .unwrap();
    }
    builder.finish().unwrap();
    let graph = FabricGraph::open(directory.path()).unwrap();
    (graph, directory)
}

fn build_two_domain_graph(scope: ReachabilityScopeContract) -> (FabricGraph, TempDir) {
    let directory = TempDir::new().expect("temporary graph");
    let compute_owner = HierarchyNodeId::from_stable_name("two-domain-computes");
    let switch_owner = HierarchyNodeId::from_stable_name("two-domain-leaves");
    let mut builder = GraphBuilder::new(
        directory.path(),
        TopologyMetadata {
            name: "two-domain-reachability".into(),
            num_vertices: 6,
            estimated_edges: 4,
        },
    )
    .unwrap();
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(
                    compute_owner,
                    None,
                    HierarchyKind::Compute,
                    0,
                    0,
                    "two-domain-computes",
                ),
                HierarchyNodeSpec::new(
                    switch_owner,
                    None,
                    HierarchyKind::Switch,
                    1,
                    1,
                    "two-domain-leaves",
                )
                .with_switch_tier(leaf_tier()),
            ],
            scope,
        )
        .unwrap();

    let compute_ids = (0..4)
        .map(|index| {
            let id = VertexId::from_path(&format!("domain-compute-{index}"));
            builder
                .add_vertex(
                    id,
                    VertexAttrs::new(NodeType::ComputeNic, format!("domain-compute-{index}"))
                        .with_parent_id(compute_owner),
                )
                .unwrap();
            id
        })
        .collect::<Vec<_>>();
    let leaf_ids = (0..2)
        .map(|index| {
            let id = VertexId::from_path(&format!("domain-leaf-{index}"));
            builder
                .add_vertex(
                    id,
                    VertexAttrs::new(NodeType::LeafPort, format!("domain-leaf-{index}"))
                        .with_parent_id(switch_owner),
                )
                .unwrap();
            id
        })
        .collect::<Vec<_>>();
    builder.vertices_complete().unwrap();
    for (index, &compute_id) in compute_ids.iter().enumerate() {
        let leaf_id = leaf_ids[index / 2];
        builder
            .add_edge(
                EdgeId::from_vertices(compute_id, leaf_id, 0),
                compute_id,
                leaf_id,
                EdgeAttrs::new(format!("domain-cable-{index}"), 2, 100),
            )
            .unwrap();
    }
    builder.finish().unwrap();
    (FabricGraph::open(directory.path()).unwrap(), directory)
}

fn build_two_compute_switch_path() -> (FabricGraph, TempDir) {
    let directory = TempDir::new().expect("temporary graph");
    let compute_owner = HierarchyNodeId::from_stable_name("path-compute-owner");
    let switch_owner = HierarchyNodeId::from_stable_name("path-switch-owner");
    let mut builder = GraphBuilder::new(
        directory.path(),
        TopologyMetadata {
            name: "two-compute-switch-path".into(),
            num_vertices: 4,
            estimated_edges: 3,
        },
    )
    .unwrap();
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(
                    compute_owner,
                    None,
                    HierarchyKind::Compute,
                    0,
                    0,
                    "path-compute-owner",
                ),
                HierarchyNodeSpec::new(
                    switch_owner,
                    None,
                    HierarchyKind::Switch,
                    1,
                    1,
                    "path-switch-owner",
                )
                .with_switch_tier(leaf_tier()),
            ],
            ReachabilityScopeContract::Global,
        )
        .unwrap();
    let compute_ids = (0..2)
        .map(|index| {
            let id = VertexId::from_path(&format!("path-compute-{index}"));
            builder
                .add_vertex(
                    id,
                    VertexAttrs::new(NodeType::ComputeNic, format!("path-compute-{index}"))
                        .with_parent_id(compute_owner),
                )
                .unwrap();
            id
        })
        .collect::<Vec<_>>();
    let switch_ids = (0..2)
        .map(|index| {
            let id = VertexId::from_path(&format!("path-switch-{index}"));
            builder
                .add_vertex(
                    id,
                    VertexAttrs::new(NodeType::LeafPort, format!("path-switch-{index}"))
                        .with_parent_id(switch_owner),
                )
                .unwrap();
            id
        })
        .collect::<Vec<_>>();
    builder.vertices_complete().unwrap();
    for (index, left, right, name) in [
        (0, compute_ids[0], switch_ids[0], "path-access-0"),
        (1, switch_ids[0], switch_ids[1], "path-backbone"),
        (2, switch_ids[1], compute_ids[1], "path-access-1"),
    ] {
        builder
            .add_edge(
                EdgeId::from_vertices(left, right, index),
                left,
                right,
                EdgeAttrs::new(name, 2, 100),
            )
            .unwrap();
    }
    builder.finish().unwrap();
    (FabricGraph::open(directory.path()).unwrap(), directory)
}

fn two_explicit_domains() -> ReachabilityScopeContract {
    ReachabilityScopeContract::Domains(vec![
        ReachabilityDomain::new(
            (0..2)
                .map(|index| VertexId::from_path(&format!("domain-compute-{index}")))
                .collect(),
        ),
        ReachabilityDomain::new(
            (2..4)
                .map(|index| VertexId::from_path(&format!("domain-compute-{index}")))
                .collect(),
        ),
    ])
}

#[test]
fn domain_healthy_isolation_is_fully_reachable() {
    let (graph, _directory) = build_two_domain_graph(two_explicit_domains());
    let report = FailureSimulator::new(&graph)
        .unwrap()
        .compute_tier_reachability(&FailureSet::new())
        .unwrap();

    assert_eq!(report.compute_count, 4);
    assert_eq!(report.fully_reachable, 4);
    assert_eq!(report.partially_reachable, 0);
    assert_eq!(report.isolated, 0);
    assert_eq!(report.avg_reachability, 1.0);
}

#[test]
fn domain_cable_cut_affects_only_its_declared_compute_population() {
    let (graph, _directory) = build_two_domain_graph(two_explicit_domains());
    let failure = graph.fail_cable_by_name("domain-cable-0").unwrap();
    let report = FailureSimulator::new(&graph)
        .unwrap()
        .compute_tier_reachability(&failure)
        .unwrap();

    assert_eq!(report.compute_count, 4);
    assert_eq!(report.fully_reachable, 2);
    assert_eq!(report.partially_reachable, 0);
    assert_eq!(report.isolated, 2);
    assert_eq!(report.avg_reachability, 0.5);
}

#[test]
fn domain_switch_adjacent_computes_without_a_required_peer_are_isolated() {
    let (graph, _directory) = build_two_compute_switch_path();
    let failure = graph.fail_cable_by_name("path-backbone").unwrap();
    let report = FailureSimulator::new(&graph)
        .unwrap()
        .compute_tier_reachability(&failure)
        .unwrap();

    assert_eq!(report.compute_count, 2);
    assert_eq!(report.fully_reachable, 0);
    assert_eq!(report.partially_reachable, 0);
    assert_eq!(report.isolated, 2);
    assert_eq!(report.avg_reachability, 0.0);
}

#[test]
fn domain_failed_compute_is_excluded_from_its_required_population() {
    let (graph, _directory) = build_two_domain_graph(two_explicit_domains());
    let failure = graph.fail_vertices([VertexId::from_path("domain-compute-0")]);
    let report = FailureSimulator::new(&graph)
        .unwrap()
        .compute_tier_reachability(&failure)
        .unwrap();

    assert_eq!(report.compute_count, 3);
    assert_eq!(report.fully_reachable, 3);
    assert_eq!(report.partially_reachable, 0);
    assert_eq!(report.isolated, 0);
    assert_eq!(report.avg_reachability, 1.0);
}

#[test]
fn domain_global_scope_still_rejects_disconnected_compute_population() {
    let (graph, _directory) = build_two_domain_graph(ReachabilityScopeContract::Global);
    let report = FailureSimulator::new(&graph)
        .unwrap()
        .compute_tier_reachability(&FailureSet::new())
        .unwrap();

    assert_eq!(report.compute_count, 4);
    assert_eq!(report.fully_reachable, 0);
    assert_eq!(report.partially_reachable, 4);
    assert_eq!(report.isolated, 0);
    assert!((report.avg_reachability - 1.0 / 3.0).abs() < 1e-12);
}

#[test]
fn domain_malformed_scope_cannot_be_opened_for_analysis() {
    let (graph, directory) = build_two_domain_graph(two_explicit_domains());
    drop(graph);
    let membership_path = directory.path().join("identity/reachability_members.bin");
    let mut membership = std::fs::read(&membership_path).unwrap();
    membership[..4].copy_from_slice(&u32::MAX.to_le_bytes());
    std::fs::write(membership_path, membership).unwrap();
    let error = FabricGraph::open(directory.path()).err().unwrap();
    assert!(matches!(error, fabric_graph::GraphError::InvalidFormat(_)));
}

#[test]
fn failure_report_counts_a_defect_outside_the_old_stride_exactly() {
    // 2,001 / 1,000 produced stride 2. The old implementation visited only
    // even compute indices and therefore missed isolated compute 1,999.
    let (graph, _directory) = build_compute_star(2_001, 1_999);
    let report = FailureSimulator::new(&graph)
        .unwrap()
        .compute_tier_reachability(&FailureSet::new())
        .unwrap();

    assert_eq!(report.compute_count, 2_001);
    assert_eq!(report.fully_reachable, 0);
    assert_eq!(report.partially_reachable, 2_000);
    assert_eq!(report.isolated, 1);
    assert_eq!(
        report.fully_reachable + report.partially_reachable + report.isolated,
        report.compute_count
    );
}

#[test]
fn exact_failure_report_is_invariant_to_vertex_order() {
    let (early, _early_directory) = build_compute_star(33, 3);
    let (late, _late_directory) = build_compute_star(33, 30);
    let failure = FailureSet::new();
    let early = FailureSimulator::new(&early)
        .unwrap()
        .compute_tier_reachability(&failure)
        .unwrap();
    let late = FailureSimulator::new(&late)
        .unwrap()
        .compute_tier_reachability(&failure)
        .unwrap();

    assert_eq!(early.compute_count, late.compute_count);
    assert_eq!(early.fully_reachable, late.fully_reachable);
    assert_eq!(early.partially_reachable, late.partially_reachable);
    assert_eq!(early.isolated, late.isolated);
    assert_eq!(early.avg_reachability, late.avg_reachability);
}

#[test]
fn exact_failure_buckets_sum_to_every_active_compute() {
    let (graph, _directory) = build_compute_star(33, 3);
    let failure = graph.fail_vertices([VertexId::from_path("compute-4")]);
    let report = FailureSimulator::new(&graph)
        .unwrap()
        .compute_tier_reachability(&failure)
        .unwrap();

    assert_eq!(report.compute_count, 32);
    assert_eq!(report.fully_reachable, 0);
    assert_eq!(report.partially_reachable, 31);
    assert_eq!(report.isolated, 1);
    assert_eq!(
        report.fully_reachable + report.partially_reachable + report.isolated,
        report.compute_count
    );
}

#[test]
fn approximate_connectivity_reports_observed_sample_and_provenance_without_scaling() {
    let (graph, _directory) = build_compute_star(33, 3);
    let report = ParallelAnalysis::new(&graph)
        .approximate_tier_pair_connectivity(Tier::Compute, Tier::Leaf, 3, &FailureSet::new())
        .unwrap();

    assert_eq!(report.provenance.total_population, 33);
    assert_eq!(report.provenance.sampled_population, 3);
    assert_eq!(report.provenance.requested_sample_size, 3);
    assert!(report.provenance.deterministic);
    assert_eq!(report.provenance.seed, None);
    // These are the three actually observed source/target pairs. They are not
    // multiplied into an exact-looking 33-pair population estimate.
    assert_eq!(report.observed.total_pairs, 3);
    assert_eq!(report.observed.connected_pairs, 3);
}
