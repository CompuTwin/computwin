//! Exact switch-removal reachability is scoped to persisted compute domains.

use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyNodeId,
    HierarchyNodeSpec, NodeType, ReachabilityDomain, ReachabilityScopeContract,
    SwitchTierAssignment, SwitchTierRole, TopologyMetadata, VertexAttrs, VertexId,
};
use fabric_validate::graph::{
    FabricOnlyNMinus1PerNicResilience, FabricOnlyNMinus1Resilience, NMinus1Resilience,
};
use fabric_validate::{CheckSeverity, GraphCheck, GraphContext};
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

#[derive(Clone, Copy)]
enum Wiring {
    IndependentRedundant,
    FirstDomainWeak,
    SharedSingle,
    SharedRedundant,
    CrossbarOnly,
    NestedSwitchOwner,
}

fn compute_paths() -> [&'static str; 4] {
    ["compute-a0", "compute-a1", "compute-b0", "compute-b1"]
}

fn compute_ids() -> [VertexId; 4] {
    compute_paths().map(VertexId::from_path)
}

fn explicit_domains() -> ReachabilityScopeContract {
    let compute = compute_ids();
    ReachabilityScopeContract::Domains(vec![
        ReachabilityDomain::new(compute[..2].to_vec()),
        ReachabilityDomain::new(compute[2..].to_vec()),
    ])
}

