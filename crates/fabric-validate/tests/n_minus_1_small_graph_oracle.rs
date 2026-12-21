//! Exhaustive, independent switch-removal oracle for persisted compute scopes.
//!
//! The expected relation comes only from the authored bipartite edge mask.
//! A small Floyd-Warshall closure supplies pairwise reachability; no production
//! graph traversal, component index, or N-1 helper participates in the oracle.

use std::collections::{BTreeMap, BTreeSet};

use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyNodeId,
    HierarchyNodeSpec, NodeType, ReachabilityDomain, ReachabilityScopeContract,
    SwitchTierAssignment, SwitchTierRole, TopologyMetadata, VertexAttrs, VertexId,
};
use fabric_validate::graph::NMinus1Resilience;
use fabric_validate::{CheckSeverity, GraphCheck, GraphContext};
use serde_json::{json, Value};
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

const COMPUTES: usize = 4;
const SWITCHES: usize = 2;
const VERTICES: usize = COMPUTES + SWITCHES;
const EDGE_SLOTS: [(usize, usize); COMPUTES * SWITCHES] = [
    (0, 0),
    (0, 1),
    (1, 0),
    (1, 1),
    (2, 0),
    (2, 1),
    (3, 0),
    (3, 1),
];
const SWITCH_NAMES: [&str; SWITCHES] = ["oracle-switch-0", "oracle-switch-1"];

#[derive(Clone, Copy, Debug)]
enum Scope {
    Global,
    TwoDomains,
}

impl Scope {
    fn domains(self) -> Vec<Vec<usize>> {
        match self {
            Self::Global => vec![vec![0, 1, 2, 3]],
            Self::TwoDomains => vec![vec![0, 1], vec![2, 3]],
        }
    }

    fn persisted(self, compute: &[VertexId; COMPUTES]) -> ReachabilityScopeContract {
        match self {
            Self::Global => ReachabilityScopeContract::Global,
            Self::TwoDomains => ReachabilityScopeContract::Domains(vec![
                ReachabilityDomain::new(compute[..2].to_vec()),
                ReachabilityDomain::new(compute[2..].to_vec()),
            ]),
        }
    }
}

fn compute_ids() -> [VertexId; COMPUTES] {
    std::array::from_fn(|index| VertexId::from_path(&format!("oracle-compute-{index}")))
}

