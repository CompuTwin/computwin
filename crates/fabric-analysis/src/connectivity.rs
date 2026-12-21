//! Connectivity analysis algorithms.
//!
//! Provides algorithms for finding articulation points (single points of failure)
//! and computing k-connectivity. Cable-level cuts and bridges live in
//! [`crate::cable_cuts`].

use fabric_graph::{FabricGraph, FailureSet, ReachabilityScopeView};
use roaring::RoaringBitmap;
use rustc_hash::FxHashMap;
use std::cmp::min;

/// Find articulation points (vertices whose removal disconnects the graph).
///
/// These represent single points of failure in the network. The whole graph
/// is traversed.
///
/// Uses an iterative (non-recursive) Tarjan's algorithm to avoid stack
/// overflow on large graphs (110K+ vertices). Correctly handles multigraphs
/// by only skipping the first edge back to the parent (parallel edges are
/// treated as back-edges).
pub fn articulation_points(graph: &FabricGraph) -> Vec<u32> {
    articulation_points_by(graph.num_vertices() as usize, |v| graph.neighbors(v))
}

/// Articulation vertices of an undirected graph with dense vertex IDs and
/// symmetric adjacency lists. Parallel edges are permitted.
pub fn articulation_points_by<'a>(
    num_vertices: usize,
    neighbors_of: impl Fn(u32) -> &'a [u32],
) -> Vec<u32> {
    if num_vertices == 0 {
        return Vec::new();
    }

    // Tarjan's algorithm — iterative with an explicit stack (bug 2 fix).
    let mut visited = vec![false; num_vertices];
    let mut disc = vec![0u32; num_vertices];
    let mut low = vec![0u32; num_vertices];
    let mut parent = vec![None::<u32>; num_vertices];
    let mut children_count = vec![0u32; num_vertices];
    let mut ap = RoaringBitmap::new();
    let mut time = 0u32;

    // Stack frame: (vertex, neighbor_index, parent_edge_skipped)
    // `parent_edge_skipped` tracks whether we have already skipped the
    // single tree-edge back to the parent so that parallel edges to the
    // parent are correctly treated as back-edges (bug 1 fix).
    let mut stack: Vec<(u32, usize, bool)> = Vec::new();

    for start in 0..num_vertices as u32 {
        if visited[start as usize] {
            continue;
        }

        // Initialize start vertex
        visited[start as usize] = true;
        time += 1;
        disc[start as usize] = time;
        low[start as usize] = time;
        parent[start as usize] = None;

        stack.push((start, 0, false));

        while let Some(frame) = stack.last_mut() {
            let u = frame.0;
            let ni = frame.1;
            let neighbors = neighbors_of(u);

            if ni < neighbors.len() {
                let v = neighbors[ni];
                frame.1 += 1; // advance neighbor index
                let pes = frame.2;

                if !visited[v as usize] {
                    // Tree edge
                    children_count[u as usize] += 1;
                    parent[v as usize] = Some(u);
                    visited[v as usize] = true;
                    time += 1;
                    disc[v as usize] = time;
                    low[v as usize] = time;

                    stack.push((v, 0, false));
                } else if Some(v) == parent[u as usize] && !pes {
                    // First edge back to parent — skip it (tree edge).
                    // Bug 1 fix: only skip once; parallel edges update low.
                    stack.last_mut().unwrap().2 = true;
                } else if v != u {
                    // Back-edge (or second+ parallel edge to parent)
                    low[u as usize] = min(low[u as usize], disc[v as usize]);
                }
            } else {
                // All neighbors of u processed — pop and propagate
                let u = stack.pop().unwrap().0;
                if let Some(pframe) = stack.last() {
                    let p = pframe.0;
                    low[p as usize] = min(low[p as usize], low[u as usize]);

                    // Articulation point conditions:
                    // 1) p is root of DFS tree and has two or more children
                    if parent[p as usize].is_none() && children_count[p as usize] > 1 {
                        ap.insert(p);
                    }
                    // 2) p is not root and low[u] >= disc[p]
                    if parent[p as usize].is_some() && low[u as usize] >= disc[p as usize] {
                        ap.insert(p);
                    }
                }
            }
        }
    }

    ap.iter().collect()
}

