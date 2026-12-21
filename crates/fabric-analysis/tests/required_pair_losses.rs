//! RT-ARCH-763: required in-domain compute pairs lost by a single vertex
//! failure, for every vertex at once, checked against a brute-force oracle on
//! seeded random small graphs (parallel cables, several components, global
//! and explicit-domain scopes).
//!
//! The oracle builds its own adjacency list from the authored edges and runs
//! a BFS per failure; it never calls fabric-analysis.

use fabric_analysis::FailureSimulator;
use fabric_graph::{
    EdgeAttrs, EdgeId, EdgeSink, FabricGraph, GraphBuilder, HierarchyKind, HierarchyNodeId,
    HierarchyNodeSpec, NodeType, ReachabilityDomain, ReachabilityScopeContract, TopologyMetadata,
    VertexAttrs, VertexId,
};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use tempfile::TempDir;

const GRAPHS: u64 = 400;

/// One random graph: per-vertex compute flag, authored edges (parallel edges
/// allowed, no self-loops) and the domain of each compute vertex.
struct Case {
    compute: Vec<bool>,
    edges: Vec<(usize, usize)>,
    domain: Vec<Option<usize>>,
    explicit: bool,
}

fn random_case(seed: u64) -> Case {
    let mut rng = StdRng::seed_from_u64(seed);
    let n = rng.gen_range(2..=9);
    let mut compute: Vec<bool> = (0..n).map(|_| rng.gen_bool(0.5)).collect();
    if !compute.contains(&true) {
        compute[rng.gen_range(0..n)] = true;
    }
    let mut edges = Vec::new();
    for _ in 0..rng.gen_range(0..=2 * n) {
        let a = rng.gen_range(0..n);
        let b = rng.gen_range(0..n);
        if a == b {
            continue;
        }
        edges.push((a, b));
        if rng.gen_bool(0.2) {
            edges.push((b, a));
        }
    }
    let computes: Vec<usize> = (0..n).filter(|&v| compute[v]).collect();
    let explicit = rng.gen_bool(0.5);
    let mut domain = vec![None; n];
    if explicit {
        let k = rng.gen_range(1..=3).min(computes.len());
        // Every domain gets at least one member, the rest go anywhere.
        for (position, &vertex) in computes.iter().enumerate() {
            domain[vertex] = Some(if position < k {
                position
            } else {
                rng.gen_range(0..k)
            });
        }
    } else {
        for &vertex in &computes {
            domain[vertex] = Some(0);
        }
    }
    Case {
        compute,
        edges,
        domain,
        explicit,
    }
}

fn path(vertex: usize) -> String {
    format!("v{vertex}")
}

fn build(case: &Case) -> (TempDir, FabricGraph) {
    let dir = TempDir::new().unwrap();
    let hosts = HierarchyNodeId::from_stable_name("hosts");
    let switch = HierarchyNodeId::from_stable_name("switch");
    let mut builder = GraphBuilder::new(
        dir.path(),
        TopologyMetadata {
            name: "required-pair-losses".into(),
            num_vertices: case.compute.len() as u64,
            estimated_edges: case.edges.len() as u64,
        },
    )
    .unwrap();
    let scope = if case.explicit {
        let domains = case.domain.iter().flatten().max().map_or(0, |d| d + 1);
        ReachabilityScopeContract::Domains(
            (0..domains)
                .map(|d| {
                    ReachabilityDomain::new(
                        (0..case.compute.len())
                            .filter(|&v| case.domain[v] == Some(d))
                            .map(|v| VertexId::from_path(&path(v)))
                            .collect(),
                    )
                })
                .collect(),
        )
    } else {
        ReachabilityScopeContract::Global
    };
    builder
        .set_typed_identity(
            vec![
                HierarchyNodeSpec::new(hosts, None, HierarchyKind::Compute, 0, 0, "hosts"),
                HierarchyNodeSpec::new(switch, None, HierarchyKind::Switch, 1, 1, "switch"),
            ],
            scope,
        )
        .unwrap();
    for (vertex, &compute) in case.compute.iter().enumerate() {
        let (node_type, owner) = if compute {
            (NodeType::ComputeNic, hosts)
        } else {
            (NodeType::GenericPort, switch)
        };
        builder
            .add_vertex(
                VertexId::from_path(&path(vertex)),
                VertexAttrs::new(node_type, path(vertex)).with_parent_id(owner),
            )
            .unwrap();
    }
    builder.vertices_complete().unwrap();
    for (serial, &(a, b)) in case.edges.iter().enumerate() {
        let (left, right) = (VertexId::from_path(&path(a)), VertexId::from_path(&path(b)));
        let name = format!("cable-{serial}");
        builder
            .add_edge(
                EdgeId::from_vertices(left, right, serial as u16),
                left,
                right,
                EdgeAttrs::new(&name, 0, 100).with_segment_cable_names(vec![name]),
            )
            .unwrap();
    }
    builder.finish().unwrap();
    let graph = FabricGraph::open(dir.path()).unwrap();
    (dir, graph)
}

