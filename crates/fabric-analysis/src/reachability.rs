//! Reachability analysis algorithms.
//!
//! Provides BFS-based reachability computation with support for
//! failure sets and efficient bitmap representations.

use crate::pivot_rows::{next_candidates, tighten, PivotRows, PivotStats};
use fabric_graph::{FabricGraph, FailureSet};
use roaring::RoaringBitmap;

/// Result of a reachability analysis.
#[derive(Debug, Clone)]
pub struct ReachabilityResult {
    /// Set of reachable vertex indices
    pub reachable: RoaringBitmap,
    /// Source vertex index
    pub source: u32,
    /// Number of hops to each vertex (indexed by vertex)
    pub distances: Option<Vec<u32>>,
}

impl ReachabilityResult {
    /// Number of reachable vertices.
    pub fn count(&self) -> u64 {
        self.reachable.len()
    }

    /// Check if a vertex is reachable.
    pub fn is_reachable(&self, v: u32) -> bool {
        self.reachable.contains(v)
    }

    /// Get distance to a vertex (if distances were computed).
    pub fn distance_to(&self, v: u32) -> Option<u32> {
        self.distances.as_ref().and_then(|d| {
            if self.is_reachable(v) {
                Some(d[v as usize])
            } else {
                None
            }
        })
    }

    /// Get all vertices at a given distance.
    pub fn vertices_at_distance(&self, dist: u32) -> impl Iterator<Item = u32> + '_ {
        self.distances
            .as_ref()
            .into_iter()
            .flat_map(move |distances| {
                self.reachable
                    .iter()
                    .filter(move |&v| distances[v as usize] == dist)
            })
    }
}

/// Compute all vertices reachable from a source via BFS.
pub fn bfs_reachable(graph: &FabricGraph, source: u32) -> ReachabilityResult {
    bfs_reachable_excluding(graph, source, &FailureSet::new())
}

/// Compute reachable vertices, excluding failed vertices/edges.
pub fn bfs_reachable_excluding(
    graph: &FabricGraph,
    source: u32,
    failed: &FailureSet,
) -> ReachabilityResult {
    let mut visited = RoaringBitmap::new();
    let mut frontier = vec![source];

    if failed.is_vertex_failed(source) {
        return ReachabilityResult {
            reachable: visited,
            source,
            distances: None,
        };
    }

    visited.insert(source);

    while !frontier.is_empty() {
        let mut next_frontier = Vec::new();

        for &v in &frontier {
            for (neighbor, edge_idx) in graph.neighbors_with_edges(v) {
                if !visited.contains(neighbor)
                    && !failed.is_vertex_failed(neighbor)
                    && !failed.is_edge_failed(edge_idx)
                {
                    visited.insert(neighbor);
                    next_frontier.push(neighbor);
                }
            }
        }

        frontier = next_frontier;
    }

    ReachabilityResult {
        reachable: visited,
        source,
        distances: None,
    }
}

/// Compute reachable vertices with distances.
pub fn bfs_reachable_with_distances(
    graph: &FabricGraph,
    source: u32,
    failed: &FailureSet,
) -> ReachabilityResult {
    let num_vertices = graph.num_vertices() as usize;
    let mut visited = RoaringBitmap::new();
    let mut distances = vec![u32::MAX; num_vertices];
    let mut frontier = vec![source];

    if failed.is_vertex_failed(source) {
        return ReachabilityResult {
            reachable: visited,
            source,
            distances: Some(distances),
        };
    }

    visited.insert(source);
    distances[source as usize] = 0;
    let mut current_distance = 0u32;

    while !frontier.is_empty() {
        current_distance += 1;
        let mut next_frontier = Vec::new();

        for &v in &frontier {
            for (neighbor, edge_idx) in graph.neighbors_with_edges(v) {
                if !visited.contains(neighbor)
                    && !failed.is_vertex_failed(neighbor)
                    && !failed.is_edge_failed(edge_idx)
                {
                    visited.insert(neighbor);
                    distances[neighbor as usize] = current_distance;
                    next_frontier.push(neighbor);
                }
            }
        }

        frontier = next_frontier;
    }

    ReachabilityResult {
        reachable: visited,
        source,
        distances: Some(distances),
    }
}