/// For every adjacency of the graph, whether the neighbor leads anywhere.
///
/// A neighbor `x` of `u` is *live* when the part of the graph that `x` reaches without passing
/// through `u` holds a reachability endpoint (a member of a persisted domain), or when `u`'s
/// component holds no endpoint at all (there is nothing to measure against, and every neighbor
/// counts). A neighbor that is not live is a dead end of `u`: an export stub, a pin that leads
/// to nothing. A survivor is
/// newly isolated by a failure when it had a live neighbor and no live neighbor is still
/// connected to it. This is stated in terms of endpoints and connectivity only, so it holds at
/// every scale and does not depend on what kind a vertex is (RT-ARCH-799).
pub struct LiveNeighbors {
    offsets: Vec<usize>,
    live: Vec<bool>,
}

impl LiveNeighbors {
    /// The liveness of each neighbor of `v`, in the order of [`FabricGraph::neighbors`].
    pub fn of(&self, v: u32) -> &[bool] {
        &self.live[self.offsets[v as usize]..self.offsets[v as usize + 1]]
    }

    /// Whether `v` has any live neighbor: it was connected to another endpoint.
    pub fn has_live(&self, v: u32) -> bool {
        self.of(v).iter().any(|&live| live)
    }

    /// Build the table with one depth-first search per component, O(V + E log D).
    pub fn build(graph: &FabricGraph, scope: &ReachabilityScopeView<'_>) -> Self {
        let n = graph.num_vertices() as usize;
        let mut offsets = Vec::with_capacity(n + 1);
        offsets.push(0usize);
        for v in 0..n as u32 {
            offsets.push(offsets[v as usize] + graph.neighbors(v).len());
        }
        let mut live = vec![false; offsets[n]];
        let is_endpoint = |v: u32| u64::from(scope.domain_of(v).is_some());

        // Depth-first search: discovery order, parent, last discovery in the subtree and the
        // endpoints of the subtree.
        let mut disc = vec![0u32; n];
        let mut low = vec![0u32; n];
        let mut last = vec![0u32; n];
        let mut parent = vec![u32::MAX; n];
        let mut subtree = vec![0u64; n];
        let mut root_of = vec![u32::MAX; n];
        let mut order = Vec::with_capacity(n);
        let mut time = 0u32;
        let mut stack: Vec<(u32, usize)> = Vec::new();
        for root in 0..n as u32 {
            if disc[root as usize] != 0 {
                continue;
            }
            time += 1;
            disc[root as usize] = time;
            low[root as usize] = time;
            subtree[root as usize] = is_endpoint(root);
            root_of[root as usize] = root;
            order.push(root);
            stack.push((root, 0));
            while let Some(&mut (v, ref mut next)) = stack.last_mut() {
                let neighbors = graph.neighbors(v);
                if let Some(&w) = neighbors.get(*next) {
                    *next += 1;
                    if w == v {
                        continue;
                    }
                    if disc[w as usize] == 0 {
                        time += 1;
                        disc[w as usize] = time;
                        low[w as usize] = time;
                        parent[w as usize] = v;
                        subtree[w as usize] = is_endpoint(w);
                        root_of[w as usize] = root;
                        order.push(w);
                        stack.push((w, 0));
                    } else {
                        low[v as usize] = low[v as usize].min(disc[w as usize]);
                    }
                } else {
                    stack.pop();
                    last[v as usize] = time;
                    let p = parent[v as usize];
                    if p != u32::MAX {
                        low[p as usize] = low[p as usize].min(low[v as usize]);
                        subtree[p as usize] += subtree[v as usize];
                    }
                }
            }
        }

        // Children whose subtree a vertex separates from the rest of its component, in
        // discovery order, and the endpoints they hold.
        let mut separated: Vec<Vec<u32>> = vec![Vec::new(); n];
        let mut separated_endpoints = vec![0u64; n];
        for &v in &order {
            let p = parent[v as usize];
            if p != u32::MAX && low[v as usize] >= disc[p as usize] {
                separated[p as usize].push(v);
                separated_endpoints[p as usize] += subtree[v as usize];
            }
        }
        for u in 0..n as u32 {
            let component_endpoints = subtree[root_of[u as usize] as usize];
            let rest = component_endpoints - is_endpoint(u) - separated_endpoints[u as usize];
            let children = &separated[u as usize];
            for (slot, &x) in graph.neighbors(u).iter().enumerate() {
                if x == u {
                    continue;
                }
                let (dx, du) = (disc[x as usize], disc[u as usize]);
                let endpoints = if dx > du && dx <= last[u as usize] {
                    let at = children.partition_point(|&c| disc[c as usize] <= dx);
                    match at.checked_sub(1).map(|i| children[i]) {
                        Some(c) if dx <= last[c as usize] => subtree[c as usize],
                        _ => rest,
                    }
                } else {
                    rest
                };
                // A component with no endpoint has nothing to measure a dead end against, so
                // there every neighbor counts.
                live[offsets[u as usize] + slot] = endpoints > 0 || component_endpoints == 0;
            }
        }
        Self { offsets, live }
    }
}