fn build_graph(
    scope: ReachabilityScopeContract,
    wiring: Wiring,
) -> fabric_graph::Result<(TempDir, FabricGraph)> {
    let (switch_names, edges): (&[&str], &[(usize, usize)]) = match wiring {
        Wiring::IndependentRedundant => (
            &["switch-a0", "switch-a1", "switch-b0", "switch-b1"],
            &[
                (0, 0),
                (0, 1),
                (1, 0),
                (1, 1),
                (2, 2),
                (2, 3),
                (3, 2),
                (3, 3),
            ],
        ),
        Wiring::FirstDomainWeak => (
            &["switch-a0", "switch-b0", "switch-b1"],
            &[(0, 0), (1, 0), (2, 1), (2, 2), (3, 1), (3, 2)],
        ),
        Wiring::SharedSingle => (&["switch-shared"], &[(0, 0), (1, 0), (2, 0), (3, 0)]),
        Wiring::SharedRedundant => (
            &["switch-shared-0", "switch-shared-1"],
            &[
                (0, 0),
                (0, 1),
                (1, 0),
                (1, 1),
                (2, 0),
                (2, 1),
                (3, 0),
                (3, 1),
            ],
        ),
        Wiring::CrossbarOnly => (&["switch-crossbar-only"], &[(0, 0), (1, 0), (2, 0), (3, 0)]),
        Wiring::NestedSwitchOwner => (&["switch-nested"], &[(0, 0), (1, 0), (2, 0), (3, 0)]),
    };
    let directory = TempDir::new()?;
    let graph_path = directory.path().join("n-minus-1.graph");
    let mut builder = GraphBuilder::new(
        &graph_path,
        TopologyMetadata {
            name: "n-minus-1-domains".into(),
            num_vertices: (4
                + switch_names.len()
                + if matches!(wiring, Wiring::CrossbarOnly) {
                    edges.len()
                } else {
                    0
                }) as u64,
            estimated_edges: edges.len() as u64
                * if matches!(wiring, Wiring::CrossbarOnly) {
                    2
                } else {
                    1
                },
        },
    )?;
    let compute_owner = HierarchyNodeId::from_stable_name("n1-compute-owner");
    let mut hierarchy = vec![HierarchyNodeSpec::new(
        compute_owner,
        None,
        HierarchyKind::Compute,
        0,
        0,
        "n1-compute-owner",
    )];
    // Switches owning LeafPort vertices are tiered leaves; crossbar-only
    // switches own GenericPorts and stay untiered (RT-ARCH-763).
    let owner_tier = if matches!(wiring, Wiring::CrossbarOnly) {
        None
    } else {
        leaf_tier()
    };
    hierarchy.extend(switch_names.iter().enumerate().map(|(index, name)| {
        HierarchyNodeSpec::new(
            HierarchyNodeId::from_stable_name(name),
            None,
            HierarchyKind::Switch,
            (index + 1) as u32,
            (index + 1) as u32,
            *name,
        )
        .with_switch_tier(owner_tier.clone())
    }));
    let nested_owner = HierarchyNodeId::from_stable_name("switch-nested-child");
    if matches!(wiring, Wiring::NestedSwitchOwner) {
        hierarchy.push(
            HierarchyNodeSpec::new(
                nested_owner,
                Some(HierarchyNodeId::from_stable_name("switch-nested")),
                HierarchyKind::Switch,
                0,
                2,
                "switch-nested-child",
            )
            .with_switch_tier(owner_tier.clone()),
        );
    }
    builder.set_typed_identity(hierarchy, scope)?;

    let compute = compute_ids();
    for (id, path) in compute.into_iter().zip(compute_paths()) {
        builder.add_vertex(
            id,
            VertexAttrs::new(NodeType::ComputeNic, path).with_parent_id(compute_owner),
        )?;
    }
    let switches = switch_names
        .iter()
        .map(|name| {
            let id = VertexId::from_path(name);
            builder.add_vertex(
                id,
                VertexAttrs::new(
                    if matches!(wiring, Wiring::CrossbarOnly) {
                        NodeType::CrossbarPort
                    } else {
                        NodeType::LeafPort
                    },
                    *name,
                )
                .with_parent_id(if matches!(wiring, Wiring::NestedSwitchOwner) {
                    nested_owner
                } else {
                    HierarchyNodeId::from_stable_name(name)
                }),
            )?;
            Ok(id)
        })
        .collect::<fabric_graph::Result<Vec<_>>>()?;
    // GraphIR v4+ forbids a physical cable on a forwarding hub. A switch
    // without tier ports therefore receives its cables on non-tier
    // GenericPorts that forward through the switch-owned hub.
    let hub_ports = if matches!(wiring, Wiring::CrossbarOnly) {
        edges
            .iter()
            .enumerate()
            .map(|(index, &(_, switch_index))| {
                let name = switch_names[switch_index];
                let path = format!("{name}.p{index}");
                let id = VertexId::from_path(&path);
                builder.add_vertex(
                    id,
                    VertexAttrs::new(NodeType::GenericPort, path)
                        .with_parent_id(HierarchyNodeId::from_stable_name(name)),
                )?;
                Ok(Some(id))
            })
            .collect::<fabric_graph::Result<Vec<_>>>()?
    } else {
        vec![None; edges.len()]
    };
    builder.vertices_complete()?;
    for (index, &(compute_index, switch_index)) in edges.iter().enumerate() {
        let left = compute[compute_index];
        let mut right = switches[switch_index];
        if let Some(port) = hub_ports[index] {
            builder.add_forwarding_edge(
                EdgeId::from_vertices(port, right, 0),
                port,
                right,
                HierarchyNodeId::from_stable_name(switch_names[switch_index]),
            )?;
            right = port;
        }
        builder.add_edge(
            EdgeId::from_vertices(left, right, 0),
            left,
            right,
            EdgeAttrs::new(format!("n1-cable-{index}"), 0, 100),
        )?;
    }
    builder.finish()?;
    let graph = FabricGraph::open(graph_path)?;
    Ok((directory, graph))
}

fn check(graph: &FabricGraph) -> fabric_validate::CheckResult {
    NMinus1Resilience.check(&GraphContext { graph })
}

#[test]
fn n_minus_1_two_isolated_redundant_domains_pass() {
    let (_directory, graph) =
        build_graph(explicit_domains(), Wiring::IndependentRedundant).unwrap();
    let result = check(&graph);

    assert!(result.passed, "{result:?}");
    assert_eq!(result.details.as_ref().unwrap()["required_domains"], 2);
    assert_eq!(result.details.as_ref().unwrap()["switches_tested"], 4);
}