/// Exact result of checking the diameter of a designated terminal set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExactTerminalPathBound {
    /// The terminal set was empty.
    Empty,
    /// A supplied terminal is not a valid vertex index in `graph`.
    InvalidTerminal { terminal: u32 },
    /// Every terminal pair is within the bound and `diameter` is exact.
    Within {
        diameter: u32,
        endpoints: (u32, u32),
    },
    /// The exact diameter was not needed: sound lower and upper bounds prove
    /// every terminal pair satisfies the requested bound.
    WithinBound {
        observed_lower_bound: u32,
        certified_upper_bound: u32,
        endpoints: (u32, u32),
    },
    /// An exact terminal-pair distance exceeds the bound. Other pairs need not
    /// have been measured because this witness proves the constraint false.
    Exceeded {
        distance: u32,
        endpoints: (u32, u32),
    },
    /// At least one terminal pair is disconnected.
    Unreachable { endpoints: (u32, u32) },
}

/// Undirected adjacency that terminal path bounds can read: a persisted graph, or any in-memory
/// structure that lists the same neighbours.
pub trait TerminalGraph {
    /// Number of vertices; terminal indexes must be below it.
    fn vertex_count(&self) -> u64;
    /// Call `visit` once per incident edge with the neighbouring vertex.
    fn for_each_neighbor(&self, vertex: u32, visit: &mut dyn FnMut(u32));
    /// Call `visit` once per incident edge with the neighbouring vertex and the edge's weight
    /// (RT-ARCH-818). The default weighs every edge 1, so a graph that states no weights is the
    /// hop graph and the weighted bound of [`crate::weighted_paths`] equals the hop bound.
    fn for_each_weighted_neighbor(&self, vertex: u32, visit: &mut dyn FnMut(u32, u64)) {
        self.for_each_neighbor(vertex, &mut |neighbor| visit(neighbor, 1));
    }
    /// Like [`Self::for_each_weighted_neighbor`], with the edge's tie key (RT-ARCH-1007): among
    /// shortest paths of equal weight and hops, the path whose key sequence from the source end is
    /// least wins, the first differing edge deciding. The key is a rank in the caller's total
    /// order of edges (the engine ranks the instance path of the edge under the natural path
    /// order). The default gives every edge key 0, so equal sequences keep the first path
    /// discovered, as before.
    fn for_each_keyed_neighbor(&self, vertex: u32, visit: &mut dyn FnMut(u32, u64, u32)) {
        self.for_each_weighted_neighbor(vertex, &mut |neighbor, weight| visit(neighbor, weight, 0));
    }
    /// Like [`Self::for_each_weighted_neighbor`], with whether the edge's weight is unstated
    /// (RT-ARCH-818, the path spread's unknown rule). The default marks no edge.
    fn for_each_marked_neighbor(&self, vertex: u32, visit: &mut dyn FnMut(u32, u64, bool)) {
        self.for_each_weighted_neighbor(vertex, &mut |neighbor, weight| {
            visit(neighbor, weight, false)
        });
    }
}

impl TerminalGraph for FabricGraph {
    fn vertex_count(&self) -> u64 {
        self.num_vertices()
    }

    fn for_each_neighbor(&self, vertex: u32, visit: &mut dyn FnMut(u32)) {
        for (neighbor, _edge) in self.neighbors_with_edges(vertex) {
            visit(neighbor);
        }
    }
}

/// Hop distance from `source` to every vertex, `u32::MAX` where unreachable.
fn hop_distances<G: TerminalGraph + ?Sized>(graph: &G, source: u32) -> Vec<u32> {
    let mut distances = vec![u32::MAX; graph.vertex_count() as usize];
    let mut frontier = vec![source];
    distances[source as usize] = 0;
    let mut current_distance = 0u32;
    while !frontier.is_empty() {
        current_distance += 1;
        let mut next_frontier = Vec::new();
        for &v in &frontier {
            graph.for_each_neighbor(v, &mut |neighbor| {
                if distances[neighbor as usize] == u32::MAX {
                    distances[neighbor as usize] = current_distance;
                    next_frontier.push(neighbor);
                }
            });
        }
        frontier = next_frontier;
    }
    distances
}

fn shortest_path_midpoint<G: TerminalGraph + ?Sized>(
    graph: &G,
    distances_from_start: &[u32],
    end: u32,
    path_length: u32,
) -> Option<u32> {
    let target_distance = path_length / 2;
    let mut current = end;
    let mut current_distance = path_length;

    while current_distance > target_distance {
        let mut best: Option<u32> = None;
        graph.for_each_neighbor(current, &mut |neighbor| {
            if distances_from_start[neighbor as usize] == current_distance - 1
                && best.is_none_or(|b| neighbor < b)
            {
                best = Some(neighbor);
            }
        });
        current = best?;
        current_distance -= 1;
    }
    Some(current)
}