/// Component label of every vertex with `removed` deleted (its label is None).
fn components(n: usize, adjacency: &[Vec<usize>], removed: Option<usize>) -> Vec<Option<usize>> {
    let mut label = vec![None; n];
    let mut next = 0;
    for start in 0..n {
        if Some(start) == removed || label[start].is_some() {
            continue;
        }
        label[start] = Some(next);
        let mut queue = vec![start];
        while let Some(u) = queue.pop() {
            for &w in &adjacency[u] {
                if Some(w) != removed && label[w].is_none() {
                    label[w] = Some(next);
                    queue.push(w);
                }
            }
        }
        next += 1;
    }
    label
}

/// Whether `u` reaches a reachability endpoint through its neighbor `x`: a search from `x` that
/// never enters `u` meets a vertex with a domain. A component with no endpoint has nothing to
/// measure against, so there every neighbor counts.
fn is_live(adjacency: &[Vec<usize>], domain: &[Option<usize>], u: usize, x: usize) -> bool {
    let mut seen = vec![false; adjacency.len()];
    let mut component_has_endpoint = false;
    let mut stack = vec![u];
    seen[u] = true;
    while let Some(v) = stack.pop() {
        component_has_endpoint |= domain[v].is_some();
        for &w in &adjacency[v] {
            if !seen[w] {
                seen[w] = true;
                stack.push(w);
            }
        }
    }
    if !component_has_endpoint {
        return true;
    }
    let mut seen = vec![false; adjacency.len()];
    seen[u] = true;
    seen[x] = true;
    let mut stack = vec![x];
    while let Some(v) = stack.pop() {
        if domain[v].is_some() {
            return true;
        }
        for &w in &adjacency[v] {
            if !seen[w] {
                seen[w] = true;
                stack.push(w);
            }
        }
    }
    false
}

/// (lost among survivors, pairs lost with the failed vertex, newly isolated
/// surviving vertices) for every vertex failure, by brute force. A survivor is newly isolated
/// when the failed vertex is the only neighbor through which it reached an endpoint.
fn oracle(case: &Case, graph: &FabricGraph) -> Vec<(u32, u64, u64, u64)> {
    let n = case.compute.len();
    // Runtime indices may differ from authored order; map through paths.
    let index: Vec<usize> = (0..n)
        .map(|v| graph.vertex_by_path(&path(v)).unwrap().index() as usize)
        .collect();
    let mut adjacency = vec![Vec::new(); n];
    for &(a, b) in &case.edges {
        adjacency[index[a]].push(index[b]);
        adjacency[index[b]].push(index[a]);
    }
    let mut domain = vec![None; n];
    for v in 0..n {
        domain[index[v]] = case.domain[v];
    }
    let before = components(n, &adjacency, None);
    (0..n)
        .map(|failed| {
            let after = components(n, &adjacency, Some(failed));
            let mut lost = 0;
            let mut endpoint = 0;
            for a in 0..n {
                for b in a + 1..n {
                    if domain[a].is_none() || domain[a] != domain[b] || before[a] != before[b] {
                        continue;
                    }
                    if a == failed || b == failed {
                        endpoint += 1;
                    } else if after[a] != after[b] {
                        lost += 1;
                    }
                }
            }
            let isolated = (0..n)
                .filter(|&u| {
                    let mut live: Vec<usize> = adjacency[u]
                        .iter()
                        .copied()
                        .filter(|&x| x != u && is_live(&adjacency, &domain, u, x))
                        .collect();
                    live.sort_unstable();
                    live.dedup();
                    u != failed && live == [failed]
                })
                .count() as u64;
            (failed as u32, lost, endpoint, isolated)
        })
        .collect()
}

#[test]
fn one_pass_matches_brute_force_on_small_graphs() {
    for seed in 0..GRAPHS {
        let case = random_case(seed);
        let (_dir, graph) = build(&case);
        let mut expected: Vec<(u32, u64, u64)> = oracle(&case, &graph)
            .into_iter()
            .filter(|&(_, lost, _, _)| lost > 0)
            .map(|(vertex, lost, _, isolated)| (vertex, lost, isolated))
            .collect();
        expected.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.cmp(&a.2)).then(a.0.cmp(&b.0)));
        let expected: Vec<(u32, u64)> =
            expected.into_iter().map(|(v, lost, _)| (v, lost)).collect();
        let actual: Vec<(u32, u64)> = FailureSimulator::new(&graph)
            .unwrap()
            .find_critical_vertices_by_required_pairs(None)
            .unwrap()
            .into_iter()
            .map(|critical| (critical.vertex, critical.lost_required_pairs))
            .collect();
        assert_eq!(actual, expected, "seed {seed}");
    }
}

#[test]
fn one_pass_reports_endpoint_and_isolation_counts() {
    for seed in 0..GRAPHS {
        let case = random_case(seed);
        let (_dir, graph) = build(&case);
        let scope = graph.reachability_scope().unwrap();
        let losses = fabric_analysis::required_pair_losses(&graph, &scope);
        for (vertex, lost, endpoint, isolated) in oracle(&case, &graph) {
            let loss = losses[vertex as usize];
            assert_eq!(
                (
                    loss.lost_required_pairs,
                    loss.endpoint_required_pairs,
                    loss.isolated_vertices
                ),
                (lost, endpoint, isolated),
                "seed {seed} vertex {vertex}"
            );
        }
    }
}