#[test]
fn n_minus_1_reports_only_the_weak_domain_and_exact_unreachable_member() {
    let (_directory, graph) = build_graph(explicit_domains(), Wiring::FirstDomainWeak).unwrap();
    let result = check(&graph);

    assert!(!result.passed);
    assert_eq!(result.severity, CheckSeverity::Warning);
    let details = result.details.as_ref().unwrap();
    assert_eq!(details["required_domains"], 2);
    assert_eq!(details["failed_count"], 1);
    assert_eq!(details["failed_domain_obligations"], 1);
    let failures = details["failures"].as_array().unwrap();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0]["domain"], 0);
    assert_eq!(failures[0]["domain_population"], 2);
    assert_eq!(failures[0]["switch"], "switch-a0");
    assert_eq!(
        failures[0]["source_compute_id"],
        compute_ids()[0].to_string()
    );
    assert_eq!(failures[0]["affected_compute"], 2);
    assert_eq!(failures[0]["unreachable_compute"], 1);
    assert_eq!(failures[0]["unreachable_from_source"], 1);
    assert_eq!(failures[0]["unreachable_members"], serde_json::json!([1]));
    assert_eq!(
        failures[0]["unreachable_member_ids"],
        serde_json::json!([compute_ids()[1].to_string()])
    );
}

#[test]
fn n_minus_1_shared_switch_has_two_domain_witnesses_but_one_failed_switch() {
    let (_directory, graph) = build_graph(explicit_domains(), Wiring::SharedSingle).unwrap();
    let result = check(&graph);

    assert!(!result.passed);
    assert_eq!(result.severity, CheckSeverity::Warning);
    let details = result.details.as_ref().unwrap();
    assert_eq!(details["total_switches"], 1);
    assert_eq!(details["failed_count"], 1);
    assert_eq!(details["failed_domain_obligations"], 2);
    let failures = details["failures"].as_array().unwrap();
    assert_eq!(failures.len(), 2);
    assert_eq!(failures[0]["domain"], 0);
    assert_eq!(failures[1]["domain"], 1);
    assert!(failures
        .iter()
        .all(|failure| failure["switch"] == "switch-shared"));
}

#[test]
fn n_minus_1_global_scope_still_requires_all_computes_to_connect() {
    let (_directory, graph) = build_graph(
        ReachabilityScopeContract::Global,
        Wiring::IndependentRedundant,
    )
    .unwrap();
    let result = check(&graph);

    assert!(!result.passed);
    assert_eq!(result.severity, CheckSeverity::Error);
    assert_eq!(result.details.as_ref().unwrap()["required_domains"], 1);
}

#[test]
fn n_minus_1_global_scope_passes_redundant_shared_switches() {
    let (_directory, graph) =
        build_graph(ReachabilityScopeContract::Global, Wiring::SharedRedundant).unwrap();
    let result = check(&graph);

    assert!(result.passed, "{result:?}");
    assert_eq!(result.details.as_ref().unwrap()["required_domains"], 1);
    assert_eq!(result.details.as_ref().unwrap()["switches_tested"], 2);
}

#[test]
fn n_minus_1_removes_a_switch_owned_crossbar_even_without_tier_ports() {
    let (_directory, graph) =
        build_graph(ReachabilityScopeContract::Global, Wiring::CrossbarOnly).unwrap();
    let result = check(&graph);

    assert!(!result.passed);
    assert_eq!(result.severity, CheckSeverity::Warning);
    let details = result.details.as_ref().unwrap();
    assert_eq!(details["total_switches"], 1);
    assert_eq!(details["failed_count"], 1);
    assert_eq!(details["failures"][0]["switch"], "switch-crossbar-only");
    // No tier ports: the hub plus its four non-tier GenericPorts.
    assert_eq!(details["failures"][0]["ports_removed"], 0);
    assert_eq!(details["failures"][0]["vertices_removed"], 5);
}