fn two_largest_distances(distances: &[u32]) -> (u32, u32) {
    let mut largest = 0;
    let mut second_largest = 0;
    for &distance in distances {
        if distance >= largest {
            second_largest = largest;
            largest = distance;
        } else if distance > second_largest {
            second_largest = distance;
        }
    }
    (largest, second_largest)
}

/// Check an exact shortest-path bound over every pair in `terminals`.
///
/// This uses terminal-eccentricity bounds rather than sampling or naively
/// running BFS from every terminal. A BFS from pivot `p` gives exact
/// `ecc(p)` and, by triangle inequality, `ecc(t) <= d(t, p) + ecc(p)` for
/// every terminal `t`. The largest observed eccentricity is a diameter lower
/// bound; the largest remaining per-terminal upper bound is a diameter upper
/// bound. An exact over-bound pair may short-circuit immediately. A sound upper
/// bound at or below `max_hops` may also return early as
/// [`ExactTerminalPathBound::WithinBound`].
///
/// The pivot searches are computed ahead in parallel on the ambient rayon pool and applied in the
/// serial rule's order (RT-ARCH-829), so the result is exactly the serial one; in a pool of one
/// thread the work is the serial loop's.
pub fn exact_terminal_path_bound<G: TerminalGraph + Sync + ?Sized>(
    graph: &G,
    terminals: &[u32],
    max_hops: u32,
) -> ExactTerminalPathBound {
    exact_terminal_path_bound_with_stats(graph, terminals, max_hops).0
}

/// What one hop search from a pivot reads: everything the loop uses, nothing else.
struct HopRow {
    /// Distance to every terminal, in terminal order, up to the first unreachable one.
    to_terminals: Vec<u32>,
    /// The first terminal (in terminal order) the pivot cannot reach.
    unreachable: Option<u32>,
    eccentricity: u32,
    farthest: u32,
    /// A midpoint of the shortest path to `farthest` (when every terminal is reachable).
    midpoint: Option<u32>,
}

fn hop_row<G: TerminalGraph + ?Sized>(graph: &G, terminals: &[u32], pivot: u32) -> HopRow {
    let distances = hop_distances(graph, pivot);
    let mut to_terminals = Vec::with_capacity(terminals.len());
    let mut eccentricity = 0;
    let mut farthest = pivot;
    for &terminal in terminals {
        let distance = distances[terminal as usize];
        if distance == u32::MAX {
            return HopRow {
                to_terminals,
                unreachable: Some(terminal),
                eccentricity,
                farthest,
                midpoint: None,
            };
        }
        if distance > eccentricity {
            eccentricity = distance;
            farthest = terminal;
        }
        to_terminals.push(distance);
    }
    let midpoint = shortest_path_midpoint(graph, &distances, farthest, eccentricity);
    HopRow {
        to_terminals,
        unreachable: None,
        eccentricity,
        farthest,
        midpoint,
    }
}

/// [`exact_terminal_path_bound`] and what the pivot loop did.
pub fn exact_terminal_path_bound_with_stats<G: TerminalGraph + Sync + ?Sized>(
    graph: &G,
    terminals: &[u32],
    max_hops: u32,
) -> (ExactTerminalPathBound, PivotStats) {
    let mut rows = PivotRows::<HopRow>::new();
    let outcome = hop_loop(graph, terminals, max_hops, &mut rows);
    (outcome, rows.stats())
}