/// Loss caused by failing one vertex, under the unrestricted (any-path)
/// metric: two vertices stay connected while some path joins them.
///
/// RT-ARCH-772's valley-free policy counts the same fields with per-source
/// searches instead (see `FailureSimulator`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RequiredPairLoss {
    /// Required in-domain compute pairs connected before the failure whose
    /// endpoints both survive and are no longer connected.
    pub lost_required_pairs: u64,
    /// Required in-domain compute pairs connected before the failure that
    /// have the failed vertex as an endpoint (zero for a non-compute vertex).
    pub endpoint_required_pairs: u64,
    /// Surviving vertices newly isolated: the failed vertex was the only neighbor through
    /// which they reached another reachability endpoint (see [`LiveNeighbors`]).
    pub isolated_vertices: u64,
}

/// Per-domain compute counts of one vertex set, with its two scalar
/// summaries: `q` = sum over domains of count² and `l` = sum over its compute
/// members `m` of `N[K][domain(m)]`, the baseline domain population of the
/// member's component `K`.
#[derive(Default)]
struct DomainCounts {
    counts: FxHashMap<u32, u64>,
    q: u128,
    l: u128,
}

impl DomainCounts {
    /// Merge `other` into `self` (small into large) and return the inner
    /// product of the two count vectors before the merge.
    fn merge(&mut self, mut other: DomainCounts) -> u128 {
        if other.counts.len() > self.counts.len() {
            std::mem::swap(self, &mut other);
        }
        let mut inner = 0u128;
        for (domain, count) in other.counts {
            let slot = self.counts.entry(domain).or_default();
            inner += u128::from(*slot) * u128::from(count);
            *slot += count;
        }
        self.q += other.q + 2 * inner;
        self.l += other.l;
        inner
    }

    fn get(&self, domain: u32) -> u128 {
        self.counts.get(&domain).copied().map_or(0, u128::from)
    }
}

/// DFS frame: the vertex, its next neighbor position, and the accumulators
/// of its separated child subtrees (`sep`) and of every other child subtree
/// (`rest`). `sep.q` holds sum of Q(S_i) plus twice `sep_cross`.
struct LossFrame {
    vertex: u32,
    next: usize,
    sep: DomainCounts,
    /// Sum over i < j of <S_i, S_j> for the separated subtrees.
    sep_cross: u128,
    rest: DomainCounts,
}