fn build_case(mask: u16, scope: Scope) -> (TempDir, FabricGraph) {
    let directory = TempDir::new().unwrap();
    let path = directory.path().join("switch-oracle.graph");
    let mut builder = GraphBuilder::new(
        &path,
        TopologyMetadata {
            name: format!("n-minus-1-oracle-{scope:?}-{mask:08b}"),
            num_vertices: VERTICES as u64,
            estimated_edges: mask.count_ones() as u64,
        },
    )
    .unwrap();
    let compute_owner = HierarchyNodeId::from_stable_name("oracle-compute-owner");
    let switch_owners = SWITCH_NAMES.map(HierarchyNodeId::from_stable_name);
    let mut hierarchy = vec![HierarchyNodeSpec::new(
        compute_owner,
        None,
        HierarchyKind::Compute,
        0,
        0,
        "oracle-compute-owner",
    )];
    hierarchy.extend(SWITCH_NAMES.iter().enumerate().map(|(index, &name)| {
        HierarchyNodeSpec::new(
            switch_owners[index],
            None,
            HierarchyKind::Switch,
            (index + 1) as u32,
            (index + 1) as u32,
            name,
        )
        .with_switch_tier(leaf_tier())
    }));
    let compute = compute_ids();
    builder
        .set_typed_identity(hierarchy, scope.persisted(&compute))
        .unwrap();
    for (index, id) in compute.iter().copied().enumerate() {
        builder
            .add_vertex(
                id,
                VertexAttrs::new(NodeType::ComputeNic, format!("oracle-compute-{index}"))
                    .with_parent_id(compute_owner),
            )
            .unwrap();
    }
    let switches = SWITCH_NAMES.map(VertexId::from_path);
    for (index, id) in switches.iter().copied().enumerate() {
        builder
            .add_vertex(
                id,
                VertexAttrs::new(NodeType::LeafPort, SWITCH_NAMES[index])
                    .with_parent_id(switch_owners[index]),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for (slot, &(compute_index, switch_index)) in EDGE_SLOTS.iter().enumerate() {
        if mask & (1 << slot) == 0 {
            continue;
        }
        let left = compute[compute_index];
        let right = switches[switch_index];
        builder
            .add_edge(
                EdgeId::from_vertices(left, right, 0),
                left,
                right,
                EdgeAttrs::new(format!("oracle-cable-{slot}"), 0, 100),
            )
            .unwrap();
    }
    builder.finish().unwrap();
    let graph = FabricGraph::open(path).unwrap();
    (directory, graph)
}

/// Transitive closure over the authored mask, independent of GraphIR adjacency.
fn pairwise_reachability(mask: u16, removed: Option<usize>) -> [[bool; VERTICES]; VERTICES] {
    let mut reachable = [[false; VERTICES]; VERTICES];
    for (vertex, row) in reachable.iter_mut().enumerate() {
        if Some(vertex) != removed {
            row[vertex] = true;
        }
    }
    for (slot, &(compute, switch)) in EDGE_SLOTS.iter().enumerate() {
        let switch = COMPUTES + switch;
        if mask & (1 << slot) != 0 && Some(compute) != removed && Some(switch) != removed {
            reachable[compute][switch] = true;
            reachable[switch][compute] = true;
        }
    }
    for via in 0..VERTICES {
        for source in 0..VERTICES {
            for target in 0..VERTICES {
                reachable[source][target] |= reachable[source][via] && reachable[via][target];
            }
        }
    }
    reachable
}

fn unreachable_from_first(
    domain: &[usize],
    reachable: &[[bool; VERTICES]; VERTICES],
) -> Vec<usize> {
    domain
        .iter()
        .copied()
        .filter(|&member| !reachable[domain[0]][member])
        .collect()
}

fn stable_compute_ids(members: &[usize]) -> Vec<String> {
    let ids = compute_ids();
    members
        .iter()
        .map(|&member| ids[member].to_string())
        .collect()
}

fn expected_baseline_failures(mask: u16, domains: &[Vec<usize>]) -> Vec<Value> {
    let reachable = pairwise_reachability(mask, None);
    domains
        .iter()
        .enumerate()
        .filter_map(|(domain_index, domain)| {
            let unreachable = unreachable_from_first(domain, &reachable);
            (!unreachable.is_empty()).then(|| {
                json!({
                    "domain": domain_index,
                    "domain_population": domain.len(),
                    "source_compute": domain[0],
                    "source_compute_id": compute_ids()[domain[0]].to_string(),
                    "affected_compute": domain.len(),
                    "unreachable_members": unreachable,
                    "unreachable_member_ids": stable_compute_ids(&unreachable),
                })
            })
        })
        .collect()
}

fn expected_switch_failures(mask: u16, domains: &[Vec<usize>]) -> BTreeMap<(String, usize), Value> {
    let mut failures = BTreeMap::new();
    for (switch_index, &name) in SWITCH_NAMES.iter().enumerate() {
        let reachable = pairwise_reachability(mask, Some(COMPUTES + switch_index));
        for (domain_index, domain) in domains.iter().enumerate() {
            let unreachable = unreachable_from_first(domain, &reachable);
            if unreachable.is_empty() {
                continue;
            }
            failures.insert(
                (name.to_string(), domain_index),
                json!({
                    "switch": name,
                    "switch_id": format!("{:016x}", HierarchyNodeId::from_stable_name(name).raw()),
                    "ports_removed": 1,
                    "vertices_removed": 1,
                    "domain": domain_index,
                    "domain_population": domain.len(),
                    "source_compute": domain[0],
                    "source_compute_id": compute_ids()[domain[0]].to_string(),
                    "affected_compute": domain.len(),
                    "unreachable_compute": unreachable.len(),
                    "unreachable_from_source": unreachable.len(),
                    "unreachable_members": unreachable,
                    "unreachable_member_ids": stable_compute_ids(&unreachable),
                }),
            );
        }
    }
    failures
}

fn actual_switch_failures(details: &Value) -> BTreeMap<(String, usize), Value> {
    let mut failures = BTreeMap::new();
    for failure in details["failures"].as_array().unwrap() {
        let key = (
            failure["switch"].as_str().unwrap().to_string(),
            failure["domain"].as_u64().unwrap() as usize,
        );
        assert!(failures.insert(key, failure.clone()).is_none());
    }
    failures
}

#[test]
fn declared_domains_allow_reachability_paths_through_another_domain() {
    // Domain A's 0 -> 1 path passes through domain-B compute 2. Domains
    // declare required endpoint pairs, not transit-node isolation. The
    // independent closure proves the detour is necessary for this mask.
    let mask = (1 << 0) | (1 << 3) | (1 << 4) | (1 << 5) | (1 << 6);
    assert!(pairwise_reachability(mask, None)[0][1]);
    assert!(!pairwise_reachability(mask, Some(2))[0][1]);

    let (_directory, graph) = build_case(mask, Scope::TwoDomains);
    let result = NMinus1Resilience.check(&GraphContext { graph: &graph });
    assert!(!result.passed);
    assert_eq!(result.severity, CheckSeverity::Warning);
    let details = result.details.as_ref().unwrap();
    assert_eq!(details["required_domains"], 2);
    assert_eq!(details["failed_count"], 2);
    assert_eq!(details["failed_domain_obligations"], 3);
}

#[test]
fn all_four_compute_two_switch_wirings_match_independent_domain_n_minus_1_oracle() {
    let mut baseline_errors = [0usize; 2];
    let mut failed_removals = [0usize; 2];
    let mut passing_cases = [0usize; 2];
    for (scope_index, scope) in [Scope::Global, Scope::TwoDomains].into_iter().enumerate() {
        let domains = scope.domains();
        for mask in 0..(1 << EDGE_SLOTS.len()) {
            let (_directory, graph) = build_case(mask, scope);
            let result = NMinus1Resilience.check(&GraphContext { graph: &graph });
            let context = format!("scope={scope:?}, mask={mask:08b}");

            let baseline = expected_baseline_failures(mask, &domains);
            if !baseline.is_empty() {
                baseline_errors[scope_index] += 1;
                assert!(!result.passed, "{context}");
                assert_eq!(
                    result.severity,
                    CheckSeverity::Error,
                    "{context}: {result:?}"
                );
                let details = result.details.as_ref().unwrap();
                assert_eq!(details["required_domains"], domains.len(), "{context}");
                assert_eq!(details["baseline_failures"], json!(baseline), "{context}");
                assert!(details.get("failures").is_none(), "{context}");
                continue;
            }

            let expected = expected_switch_failures(mask, &domains);
            if expected.is_empty() {
                passing_cases[scope_index] += 1;
                assert!(result.passed, "{context}: {result:?}");
                let details = result.details.as_ref().unwrap();
                assert_eq!(details["required_domains"], domains.len(), "{context}");
                assert_eq!(details["switches_tested"], SWITCHES, "{context}");
                assert_eq!(
                    details["domain_populations"],
                    json!(domains.iter().map(Vec::len).collect::<Vec<_>>()),
                    "{context}"
                );
            } else {
                failed_removals[scope_index] += 1;
                assert!(!result.passed, "{context}");
                assert_eq!(result.severity, CheckSeverity::Warning, "{context}");
                let details = result.details.as_ref().unwrap();
                assert_eq!(details["required_domains"], domains.len(), "{context}");
                let expected_switches = expected
                    .keys()
                    .map(|(switch, _)| switch)
                    .collect::<BTreeSet<_>>()
                    .len();
                assert_eq!(details["total_switches"], SWITCHES, "{context}");
                assert_eq!(details["failed_count"], expected_switches, "{context}");
                assert_eq!(
                    details["failed_domain_obligations"],
                    expected.len(),
                    "{context}"
                );
                assert_eq!(actual_switch_failures(details), expected, "{context}");
                assert_eq!(details["sample_failures"], details["failures"], "{context}");
            }
        }
    }
    for scope_index in 0..2 {
        assert!(baseline_errors[scope_index] > 0);
        assert!(failed_removals[scope_index] > 0);
        assert!(passing_cases[scope_index] > 0);
        assert_eq!(
            baseline_errors[scope_index]
                + failed_removals[scope_index]
                + passing_cases[scope_index],
            256
        );
    }
}