#[test]
fn n_minus_1_removes_vertices_owned_by_a_switch_descendant() {
    let (_directory, graph) =
        build_graph(ReachabilityScopeContract::Global, Wiring::NestedSwitchOwner).unwrap();
    let result = check(&graph);

    assert!(!result.passed);
    assert_eq!(result.severity, CheckSeverity::Warning);
    let details = result.details.as_ref().unwrap();
    assert_eq!(details["total_switches"], 2);
    assert_eq!(details["failed_count"], 2);
    let failures = details["failures"].as_array().unwrap();
    assert!(failures.iter().any(|failure| {
        failure["switch"] == "switch-nested"
            && failure["ports_removed"] == 1
            && failure["vertices_removed"] == 1
    }));
}

#[test]
fn fabric_only_n_minus_1_uses_exact_domains_and_removes_switch_descendants() {
    let (_directory, independent) =
        build_graph(explicit_domains(), Wiring::IndependentRedundant).unwrap();
    let independent_result = FabricOnlyNMinus1Resilience.check(&GraphContext {
        graph: &independent,
    });
    assert!(independent_result.passed, "{independent_result:?}");
    assert_eq!(
        independent_result.details.as_ref().unwrap()["switches_tested"],
        4
    );

    let (_directory, nested) =
        build_graph(ReachabilityScopeContract::Global, Wiring::NestedSwitchOwner).unwrap();
    // One compute owner holds all four NICs, so the per-device check passes vacuously; removing
    // the switch's descendants is judged per NIC.
    let nested_device = FabricOnlyNMinus1Resilience.check(&GraphContext { graph: &nested });
    assert!(nested_device.passed, "{nested_device:?}");
    let nested_result = FabricOnlyNMinus1PerNicResilience.check(&GraphContext { graph: &nested });
    assert!(!nested_result.passed, "{nested_result:?}");
    assert_eq!(
        nested_result.details.as_ref().unwrap()["failed_switches"],
        2
    );
    let samples = nested_result.details.as_ref().unwrap()["sample_failures"]
        .as_array()
        .unwrap();
    assert!(samples
        .iter()
        .any(|sample| sample["switch"] == "switch-nested"));
}

#[test]
fn n_minus_1_overlapping_and_empty_domains_are_rejected_before_analysis() {
    let compute = compute_ids();
    let overlap = ReachabilityScopeContract::Domains(vec![
        ReachabilityDomain::new(compute[..2].to_vec()),
        ReachabilityDomain::new(compute[1..].to_vec()),
    ]);
    let empty = ReachabilityScopeContract::Domains(vec![
        ReachabilityDomain::new(Vec::new()),
        ReachabilityDomain::new(compute.to_vec()),
    ]);
    let overlap_error = build_graph(overlap, Wiring::SharedSingle).err().unwrap();
    assert!(overlap_error.to_string().contains("appears more than once"));
    let empty_error = build_graph(empty, Wiring::SharedSingle).err().unwrap();
    assert!(empty_error.to_string().contains("is empty"));
}

#[test]
fn n_minus_1_malformed_persisted_scope_is_rejected_when_graph_opens() {
    let (directory, graph) = build_graph(explicit_domains(), Wiring::IndependentRedundant).unwrap();
    drop(graph);
    let graph_path = directory.path().join("n-minus-1.graph");
    let members_path = graph_path.join("identity/reachability_members.bin");
    let mut members = std::fs::read(&members_path).unwrap();
    members[..4].copy_from_slice(&u32::MAX.to_le_bytes());
    std::fs::write(members_path, members).unwrap();

    let error = FabricGraph::open(graph_path).err().unwrap();
    assert!(matches!(error, fabric_graph::GraphError::InvalidFormat(_)));
}