/// Required-pair loss of every single-vertex failure, indexed by vertex, in
/// one pass: O(V + E + C log C) for C compute vertices (RT-ARCH-763).
///
/// Removing `v` from its component `K` leaves one piece per DFS child `c`
/// with `low[c] >= disc[v]` (its subtree `S_c` cannot reach above `v`) and
/// one remaining piece. A required pair is lost when its endpoints survive
/// in different pieces. With `M` the surviving per-domain counts of `K`,
/// the lost count is `sum_i <S_i, M - S_i> - sum_{i<j} <S_i, S_j>`, where
/// `<S, M> = L(S) - [v compute] * S[domain(v)]`. Self-loops are skipped;
/// every other edge to a visited vertex updates `low`, which is exact for
/// vertex cuts even with parallel edges.
pub fn required_pair_losses(
    graph: &FabricGraph,
    scope: &ReachabilityScopeView<'_>,
) -> Vec<RequiredPairLoss> {
    let n = graph.num_vertices() as usize;
    let mut losses = vec![RequiredPairLoss::default(); n];
    if n == 0 {
        return losses;
    }

    // (1) Baseline components and their per-domain compute populations.
    let mut component = vec![u32::MAX; n];
    let mut populations: Vec<FxHashMap<u32, u64>> = Vec::new();
    for start in 0..n as u32 {
        if component[start as usize] != u32::MAX {
            continue;
        }
        let id = populations.len() as u32;
        let mut population = FxHashMap::default();
        component[start as usize] = id;
        let mut queue = vec![start];
        while let Some(u) = queue.pop() {
            if let Some(domain) = scope.domain_of(u) {
                *population.entry(domain).or_default() += 1;
            }
            for &w in graph.neighbors(u) {
                if component[w as usize] == u32::MAX {
                    component[w as usize] = id;
                    queue.push(w);
                }
            }
        }
        populations.push(population);
    }
    let population = |v: u32, domain: u32| -> u128 {
        populations[component[v as usize] as usize]
            .get(&domain)
            .copied()
            .map_or(0, u128::from)
    };

    // (2) One iterative Tarjan DFS with domain-count accumulators.
    let mut disc = vec![0u32; n];
    let mut low = vec![0u32; n];
    let mut time = 0u32;
    let mut stack: Vec<LossFrame> = Vec::new();
    for root in 0..n as u32 {
        if disc[root as usize] != 0 {
            continue;
        }
        time += 1;
        disc[root as usize] = time;
        low[root as usize] = time;
        stack.push(LossFrame {
            vertex: root,
            next: 0,
            sep: DomainCounts::default(),
            sep_cross: 0,
            rest: DomainCounts::default(),
        });
        while let Some(frame) = stack.last_mut() {
            let v = frame.vertex;
            let neighbors = graph.neighbors(v);
            if frame.next < neighbors.len() {
                let w = neighbors[frame.next];
                frame.next += 1;
                if w == v {
                    continue;
                }
                if disc[w as usize] == 0 {
                    time += 1;
                    disc[w as usize] = time;
                    low[w as usize] = time;
                    stack.push(LossFrame {
                        vertex: w,
                        next: 0,
                        sep: DomainCounts::default(),
                        sep_cross: 0,
                        rest: DomainCounts::default(),
                    });
                } else {
                    low[v as usize] = low[v as usize].min(disc[w as usize]);
                }
                continue;
            }

            // Every neighbor of v is done: settle v's loss and build T_v.
            let LossFrame {
                sep,
                sep_cross,
                rest,
                ..
            } = stack.pop().expect("frame exists");
            let domain = scope.domain_of(v);
            let own_population = domain.map_or(0, |d| population(v, d));
            let correction = domain.map_or(0, |d| sep.get(d));
            let sep_q_sum = sep.q - 2 * sep_cross;
            let lost = sep.l - correction - sep_q_sum - sep_cross;
            losses[v as usize].lost_required_pairs =
                u64::try_from(lost).expect("lost pairs fit u64");
            losses[v as usize].endpoint_required_pairs =
                u64::try_from(own_population.saturating_sub(1)).expect("pairs fit u64");

            let mut subtree = sep;
            subtree.merge(rest);
            if let Some(d) = domain {
                let own = DomainCounts {
                    counts: FxHashMap::from_iter([(d, 1)]),
                    q: 1,
                    l: own_population,
                };
                subtree.merge(own);
            }

            if let Some(parent) = stack.last_mut() {
                let p = parent.vertex;
                low[p as usize] = low[p as usize].min(low[v as usize]);
                if low[v as usize] >= disc[p as usize] {
                    let inner = parent.sep.merge(subtree);
                    parent.sep_cross += inner;
                } else {
                    parent.rest.merge(subtree);
                }
            }
        }
    }

    // (3) Newly isolated survivors: a vertex whose only live neighbor is the failed vertex.
    let reach = LiveNeighbors::build(graph, scope);
    for u in 0..n as u32 {
        let mut only = None;
        let mut several = false;
        for (&w, &live) in graph.neighbors(u).iter().zip(reach.of(u)) {
            if !live || only == Some(w) {
                continue;
            }
            if only.is_some() {
                several = true;
                break;
            }
            only = Some(w);
        }
        if let (Some(w), false) = (only, several) {
            losses[w as usize].isolated_vertices += 1;
        }
    }
    losses
}

/// Exact minimum internal-vertex cut between two vertices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VertexConnectivity {
    /// A finite minimum number of internal vertices disconnects the pair.
    Finite(u32),
    /// No internal-vertex cut exists. This applies to the same vertex and to
    /// adjacent vertices whose direct edge cannot be removed by this metric.
    Unbounded,
}