fn hop_loop<G: TerminalGraph + Sync + ?Sized>(
    graph: &G,
    terminals: &[u32],
    max_hops: u32,
    rows: &mut PivotRows<HopRow>,
) -> ExactTerminalPathBound {
    let Some(&first) = terminals.first() else {
        return ExactTerminalPathBound::Empty;
    };
    if let Some(&terminal) = terminals
        .iter()
        .find(|&&terminal| terminal as u64 >= graph.vertex_count())
    {
        return ExactTerminalPathBound::InvalidTerminal { terminal };
    }
    let mut eccentricity_upper_bounds = vec![u32::MAX; terminals.len()];
    let mut pivot_index = 0;
    let mut diameter_lower_bound = 0;
    let mut diameter_global_upper_bound = u32::MAX;
    let mut diameter_endpoints = (first, first);
    let mut measured_midpoints = RoaringBitmap::new();

    loop {
        let pivot = terminals[pivot_index];
        rows.pivot(
            pivot,
            |skip, want| next_candidates(&eccentricity_upper_bounds, terminals, want, skip),
            &|vertex| hop_row(graph, terminals, vertex),
        );
        let row = rows
            .cached(pivot)
            .expect("the pivot's row was just computed");
        if let Some(terminal) = row.unreachable {
            return ExactTerminalPathBound::Unreachable {
                endpoints: (pivot, terminal),
            };
        }
        let (eccentricity, farthest) = (row.eccentricity, row.farthest);
        if eccentricity > max_hops {
            return ExactTerminalPathBound::Exceeded {
                distance: eccentricity,
                endpoints: (pivot, farthest),
            };
        }
        if eccentricity > diameter_lower_bound {
            diameter_lower_bound = eccentricity;
            diameter_endpoints = (pivot, farthest);
        }

        let (mut terminal_upper_bound, mut next_pivot_index) = tighten(
            &mut eccentricity_upper_bounds,
            &row.to_terminals,
            eccentricity,
            u32::saturating_add,
        );

        let certified_upper_bound = terminal_upper_bound.min(diameter_global_upper_bound);
        if certified_upper_bound <= diameter_lower_bound {
            return ExactTerminalPathBound::Within {
                diameter: diameter_lower_bound,
                endpoints: diameter_endpoints,
            };
        }
        if certified_upper_bound <= max_hops {
            return ExactTerminalPathBound::WithinBound {
                observed_lower_bound: diameter_lower_bound,
                certified_upper_bound,
                endpoints: diameter_endpoints,
            };
        }

        // A midpoint of the observed pivot/farthest geodesic often sits at a
        // physical fabric center. For any center `c`, triangle inequality
        // gives a global terminal-diameter certificate equal to the sum of
        // the two largest terminal entries from `c`.
        let midpoint = row
            .midpoint
            .expect("a reachable farthest terminal has a shortest-path midpoint");
        if measured_midpoints.insert(midpoint) {
            let owned;
            let midpoint_distances: &[u32] = if midpoint == pivot {
                &row.to_terminals
            } else if let Some(cached) = rows.cached(midpoint) {
                if let Some(terminal) = cached.unreachable {
                    return ExactTerminalPathBound::Unreachable {
                        endpoints: (pivot, terminal),
                    };
                }
                rows.note_midpoint(true);
                &cached.to_terminals
            } else {
                rows.note_midpoint(false);
                let distances = hop_distances(graph, midpoint);
                let mut terminal_distances = Vec::with_capacity(terminals.len());
                for &terminal in terminals {
                    let distance = distances[terminal as usize];
                    if distance == u32::MAX {
                        return ExactTerminalPathBound::Unreachable {
                            endpoints: (pivot, terminal),
                        };
                    };
                    terminal_distances.push(distance);
                }
                owned = terminal_distances;
                &owned
            };
            let (midpoint_radius, second_largest) = two_largest_distances(midpoint_distances);
            diameter_global_upper_bound =
                diameter_global_upper_bound.min(midpoint_radius.saturating_add(second_largest));
            (terminal_upper_bound, next_pivot_index) = tighten(
                &mut eccentricity_upper_bounds,
                midpoint_distances,
                midpoint_radius,
                u32::saturating_add,
            );
        }

        let certified_upper_bound = terminal_upper_bound.min(diameter_global_upper_bound);
        if certified_upper_bound <= diameter_lower_bound {
            return ExactTerminalPathBound::Within {
                diameter: diameter_lower_bound,
                endpoints: diameter_endpoints,
            };
        }
        if certified_upper_bound <= max_hops {
            return ExactTerminalPathBound::WithinBound {
                observed_lower_bound: diameter_lower_bound,
                certified_upper_bound,
                endpoints: diameter_endpoints,
            };
        }

        pivot_index = next_pivot_index;
    }
}

/// Compute reachability from a set of source vertices.
pub fn bfs_reachable_from_set(
    graph: &FabricGraph,
    sources: &RoaringBitmap,
    failed: &FailureSet,
) -> RoaringBitmap {
    let mut visited = RoaringBitmap::new();
    let mut frontier: Vec<u32> = sources
        .iter()
        .filter(|&v| !failed.is_vertex_failed(v))
        .collect();

    for &v in &frontier {
        visited.insert(v);
    }

    while !frontier.is_empty() {
        let mut next_frontier = Vec::new();

        for &v in &frontier {
            for (neighbor, edge_idx) in graph.neighbors_with_edges(v) {
                if !visited.contains(neighbor)
                    && !failed.is_vertex_failed(neighbor)
                    && !failed.is_edge_failed(edge_idx)
                {
                    visited.insert(neighbor);
                    next_frontier.push(neighbor);
                }
            }
        }

        frontier = next_frontier;
    }

    visited
}