/// Failure to compute exact vertex connectivity.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum VertexConnectivityError {
    #[error("vertex index {vertex} is outside graph cardinality {vertex_count}")]
    VertexOutOfBounds { vertex: u32, vertex_count: u64 },
    #[error("graph cardinality {vertex_count} exceeds the u32 vertex-index contract")]
    GraphTooLarge { vertex_count: u64 },
    #[error("vertex-connectivity residual capacity overflow")]
    ResidualCapacityOverflow,
    #[error("vertex-connectivity flow overflow")]
    FlowOverflow,
}

#[derive(Debug, Clone)]
struct ResidualEdge {
    to: usize,
    reverse: usize,
    capacity: u32,
}

fn add_residual_arc(residual: &mut [Vec<ResidualEdge>], from: usize, to: usize, capacity: u32) {
    let forward_reverse = residual[to].len();
    let reverse_reverse = residual[from].len();
    residual[from].push(ResidualEdge {
        to,
        reverse: forward_reverse,
        capacity,
    });
    residual[to].push(ResidualEdge {
        to: from,
        reverse: reverse_reverse,
        capacity: 0,
    });
}

/// Compute exact vertex connectivity between two vertices.
///
/// For a non-adjacent pair, this constructs the standard vertex-split
/// residual network: every internal vertex has capacity one, while source and
/// target have effectively infinite capacity. Integral max-flow then equals
/// the minimum internal-vertex cut by Menger's theorem.
pub fn vertex_connectivity(
    graph: &FabricGraph,
    source: u32,
    target: u32,
) -> Result<VertexConnectivity, VertexConnectivityError> {
    let vertex_count = graph.num_vertices();
    for vertex in [source, target] {
        if u64::from(vertex) >= vertex_count {
            return Err(VertexConnectivityError::VertexOutOfBounds {
                vertex,
                vertex_count,
            });
        }
    }
    if source == target || graph.neighbors(source).contains(&target) {
        return Ok(VertexConnectivity::Unbounded);
    }

    let count_u32 = u32::try_from(vertex_count)
        .map_err(|_| VertexConnectivityError::GraphTooLarge { vertex_count })?;
    let count = usize::try_from(count_u32)
        .map_err(|_| VertexConnectivityError::GraphTooLarge { vertex_count })?;
    let split_count = count
        .checked_mul(2)
        .ok_or(VertexConnectivityError::FlowOverflow)?;
    let finite_flow_bound = count_u32;
    let mut residual = vec![Vec::<ResidualEdge>::new(); split_count];
    let vertex_in = |vertex: usize| vertex * 2;
    let vertex_out = |vertex: usize| vertex * 2 + 1;

    for vertex in 0..count {
        let capacity = if vertex == source as usize || vertex == target as usize {
            finite_flow_bound
        } else {
            1
        };
        add_residual_arc(
            &mut residual,
            vertex_in(vertex),
            vertex_out(vertex),
            capacity,
        );
    }
    for vertex in 0..count {
        for &neighbor in graph.neighbors(vertex as u32) {
            if neighbor as usize == vertex {
                continue;
            }
            add_residual_arc(
                &mut residual,
                vertex_out(vertex),
                vertex_in(neighbor as usize),
                finite_flow_bound,
            );
        }
    }

    let flow_source = vertex_out(source as usize);
    let flow_target = vertex_in(target as usize);
    let mut flow = 0u32;
    let mut parent = vec![None::<(usize, usize)>; split_count];
    let mut visited = vec![false; split_count];
    let mut queue = std::collections::VecDeque::new();

    loop {
        parent.fill(None);
        visited.fill(false);
        queue.clear();
        visited[flow_source] = true;
        queue.push_back(flow_source);

        while let Some(vertex) = queue.pop_front() {
            for (edge_index, edge) in residual[vertex].iter().enumerate() {
                if edge.capacity == 0 || visited[edge.to] {
                    continue;
                }
                visited[edge.to] = true;
                parent[edge.to] = Some((vertex, edge_index));
                if edge.to == flow_target {
                    break;
                }
                queue.push_back(edge.to);
            }
            if visited[flow_target] {
                break;
            }
        }
        if !visited[flow_target] {
            break;
        }

        let mut path_capacity = u32::MAX;
        let mut cursor = flow_target;
        while cursor != flow_source {
            let (previous, edge_index) =
                parent[cursor].expect("visited flow target must have a complete parent chain");
            path_capacity = path_capacity.min(residual[previous][edge_index].capacity);
            cursor = previous;
        }

        cursor = flow_target;
        while cursor != flow_source {
            let (previous, edge_index) =
                parent[cursor].expect("visited flow target must have a complete parent chain");
            let reverse_index = residual[previous][edge_index].reverse;
            residual[previous][edge_index].capacity -= path_capacity;
            residual[cursor][reverse_index].capacity = residual[cursor][reverse_index]
                .capacity
                .checked_add(path_capacity)
                .ok_or(VertexConnectivityError::ResidualCapacityOverflow)?;
            cursor = previous;
        }
        flow = flow
            .checked_add(path_capacity)
            .ok_or(VertexConnectivityError::FlowOverflow)?;
    }

    Ok(VertexConnectivity::Finite(flow))
}

/// Check exactly whether the graph is k-vertex-connected.
///
/// A graph is k-connected if it has more than k vertices and remains
/// connected after removing any set of fewer than k vertices.
///
/// - `k == 0`: always true (vacuously).
/// - `k == 1`: the graph is connected.
/// - `k == 2`: the graph has no articulation points.
/// - `k > 2`: exact local vertex-connectivity flow is checked for every
///   non-adjacent pair. Adjacent pairs have no internal separator.
pub fn is_k_vertex_connected(graph: &FabricGraph, k: u32) -> Result<bool, VertexConnectivityError> {
    let vertex_count = graph.num_vertices();
    if vertex_count == 0 {
        return Ok(k == 0);
    }

    if k == 0 {
        return Ok(true);
    }

    // A k-connected graph must have strictly more than k vertices.
    if u64::from(k) >= vertex_count {
        return Ok(false);
    }

    if k == 1 {
        let reachable = super::reachability::bfs_reachable(graph, 0);
        return Ok(reachable.count() == vertex_count);
    }

    if k == 2 {
        // 2-connected iff no articulation points (and graph is connected)
        let reachable = super::reachability::bfs_reachable(graph, 0);
        if reachable.count() != vertex_count {
            return Ok(false);
        }
        return Ok(articulation_points(graph).is_empty());
    }

    let count = u32::try_from(vertex_count)
        .map_err(|_| VertexConnectivityError::GraphTooLarge { vertex_count })?;
    for source in 0..count {
        for target in (source + 1)..count {
            match vertex_connectivity(graph, source, target)? {
                VertexConnectivity::Finite(value) if value < k => return Ok(false),
                VertexConnectivity::Finite(_) | VertexConnectivity::Unbounded => {}
            }
        }
    }
    Ok(true)
}