/// Check if two vertices can reach each other.
pub fn are_connected(graph: &FabricGraph, a: u32, b: u32, failed: &FailureSet) -> bool {
    // Bidirectional BFS for efficiency
    if a == b {
        return !failed.is_vertex_failed(a);
    }

    if failed.is_vertex_failed(a) || failed.is_vertex_failed(b) {
        return false;
    }

    let mut visited_a = RoaringBitmap::new();
    let mut visited_b = RoaringBitmap::new();
    let mut frontier_a = vec![a];
    let mut frontier_b = vec![b];

    visited_a.insert(a);
    visited_b.insert(b);

    while !frontier_a.is_empty() && !frontier_b.is_empty() {
        // Expand the smaller frontier
        let (frontier, visited, other_visited) = if frontier_a.len() <= frontier_b.len() {
            (&mut frontier_a, &mut visited_a, &visited_b)
        } else {
            (&mut frontier_b, &mut visited_b, &visited_a)
        };

        let mut next_frontier = Vec::new();

        for &v in frontier.iter() {
            for (neighbor, edge_idx) in graph.neighbors_with_edges(v) {
                if failed.is_vertex_failed(neighbor) || failed.is_edge_failed(edge_idx) {
                    continue;
                }
                if other_visited.contains(neighbor) {
                    return true;
                }
                if !visited.contains(neighbor) {
                    visited.insert(neighbor);
                    next_frontier.push(neighbor);
                }
            }
        }

        *frontier = next_frontier;
    }

    false
}

/// Compute the shortest path length between two vertices.
pub fn shortest_path_length(
    graph: &FabricGraph,
    source: u32,
    target: u32,
    failed: &FailureSet,
) -> Option<u32> {
    if source == target {
        return if failed.is_vertex_failed(source) {
            None
        } else {
            Some(0)
        };
    }

    if failed.is_vertex_failed(source) || failed.is_vertex_failed(target) {
        return None;
    }

    let mut visited = RoaringBitmap::new();
    let mut frontier = vec![source];
    visited.insert(source);
    let mut distance = 0u32;

    while !frontier.is_empty() {
        distance += 1;
        let mut next_frontier = Vec::new();

        for &v in &frontier {
            for (neighbor, edge_idx) in graph.neighbors_with_edges(v) {
                if failed.is_vertex_failed(neighbor) || failed.is_edge_failed(edge_idx) {
                    continue;
                }
                if neighbor == target {
                    return Some(distance);
                }
                if !visited.contains(neighbor) {
                    visited.insert(neighbor);
                    next_frontier.push(neighbor);
                }
            }
        }

        frontier = next_frontier;
    }

    None
}

/// The serial loop, one search per pivot: the oracle of the parallel one (RT-ARCH-829).
#[cfg(test)]
pub(crate) mod serial_reference {
    use super::*;

    pub(crate) fn exact_terminal_path_bound_serial<G: TerminalGraph + ?Sized>(
        graph: &G,
        terminals: &[u32],
        max_hops: u32,
    ) -> ExactTerminalPathBound {
        let Some(&first) = terminals.first() else {
            return ExactTerminalPathBound::Empty;
        };
        if let Some(&terminal) = terminals
            .iter()
            .find(|&&terminal| terminal as u64 >= graph.vertex_count())
        {
            return ExactTerminalPathBound::InvalidTerminal { terminal };
        }
        let mut eccentricity_upper_bounds = vec![u32::MAX; terminals.len()];
        let mut pivot_index = 0;
        let mut diameter_lower_bound = 0;
        let mut diameter_global_upper_bound = u32::MAX;
        let mut diameter_endpoints = (first, first);
        let mut measured_midpoints = RoaringBitmap::new();

        loop {
            let pivot = terminals[pivot_index];
            let distances = hop_distances(graph, pivot);
            let mut terminal_distances = Vec::with_capacity(terminals.len());
            let mut eccentricity = 0;
            let mut farthest = pivot;

            for &terminal in terminals {
                let distance = distances[terminal as usize];
                if distance == u32::MAX {
                    return ExactTerminalPathBound::Unreachable {
                        endpoints: (pivot, terminal),
                    };
                };
                if distance > eccentricity {
                    eccentricity = distance;
                    farthest = terminal;
                }
                terminal_distances.push(distance);
            }

            if eccentricity > max_hops {
                return ExactTerminalPathBound::Exceeded {
                    distance: eccentricity,
                    endpoints: (pivot, farthest),
                };
            }
            if eccentricity > diameter_lower_bound {
                diameter_lower_bound = eccentricity;
                diameter_endpoints = (pivot, farthest);
            }

            for (upper_bound, distance) in eccentricity_upper_bounds
                .iter_mut()
                .zip(&terminal_distances)
            {
                *upper_bound = (*upper_bound).min(distance.saturating_add(eccentricity));
            }
            let terminal_upper_bound = *eccentricity_upper_bounds
                .iter()
                .max()
                .expect("non-empty terminal set");

            let certified_upper_bound = terminal_upper_bound.min(diameter_global_upper_bound);
            if certified_upper_bound <= diameter_lower_bound {
                return ExactTerminalPathBound::Within {
                    diameter: diameter_lower_bound,
                    endpoints: diameter_endpoints,
                };
            }
            if certified_upper_bound <= max_hops {
                return ExactTerminalPathBound::WithinBound {
                    observed_lower_bound: diameter_lower_bound,
                    certified_upper_bound,
                    endpoints: diameter_endpoints,
                };
            }

            // A midpoint of the observed pivot/farthest geodesic often sits at a
            // physical fabric center. For any center `c`, triangle inequality
            // gives a global terminal-diameter certificate equal to the sum of
            // the two largest terminal entries from `c`.
            let midpoint = shortest_path_midpoint(graph, &distances, farthest, eccentricity)
                .expect("a reachable farthest terminal has a shortest-path midpoint");
            if measured_midpoints.insert(midpoint) {
                let midpoint_distances = if midpoint == pivot {
                    terminal_distances.clone()
                } else {
                    let distances = hop_distances(graph, midpoint);
                    let mut terminal_distances = Vec::with_capacity(terminals.len());
                    for &terminal in terminals {
                        let distance = distances[terminal as usize];
                        if distance == u32::MAX {
                            return ExactTerminalPathBound::Unreachable {
                                endpoints: (pivot, terminal),
                            };
                        };
                        terminal_distances.push(distance);
                    }
                    terminal_distances
                };
                let (midpoint_radius, second_largest) = two_largest_distances(&midpoint_distances);
                diameter_global_upper_bound =
                    diameter_global_upper_bound.min(midpoint_radius.saturating_add(second_largest));
                for (upper_bound, distance) in
                    eccentricity_upper_bounds.iter_mut().zip(midpoint_distances)
                {
                    *upper_bound = (*upper_bound).min(distance.saturating_add(midpoint_radius));
                }
            }

            let terminal_upper_bound = *eccentricity_upper_bounds
                .iter()
                .max()
                .expect("non-empty terminal set");
            let certified_upper_bound = terminal_upper_bound.min(diameter_global_upper_bound);
            if certified_upper_bound <= diameter_lower_bound {
                return ExactTerminalPathBound::Within {
                    diameter: diameter_lower_bound,
                    endpoints: diameter_endpoints,
                };
            }
            if certified_upper_bound <= max_hops {
                return ExactTerminalPathBound::WithinBound {
                    observed_lower_bound: diameter_lower_bound,
                    certified_upper_bound,
                    endpoints: diameter_endpoints,
                };
            }

            let (next_pivot_index, _) = eccentricity_upper_bounds
                .iter()
                .enumerate()
                .max_by_key(|(index, upper_bound)| (**upper_bound, std::cmp::Reverse(*index)))
                .expect("non-empty terminal set");
            pivot_index = next_pivot_index;
        }
    }
}

#[cfg(test)]
mod tests {
    // Note: Full tests require a built graph, see integration tests
    use super::*;
    use fabric_graph::{
        EdgeAttrs, EdgeId, EdgeSink, GraphBuilder, HierarchyKind, HierarchyNodeId,
        HierarchyNodeSpec, NodeType, ReachabilityScopeContract, TopologyMetadata, VertexAttrs,
        VertexId,
    };
    use tempfile::TempDir;

    fn configure_test_identity(builder: &mut GraphBuilder) -> HierarchyNodeId {
        let owner = HierarchyNodeId::from_stable_name("test-owner");
        builder
            .set_typed_identity(
                vec![HierarchyNodeSpec::new(
                    owner,
                    None,
                    HierarchyKind::Compute,
                    0,
                    0,
                    "test-owner",
                )],
                ReachabilityScopeContract::Global,
            )
            .expect("set typed identity");
        owner
    }