/// Find all connected components in the graph.
pub fn connected_components(graph: &FabricGraph, failed: &FailureSet) -> Vec<RoaringBitmap> {
    let num_vertices = graph.num_vertices() as u32;
    let mut visited = RoaringBitmap::new();
    let mut components = Vec::new();

    for v in 0..num_vertices {
        if !visited.contains(v) && !failed.is_vertex_failed(v) {
            let component = super::reachability::bfs_reachable_excluding(graph, v, failed);
            visited |= &component.reachable;
            components.push(component.reachable);
        }
    }

    components
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_graph::{
        EdgeAttrs, EdgeId, EdgeSink, GraphBuilder, HierarchyKind, HierarchyNodeId,
        HierarchyNodeSpec, NodeType, ReachabilityScopeContract, SwitchTierAssignment,
        SwitchTierRole, TopologyMetadata, VertexAttrs, VertexId,
    };
    use tempfile::TempDir;

    /// Build a small graph from named "tier" vertices and named "other"
    /// vertices, wired up by the given named edges.
    ///
    /// Tier vertices are typed `ComputeNic` (tier `Compute`); non-tier
    /// vertices are typed `LeafPort` (tier `Leaf`) under tiered leaf
    /// switches. Membership is per vertex, so `Tier::Compute` holds exactly
    /// the `tier_names` vertices.
    fn build_test_graph(
        tier_names: &[&str],
        other_names: &[&str],
        edges: &[(&str, &str)],
    ) -> (FabricGraph, TempDir) {
        let dir = TempDir::new().expect("create temp dir");
        let total = tier_names.len() + other_names.len();
        let metadata = TopologyMetadata {
            name: "connectivity-test".into(),
            num_vertices: total as u64,
            estimated_edges: edges.len() as u64,
        };

        let mut builder = GraphBuilder::new(dir.path(), metadata).expect("create builder");

        let hierarchy = tier_names
            .iter()
            .map(|name| (*name, HierarchyKind::Compute))
            .chain(
                other_names
                    .iter()
                    .map(|name| (*name, HierarchyKind::Switch)),
            )
            .enumerate()
            .map(|(index, (name, kind))| {
                let order = u32::try_from(index).expect("test hierarchy fits u32");
                // LeafPort vertices need a tiered leaf owner (RT-ARCH-763).
                let tier = (kind == HierarchyKind::Switch).then(|| SwitchTierAssignment {
                    ordinal: 0,
                    role: SwitchTierRole::Leaf,
                    name: "leaf".into(),
                });
                HierarchyNodeSpec::new(
                    HierarchyNodeId::from_stable_name(&format!("test-device::{name}")),
                    None,
                    kind,
                    order,
                    order,
                    name,
                )
                .with_switch_tier(tier)
            })
            .collect();
        builder
            .set_typed_identity(hierarchy, ReachabilityScopeContract::Global)
            .expect("set exact typed identity");

        for &name in tier_names {
            let parent = HierarchyNodeId::from_stable_name(&format!("test-device::{name}"));
            builder
                .add_vertex(
                    VertexId::from_path(name),
                    VertexAttrs::new(NodeType::ComputeNic, name).with_parent_id(parent),
                )
                .expect("add tier vertex");
        }
        for &name in other_names {
            let parent = HierarchyNodeId::from_stable_name(&format!("test-device::{name}"));
            builder
                .add_vertex(
                    VertexId::from_path(name),
                    VertexAttrs::new(NodeType::LeafPort, name).with_parent_id(parent),
                )
                .expect("add non-tier vertex");
        }
        builder.vertices_complete().expect("vertices complete");

        for (i, &(a, b)) in edges.iter().enumerate() {
            let edge_id = EdgeId::from_path(a, b, i as u16);
            builder
                .add_edge(
                    edge_id,
                    VertexId::from_path(a),
                    VertexId::from_path(b),
                    EdgeAttrs::new(format!("test-cable-{i}"), 0, 100),
                )
                .expect("add edge");
        }
        builder.finish().expect("finish builder");

        let graph = FabricGraph::open(dir.path()).expect("open graph");
        (graph, dir)
    }

    /// Vertices whose failure loses a required pair between two survivors
    /// (every compute vertex shares the one global domain).
    fn separating(graph: &FabricGraph) -> Vec<u32> {
        let scope = graph.reachability_scope().expect("typed scope");
        required_pair_losses(graph, &scope)
            .iter()
            .enumerate()
            .filter(|(_, loss)| loss.lost_required_pairs > 0)
            .map(|(vertex, _)| vertex as u32)
            .collect()
    }

    #[test]
    fn separating_tier_path_middle_vertex_qualifies() {
        // a -- b -- c, with a and c in the tier and b not. Removing b
        // separates the two tier vertices, so b must qualify.
        let (graph, _dir) = build_test_graph(&["a", "c"], &["b"], &[("a", "b"), ("b", "c")]);

        let b_idx = graph.vertex_by_path("b").unwrap().index();
        assert_eq!(separating(&graph), vec![b_idx], "b must separate a and c");
    }

    #[test]
    fn separating_tier_star_hub_with_bypass_does_not_qualify() {
        // Hub h with pendant non-tier stubs s1, s2, plus tier vertices t1,
        // t2 connected to h AND directly to each other (triangle
        // t1-h, t2-h, t1-t2). Removing h still leaves t1 and t2 connected
        // via the t1-t2 edge, so h must NOT be reported here — even though
        // it IS still a whole-graph articulation point (it strands s1/s2).
        let (graph, _dir) = build_test_graph(
            &["t1", "t2"],
            &["h", "s1", "s2"],
            &[
                ("h", "s1"),
                ("h", "s2"),
                ("h", "t1"),
                ("h", "t2"),
                ("t1", "t2"),
            ],
        );

        let seps = separating(&graph);
        assert!(
            seps.is_empty(),
            "hub must not qualify when tier vertices stay connected via bypass: {seps:?}"
        );

        // Sanity check: h is still a whole-graph articulation point.
        let h_idx = graph.vertex_by_path("h").unwrap().index();
        let whole_graph_aps = articulation_points(&graph);
        assert!(
            whole_graph_aps.contains(&h_idx),
            "sanity check: h should still be a whole-graph AP (it strands s1/s2)"
        );
    }

    #[test]
    fn separating_tier_star_hub_without_bypass_qualifies() {
        // Same star, but without the t1-t2 edge: removing h now genuinely
        // separates t1 from t2, so h must qualify.
        let (graph, _dir) = build_test_graph(
            &["t1", "t2"],
            &["h", "s1", "s2"],
            &[("h", "s1"), ("h", "s2"), ("h", "t1"), ("h", "t2")],
        );

        let h_idx = graph.vertex_by_path("h").unwrap().index();
        assert_eq!(
            separating(&graph),
            vec![h_idx],
            "h must separate t1 from t2 without the bypass edge"
        );
    }

    #[test]
    fn vertex_connectivity_counts_more_than_two_disjoint_internal_routes() {
        // K(2, 3) between s/t and a/b/c has three internally
        // vertex-disjoint s-t paths and no direct s-t edge.
        let (graph, _dir) = build_test_graph(
            &["s", "t"],
            &["a", "b", "c"],
            &[
                ("s", "a"),
                ("a", "t"),
                ("s", "b"),
                ("b", "t"),
                ("s", "c"),
                ("c", "t"),
            ],
        );
        let source = graph.vertex_by_path("s").unwrap().index();
        let target = graph.vertex_by_path("t").unwrap().index();

        assert_eq!(
            vertex_connectivity(&graph, source, target).unwrap(),
            VertexConnectivity::Finite(3)
        );
    }

    #[test]
    fn adjacent_vertices_have_no_internal_vertex_separator() {
        let (graph, _dir) = build_test_graph(&["s", "t"], &[], &[("s", "t")]);
        let source = graph.vertex_by_path("s").unwrap().index();
        let target = graph.vertex_by_path("t").unwrap().index();

        assert_eq!(
            vertex_connectivity(&graph, source, target).unwrap(),
            VertexConnectivity::Unbounded,
            "a direct edge cannot be cut by removing only internal vertices"
        );
    }

    #[test]
    fn vertex_connectivity_reports_exact_finite_zero_one_and_two() {
        let (disconnected, _dir) = build_test_graph(&["s", "t"], &[], &[]);
        let source = disconnected.vertex_by_path("s").unwrap().index();
        let target = disconnected.vertex_by_path("t").unwrap().index();
        assert_eq!(
            vertex_connectivity(&disconnected, source, target).unwrap(),
            VertexConnectivity::Finite(0)
        );

        let (single, _dir) = build_test_graph(&["s", "t"], &["a"], &[("s", "a"), ("a", "t")]);
        let source = single.vertex_by_path("s").unwrap().index();
        let target = single.vertex_by_path("t").unwrap().index();
        assert_eq!(
            vertex_connectivity(&single, source, target).unwrap(),
            VertexConnectivity::Finite(1)
        );

        let (double, _dir) = build_test_graph(
            &["s", "t"],
            &["a", "b"],
            &[("s", "a"), ("a", "t"), ("s", "b"), ("b", "t")],
        );
        let source = double.vertex_by_path("s").unwrap().index();
        let target = double.vertex_by_path("t").unwrap().index();
        assert_eq!(
            vertex_connectivity(&double, source, target).unwrap(),
            VertexConnectivity::Finite(2)
        );
    }

    #[test]
    fn vertex_connectivity_rejects_unknown_vertex_indices() {
        let (graph, _dir) = build_test_graph(&["s"], &[], &[]);
        assert_eq!(
            vertex_connectivity(&graph, 0, 1),
            Err(VertexConnectivityError::VertexOutOfBounds {
                vertex: 1,
                vertex_count: 1,
            })
        );
    }

    #[test]
    fn complete_four_vertex_graph_is_three_vertex_connected() {
        let (graph, _dir) = build_test_graph(
            &["a", "b", "c", "d"],
            &[],
            &[
                ("a", "b"),
                ("a", "c"),
                ("a", "d"),
                ("b", "c"),
                ("b", "d"),
                ("c", "d"),
            ],
        );

        assert!(is_k_vertex_connected(&graph, 3).unwrap());
    }
}