    /// Build a minimal graph with two vertices (0, 1) joined by a single edge
    /// (edge index 0), so failing that one edge fully disconnects them.
    fn build_two_vertex_graph() -> (FabricGraph, TempDir) {
        let dir = TempDir::new().expect("create temp dir");
        let metadata = TopologyMetadata {
            name: "two-vertex".into(),
            num_vertices: 2,
            estimated_edges: 1,
        };

        let mut builder = GraphBuilder::new(dir.path(), metadata).expect("create builder");
        let owner = configure_test_identity(&mut builder);

        let v0 = VertexId::from_path("n0");
        let v1 = VertexId::from_path("n1");
        builder
            .add_vertex(
                v0,
                VertexAttrs::new(NodeType::ComputeNic, "n0").with_parent_id(owner),
            )
            .expect("add vertex 0");
        builder
            .add_vertex(
                v1,
                VertexAttrs::new(NodeType::ComputeNic, "n1").with_parent_id(owner),
            )
            .expect("add vertex 1");
        builder.vertices_complete().expect("vertices complete");

        let e0 = EdgeId::from_path("n0", "n1", 0);
        builder
            .add_edge(e0, v0, v1, EdgeAttrs::new("test-cable-1", 0, 100))
            .expect("add edge 0");
        builder.finish().expect("finish builder");

        let graph = FabricGraph::open(dir.path()).expect("open graph");
        (graph, dir)
    }

    fn build_five_vertex_path() -> (FabricGraph, TempDir) {
        let dir = TempDir::new().expect("create temp dir");
        let metadata = TopologyMetadata {
            name: "five-vertex-path".into(),
            num_vertices: 5,
            estimated_edges: 4,
        };
        let mut builder = GraphBuilder::new(dir.path(), metadata).expect("create builder");
        let owner = configure_test_identity(&mut builder);
        let vertices: Vec<_> = (0..5)
            .map(|index| VertexId::from_path(&format!("n{index}")))
            .collect();
        for (index, &vertex) in vertices.iter().enumerate() {
            builder
                .add_vertex(
                    vertex,
                    VertexAttrs::new(NodeType::ComputeNic, format!("n{index}"))
                        .with_parent_id(owner),
                )
                .expect("add vertex");
        }
        builder.vertices_complete().expect("vertices complete");
        for edge in 0..4 {
            builder
                .add_edge(
                    EdgeId::from_raw(edge as u64 + 1),
                    vertices[edge],
                    vertices[edge + 1],
                    EdgeAttrs::new(format!("test-cable-{edge}"), 0, 100),
                )
                .expect("add edge");
        }
        builder.finish().expect("finish builder");

        let graph = FabricGraph::open(dir.path()).expect("open graph");
        (graph, dir)
    }

    fn build_indexed_graph(
        name: &str,
        vertex_count: u32,
        edges: &[(u32, u32)],
    ) -> (FabricGraph, TempDir) {
        let dir = TempDir::new().expect("create temp dir");
        let metadata = TopologyMetadata {
            name: name.into(),
            num_vertices: u64::from(vertex_count),
            estimated_edges: edges.len() as u64,
        };
        let mut builder = GraphBuilder::new(dir.path(), metadata).expect("create builder");
        let owner = configure_test_identity(&mut builder);
        let vertices = (0..vertex_count)
            .map(|index| VertexId::from_path(&format!("n{index}")))
            .collect::<Vec<_>>();

        for (index, &vertex) in vertices.iter().enumerate() {
            builder
                .add_vertex(
                    vertex,
                    VertexAttrs::new(NodeType::ComputeNic, format!("n{index}"))
                        .with_parent_id(owner),
                )
                .expect("add vertex");
        }
        builder.vertices_complete().expect("vertices complete");
        for (edge_index, &(src, dst)) in edges.iter().enumerate() {
            builder
                .add_edge(
                    EdgeId::from_raw(edge_index as u64 + 1),
                    vertices[src as usize],
                    vertices[dst as usize],
                    EdgeAttrs::new(format!("test-cable-{edge_index}"), 0, 100),
                )
                .expect("add edge");
        }
        builder.finish().expect("finish builder");

        let graph = FabricGraph::open(dir.path()).expect("open graph");
        (graph, dir)
    }

    #[test]
    fn are_connected_respects_failed_only_edge() {
        // two vertices, single edge between them
        let (graph, _dir) = build_two_vertex_graph();
        let mut failed = FailureSet::new();
        failed.edges.insert(0); // the only edge
        assert!(
            !are_connected(&graph, 0, 1, &failed),
            "must not report connected through a failed edge"
        );
    }

    #[test]
    fn shortest_path_length_respects_failed_only_edge() {
        let (graph, _dir) = build_two_vertex_graph();
        let mut failed = FailureSet::new();
        failed.edges.insert(0);
        assert_eq!(
            shortest_path_length(&graph, 0, 1, &failed),
            None,
            "must not return a path length through a failed edge"
        );
    }

    #[test]
    fn exact_terminal_path_bound_rejects_out_of_range_terminals() {
        let (graph, _dir) = build_two_vertex_graph();
        assert_eq!(
            exact_terminal_path_bound(&graph, &[0, 2], 1),
            ExactTerminalPathBound::InvalidTerminal { terminal: 2 }
        );
    }

    #[test]
    fn exact_terminal_path_bound_handles_empty_and_singleton_sets() {
        let (graph, _dir) = build_two_vertex_graph();
        assert_eq!(
            exact_terminal_path_bound(&graph, &[], 0),
            ExactTerminalPathBound::Empty
        );
        assert_eq!(
            exact_terminal_path_bound(&graph, &[1], 0),
            ExactTerminalPathBound::Within {
                diameter: 0,
                endpoints: (1, 1),
            }
        );
    }

    #[test]
    fn exact_terminal_path_bound_ignores_duplicate_terminal_entries() {
        let (graph, _dir) = build_two_vertex_graph();
        assert_eq!(
            exact_terminal_path_bound(&graph, &[0, 0, 1, 1], 1),
            ExactTerminalPathBound::Within {
                diameter: 1,
                endpoints: (0, 1),
            }
        );
    }

    #[test]
    fn exact_terminal_path_bound_reports_disconnected_pair() {
        let (graph, _dir) = build_indexed_graph("disconnected", 3, &[(0, 1)]);
        assert_eq!(
            exact_terminal_path_bound(&graph, &[0, 2], 10),
            ExactTerminalPathBound::Unreachable { endpoints: (0, 2) }
        );
    }

    #[test]
    fn exact_terminal_path_bound_finds_violation_beyond_first_eccentricity() {
        let (graph, _dir) = build_five_vertex_path();
        let terminals = [2, 0, 4];

        assert_eq!(
            exact_terminal_path_bound(&graph, &terminals, 2),
            ExactTerminalPathBound::Exceeded {
                distance: 4,
                endpoints: (0, 4),
            }
        );
    }

    #[test]
    fn exact_terminal_path_bound_returns_early_certified_upper_bound() {
        let (graph, _dir) = build_five_vertex_path();
        let terminals = [2, 0, 4];

        let expected = ExactTerminalPathBound::WithinBound {
            observed_lower_bound: 2,
            certified_upper_bound: 4,
            endpoints: (2, 0),
        };
        assert_eq!(exact_terminal_path_bound(&graph, &terminals, 5), expected);
        // `u32::MAX` is an ordinary authored bound, not a force-exact sentinel.
        assert_eq!(
            exact_terminal_path_bound(&graph, &terminals, u32::MAX),
            expected
        );
    }

    #[test]
    fn exact_terminal_path_bound_uses_nonterminal_midpoint_for_tight_star() {
        const LEAF_COUNT: u32 = 16;
        let edges = (1..=LEAF_COUNT).map(|leaf| (0, leaf)).collect::<Vec<_>>();
        let terminals = (1..=LEAF_COUNT).collect::<Vec<_>>();
        let (graph, _dir) = build_indexed_graph("terminal-star", LEAF_COUNT + 1, &edges);

        assert_eq!(
            exact_terminal_path_bound(&graph, &terminals, 2),
            ExactTerminalPathBound::Within {
                diameter: 2,
                endpoints: (1, 2),
            }
        );
    }

    /// Run `longest_terminal_path` under `Any` on a worker thread, failing
    /// instead of hanging when it does not return.
    fn longest_any_within_deadline(
        terminals: &'static [u32],
    ) -> crate::routing::LongestTerminalPath {
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (graph, _dir) = build_five_vertex_path();
            let view = crate::routing::RoutingView::new(&graph, crate::routing::RoutingPolicy::Any)
                .expect("any routing needs no tiers");
            let _ = sender.send(view.longest_terminal_path(terminals));
        });
        receiver
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap_or_else(|_| panic!("longest_terminal_path({terminals:?}) did not return"))
    }

    /// RT-ARCH-772 review blocker: a central first terminal certifies only a
    /// loose upper bound, and the Exceeded witness found at that lower bound
    /// must not be forgotten on the next round.
    #[test]
    fn longest_terminal_path_any_terminates_when_first_terminal_is_central() {
        assert_eq!(
            longest_any_within_deadline(&[2, 0, 4]),
            crate::routing::LongestTerminalPath::Longest {
                hops: 4,
                endpoints: (0, 4),
            }
        );
        assert_eq!(
            longest_any_within_deadline(&[0, 2, 4]),
            crate::routing::LongestTerminalPath::Longest {
                hops: 4,
                endpoints: (0, 4),
            }
        );
    }
}
