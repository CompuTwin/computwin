//! Lowest-weight paths between the terminals of a domain (RT-ARCH-818).
//!
//! The hop bound ([`crate::reachability::exact_terminal_path_bound`]) is the shortest-path fold
//! with a weight of one per edge. This is the same fold with the weight each edge states
//! ([`TerminalGraph::for_each_weighted_neighbor`]): Dijkstra from a terminal, and the same exact
//! diameter search over the terminals (terminal-eccentricity bounds from measured pivots). With
//! every weight 1 it returns what the breadth-first bound returns: the same exact diameter, the
//! same unreachable pair, the same decision against the bound.
use crate::pivot_rows::{next_candidates, tighten, PivotRows, PivotStats};
use crate::reachability::TerminalGraph;
use std::{cmp::Reverse, collections::BinaryHeap};

/// A distance no path reaches.
pub const UNREACHABLE: u64 = u64::MAX;

/// Lowest weight from one source to every vertex, and the vertex before each on a lowest-weight
/// path. Paths are ordered by (weight, hop count) (RT-ARCH-1007): among equal weights the path of
/// fewest hops wins, so a graph whose edges weigh nothing (every figure unstated) gives its
/// minimum-hop paths. Equal weights and hops are resolved by the sequence of edge keys from
/// the source. Equal sequences keep the first predecessor found.
///
/// Exact path weights are computed in `u128` so reachable weights of `u64::MAX` or larger never
/// collide with [`UNREACHABLE`]; [`Self::distance`] saturates reachable sums above `u64::MAX` to
/// `u64::MAX`, while [`Self::exact_distance`] and [`Self::is_reachable`] preserve exact
/// reachability and sums.
#[derive(Debug, Clone)]
pub struct WeightedPaths {
    pub source: u32,
    pub distance: Vec<u64>,
    pub predecessor: Vec<u32>,
    exact_distance: Vec<Option<u128>>,
}

impl WeightedPaths {
    /// Whether `target` is reachable from `source`.
    pub fn is_reachable(&self, target: u32) -> bool {
        self.exact_distance[target as usize].is_some()
    }

    /// Exact lowest total weight from `source` to `target`, or `None` when `target` is
    /// unreachable.
    pub fn exact_distance(&self, target: u32) -> Option<u128> {
        self.exact_distance[target as usize]
    }

    /// The vertices of the lowest-weight path from the source to `target`, both included, or
    /// `None` when `target` is unreachable.
    pub fn path_to(&self, target: u32) -> Option<Vec<u32>> {
        if !self.is_reachable(target) {
            return None;
        }
        let mut path = vec![target];
        let mut at = target;
        while at != self.source {
            at = self.predecessor[at as usize];
            path.push(at);
        }
        path.reverse();
        Some(path)
    }
}

/// Compare two equal-hop paths by their edge keys, from the source. Walking back from the
/// target, each earlier differing key supersedes the later ones. Once the parents meet,
/// the rest of the prefix is shared.
fn prefers_tied_path(
    mut candidate: u32,
    candidate_key: u32,
    target: u32,
    predecessor: &[u32],
    via: &[u32],
) -> bool {
    let mut current = predecessor[target as usize];
    let mut order = candidate_key.cmp(&via[target as usize]);
    while candidate != current {
        order = via[candidate as usize]
            .cmp(&via[current as usize])
            .then(order);
        candidate = predecessor[candidate as usize];
        current = predecessor[current as usize];
    }
    order.is_lt()
}

/// Dijkstra from `source` over the weights the graph states, ties in weight to the fewest hops,
/// then to the path whose edge keys ([`TerminalGraph::for_each_keyed_neighbor`]) read from the
/// source end are least (RT-ARCH-1007). With equal weight and hops the two paths have equally
/// many edges, so the first differing edge decides and the order survives extending both paths by
/// one edge: the shortest-path tree is a function of the graph and its keys. Equal key sequences
/// keep the path found first.
pub fn weighted_paths<G: TerminalGraph + ?Sized>(graph: &G, source: u32) -> WeightedPaths {
    let vertices = graph.vertex_count() as usize;
    let mut exact_distance: Vec<Option<u128>> = vec![None; vertices];
    let mut hops = vec![u32::MAX; vertices];
    let mut predecessor = vec![u32::MAX; vertices];
    let mut via = vec![0u32; vertices];
    let mut heap = BinaryHeap::new();
    exact_distance[source as usize] = Some(0);
    hops[source as usize] = 0;
    heap.push(Reverse((0u128, 0u32, source)));
    while let Some(Reverse((settled, settled_hops, vertex))) = heap.pop() {
        if Some(settled) != exact_distance[vertex as usize] || settled_hops > hops[vertex as usize]
        {
            continue;
        }
        graph.for_each_keyed_neighbor(vertex, &mut |neighbor, weight, key| {
            let candidate_dist = settled.saturating_add(u128::from(weight));
            let candidate_hops = settled_hops.saturating_add(1);
            let candidate = (candidate_dist, candidate_hops);
            let current = exact_distance[neighbor as usize].map(|d| (d, hops[neighbor as usize]));
            if current.is_none_or(|cur| candidate < cur) {
                exact_distance[neighbor as usize] = Some(candidate_dist);
                hops[neighbor as usize] = candidate_hops;
                predecessor[neighbor as usize] = vertex;
                via[neighbor as usize] = key;
                heap.push(Reverse((candidate_dist, candidate_hops, neighbor)));
            } else if current == Some(candidate) && neighbor != source {
                // An equal label reaches only a vertex not yet settled (a vertex settled later
                // has a greater label), so replacing the predecessor is safe.
                if prefers_tied_path(vertex, key, neighbor, &predecessor, &via) {
                    predecessor[neighbor as usize] = vertex;
                    via[neighbor as usize] = key;
                }
            }
        });
    }
    let distance = exact_distance
        .iter()
        .map(|d| match d {
            None => UNREACHABLE,
            Some(v) => u64::try_from(*v).unwrap_or(u64::MAX),
        })
        .collect();
    WeightedPaths {
        source,
        distance,
        predecessor,
        exact_distance,
    }
}

/// For every vertex, over every minimum-hop path from one source: the smallest and the largest
/// total weight, and the vertex before it on a path that has each (RT-ARCH-818, the path spread).
/// `hops[v]` is [`u32::MAX`] where `v` is unreachable, and `least` and `most` are then
/// [`UNREACHABLE`] and 0.
#[derive(Debug, Clone)]
pub struct HopLayeredExtremes {
    pub source: u32,
    pub hops: Vec<u32>,
    pub least: Vec<u64>,
    pub most: Vec<u64>,
    pub least_from: Vec<u32>,
    pub most_from: Vec<u32>,
    /// Whether some minimum-hop path from the source to the vertex crosses an edge whose weight
    /// is unstated ([`TerminalGraph::for_each_marked_neighbor`]).
    pub marked: Vec<bool>,
    exact_least: Vec<Option<u128>>,
    exact_most: Vec<Option<u128>>,
}

impl HopLayeredExtremes {
    /// Exact smallest total weight over every minimum-hop path from `source` to `target`, or
    /// `None` when `target` is unreachable.
    pub fn exact_least(&self, target: u32) -> Option<u128> {
        self.exact_least[target as usize]
    }

    /// Exact largest total weight over every minimum-hop path from `source` to `target`, or
    /// `None` when `target` is unreachable.
    pub fn exact_most(&self, target: u32) -> Option<u128> {
        self.exact_most[target as usize]
    }

    fn walk(&self, target: u32, from: &[u32]) -> Option<Vec<u32>> {
        if self.hops[target as usize] == u32::MAX {
            return None;
        }
        let mut path = vec![target];
        let mut at = target;
        while at != self.source {
            at = from[at as usize];
            if at == u32::MAX {
                return None;
            }
            path.push(at);
        }
        path.reverse();
        Some(path)
    }

    /// The vertices of a minimum-hop path of the smallest total weight, source first.
    pub fn least_path_to(&self, target: u32) -> Option<Vec<u32>> {
        self.walk(target, &self.least_from)
    }

    /// The vertices of a minimum-hop path of the largest total weight, source first.
    pub fn most_path_to(&self, target: u32) -> Option<Vec<u32>> {
        self.walk(target, &self.most_from)
    }
}

/// One breadth-first search from `source` gives each vertex its hop distance; visiting the
/// vertices in that order, each edge `(u, v)` with `hops[u] + 1 == hops[v]` is on a minimum-hop
/// path (every such path is made of such edges and only of them), so
/// `least[v] = min(least[u] + w)` and `most[v] = max(most[u] + w)` over them are exactly the
/// smallest and the largest total weight over every minimum-hop path to `v`, without listing a
/// path. Parallel edges each count. O(V + E) time and O(V) space.
pub fn hop_layered_extremes<G: TerminalGraph + ?Sized>(
    graph: &G,
    source: u32,
) -> HopLayeredExtremes {
    let vertices = graph.vertex_count() as usize;
    let mut out = HopLayeredExtremes {
        source,
        hops: vec![u32::MAX; vertices],
        least: vec![UNREACHABLE; vertices],
        most: vec![0; vertices],
        least_from: vec![u32::MAX; vertices],
        most_from: vec![u32::MAX; vertices],
        marked: vec![false; vertices],
        exact_least: vec![None; vertices],
        exact_most: vec![None; vertices],
    };
    out.hops[source as usize] = 0;
    out.least[source as usize] = 0;
    out.exact_least[source as usize] = Some(0);
    out.exact_most[source as usize] = Some(0);
    let mut order = vec![source];
    let mut next = 0;
    while next < order.len() {
        let u = order[next];
        next += 1;
        let hops = out.hops[u as usize];
        let least = out.exact_least[u as usize].expect("visited vertex has least weight");
        let most = out.exact_most[u as usize].expect("visited vertex has most weight");
        let marked = out.marked[u as usize];
        graph.for_each_marked_neighbor(u, &mut |v, weight, unstated| {
            let at = v as usize;
            if out.hops[at] == u32::MAX {
                out.hops[at] = hops + 1;
                order.push(v);
            }
            if out.hops[at] != hops + 1 {
                return;
            }
            let (low, high) = (
                least.saturating_add(u128::from(weight)),
                most.saturating_add(u128::from(weight)),
            );
            if out.exact_least[at].is_none_or(|cur| low < cur) {
                out.exact_least[at] = Some(low);
                out.least[at] = u64::try_from(low).unwrap_or(u64::MAX);
                out.least_from[at] = u;
            }
            if out.exact_most[at].is_none_or(|cur| high > cur) {
                out.exact_most[at] = Some(high);
                out.most[at] = u64::try_from(high).unwrap_or(u64::MAX);
                out.most_from[at] = u;
            }
            out.marked[at] |= unstated || marked;
        });
    }
    out
}

/// Exact result of bounding the weighted diameter of a designated terminal set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeightedTerminalPathBound {
    /// The terminal set was empty.
    Empty,
    /// A supplied terminal is not a valid vertex index in `graph`.
    InvalidTerminal { terminal: u32 },
    /// At least one terminal pair is disconnected.
    Unreachable { endpoints: (u32, u32) },
    /// The exact weighted diameter: the largest lowest-weight distance between two terminals, and
    /// a pair that attains it.
    Diameter {
        diameter: u64,
        endpoints: (u32, u32),
    },
    /// Every terminal pair is connected, and the exact weighted diameter exceeds [`u64::MAX`].
    OutOfRange {
        diameter: u128,
        endpoints: (u32, u32),
    },
}

impl WeightedTerminalPathBound {
    /// Whether every pair is within `max`.
    pub fn within(&self, max: u64) -> bool {
        matches!(self, Self::Diameter { diameter, .. } if *diameter <= max)
    }

    fn from_exact(diameter: u128, endpoints: (u32, u32)) -> Self {
        match u64::try_from(diameter) {
            Ok(diameter) => Self::Diameter {
                diameter,
                endpoints,
            },
            Err(_) => Self::OutOfRange {
                diameter,
                endpoints,
            },
        }
    }
}

/// The weighted diameter of `terminals`, exactly. A Dijkstra from a pivot terminal gives its
/// eccentricity and, by the triangle inequality, `ecc(t) <= d(t, pivot) + ecc(pivot)` for every
/// terminal `t`; the largest observed eccentricity is a lower bound and the largest remaining
/// per-terminal bound an upper bound, and pivots are measured, the most uncertain first, until
/// they meet. Every terminal is a pivot at worst.
///
/// The pivot searches are computed ahead in parallel on the ambient rayon pool and applied in the
/// serial rule's order (RT-ARCH-829), so the result is exactly the serial one; in a pool of one
/// thread the work is the serial loop's.
pub fn exact_weighted_terminal_diameter<G: TerminalGraph + Sync + ?Sized>(
    graph: &G,
    terminals: &[u32],
) -> WeightedTerminalPathBound {
    exact_weighted_terminal_diameter_with_stats(graph, terminals).0
}

/// What one Dijkstra from a pivot gives the loop: everything it reads, nothing else.
struct WeightedRow {
    /// Distance to every terminal, in terminal order, up to the first unreachable one.
    to_terminals: Vec<u128>,
    /// The first terminal (in terminal order) the pivot cannot reach.
    unreachable: Option<u32>,
    eccentricity: u128,
    farthest: u32,
    /// The vertex near the middle of the path to `farthest`.
    center: u32,
}

fn weighted_row<G: TerminalGraph + ?Sized>(
    graph: &G,
    terminals: &[u32],
    pivot: u32,
) -> WeightedRow {
    let paths = weighted_paths(graph, pivot);
    let mut eccentricity = 0u128;
    let mut farthest = pivot;
    let mut to_terminals = Vec::with_capacity(terminals.len());
    for &terminal in terminals {
        let Some(distance) = paths.exact_distance(terminal) else {
            return WeightedRow {
                to_terminals,
                unreachable: Some(terminal),
                eccentricity,
                farthest,
                center: pivot,
            };
        };
        if distance > eccentricity {
            eccentricity = distance;
            farthest = terminal;
        }
        to_terminals.push(distance);
    }
    let half = eccentricity / 2;
    let center = paths
        .path_to(farthest)
        .and_then(|path| {
            path.iter()
                .copied()
                .find(|&v| paths.exact_distance(v).unwrap_or(0) >= half)
        })
        .unwrap_or(pivot);
    WeightedRow {
        to_terminals,
        unreachable: None,
        eccentricity,
        farthest,
        center,
    }
}

/// [`exact_weighted_terminal_diameter`] and what the pivot loop did.
pub fn exact_weighted_terminal_diameter_with_stats<G: TerminalGraph + Sync + ?Sized>(
    graph: &G,
    terminals: &[u32],
) -> (WeightedTerminalPathBound, PivotStats) {
    let mut rows = PivotRows::<WeightedRow>::new();
    let outcome = weighted_loop(graph, terminals, &mut rows);
    (outcome, rows.stats())
}

fn weighted_loop<G: TerminalGraph + Sync + ?Sized>(
    graph: &G,
    terminals: &[u32],
    rows: &mut PivotRows<WeightedRow>,
) -> WeightedTerminalPathBound {
    let Some(&first) = terminals.first() else {
        return WeightedTerminalPathBound::Empty;
    };
    if let Some(&terminal) = terminals
        .iter()
        .find(|&&terminal| terminal as u64 >= graph.vertex_count())
    {
        return WeightedTerminalPathBound::InvalidTerminal { terminal };
    }
    let mut upper_bounds = vec![u128::MAX; terminals.len()];
    let mut pivot_index = 0;
    let mut lower_bound = 0u128;
    let mut global_bound = u128::MAX;
    let mut measured = std::collections::HashSet::new();
    let mut endpoints = (first, first);
    loop {
        let pivot = terminals[pivot_index];
        rows.pivot(
            pivot,
            |skip, want| next_candidates(&upper_bounds, terminals, want, skip),
            &|vertex| weighted_row(graph, terminals, vertex),
        );
        let row = rows
            .cached(pivot)
            .expect("the pivot's row was just computed");
        if let Some(terminal) = row.unreachable {
            return WeightedTerminalPathBound::Unreachable {
                endpoints: (pivot, terminal),
            };
        }
        let (eccentricity, farthest) = (row.eccentricity, row.farthest);
        if eccentricity > lower_bound {
            lower_bound = eccentricity;
            endpoints = (pivot, farthest);
        }
        let (mut terminal_bound, mut next) = tighten(
            &mut upper_bounds,
            &row.to_terminals,
            eccentricity,
            u128::saturating_add,
        );
        let certified = terminal_bound.min(global_bound);
        if certified <= lower_bound {
            return WeightedTerminalPathBound::from_exact(lower_bound, endpoints);
        }
        // A vertex near the middle of the pivot's longest path often sits at the center of the
        // fabric. For any center `c`, the triangle inequality gives `ecc(t) <= d(t, c) + radius`
        // and a diameter bound equal to the sum of the two largest terminal distances from `c`.
        let center = row.center;
        if measured.insert(center) {
            let owned;
            let distances: &[u128] = if center == pivot {
                &row.to_terminals
            } else if let Some(cached) = rows.cached(center) {
                if let Some(terminal) = cached.unreachable {
                    return WeightedTerminalPathBound::Unreachable {
                        endpoints: (pivot, terminal),
                    };
                }
                rows.note_midpoint(true);
                &cached.to_terminals
            } else {
                rows.note_midpoint(false);
                let from_center = weighted_paths(graph, center);
                let mut distances = Vec::with_capacity(terminals.len());
                for &terminal in terminals {
                    let Some(distance) = from_center.exact_distance(terminal) else {
                        return WeightedTerminalPathBound::Unreachable {
                            endpoints: (pivot, terminal),
                        };
                    };
                    distances.push(distance);
                }
                owned = distances;
                &owned
            };
            let (mut largest, mut second) = (0u128, 0u128);
            for &distance in distances {
                if distance >= largest {
                    second = largest;
                    largest = distance;
                } else if distance > second {
                    second = distance;
                }
            }
            global_bound = global_bound.min(largest.saturating_add(second));
            (terminal_bound, next) =
                tighten(&mut upper_bounds, distances, largest, u128::saturating_add);
        }
        let certified = terminal_bound.min(global_bound);
        if certified <= lower_bound {
            return WeightedTerminalPathBound::from_exact(lower_bound, endpoints);
        }
        pivot_index = next;
    }
}

/// The serial loop, one Dijkstra per pivot: the oracle of the parallel one (RT-ARCH-829).
#[cfg(test)]
pub(crate) mod serial_reference {
    use super::*;

    pub(crate) fn exact_weighted_terminal_diameter_serial<G: TerminalGraph + ?Sized>(
        graph: &G,
        terminals: &[u32],
    ) -> WeightedTerminalPathBound {
        let Some(&first) = terminals.first() else {
            return WeightedTerminalPathBound::Empty;
        };
        if let Some(&terminal) = terminals
            .iter()
            .find(|&&terminal| terminal as u64 >= graph.vertex_count())
        {
            return WeightedTerminalPathBound::InvalidTerminal { terminal };
        }
        let mut upper_bounds = vec![u128::MAX; terminals.len()];
        let mut pivot_index = 0;
        let mut lower_bound = 0u128;
        let mut global_bound = u128::MAX;
        let mut measured = std::collections::HashSet::new();
        let mut endpoints = (first, first);
        loop {
            let pivot = terminals[pivot_index];
            let paths = weighted_paths(graph, pivot);
            let mut eccentricity = 0u128;
            let mut farthest = pivot;
            let mut to_pivot = Vec::with_capacity(terminals.len());
            for &terminal in terminals {
                let Some(distance) = paths.exact_distance(terminal) else {
                    return WeightedTerminalPathBound::Unreachable {
                        endpoints: (pivot, terminal),
                    };
                };
                if distance > eccentricity {
                    eccentricity = distance;
                    farthest = terminal;
                }
                to_pivot.push(distance);
            }
            if eccentricity > lower_bound {
                lower_bound = eccentricity;
                endpoints = (pivot, farthest);
            }
            for (bound, distance) in upper_bounds.iter_mut().zip(&to_pivot) {
                *bound = (*bound).min(distance.saturating_add(eccentricity));
            }
            let certified =
                (*upper_bounds.iter().max().expect("non-empty terminal set")).min(global_bound);
            if certified <= lower_bound {
                return WeightedTerminalPathBound::from_exact(lower_bound, endpoints);
            }
            // A vertex near the middle of the pivot's longest path often sits at the center of the
            // fabric. For any center `c`, the triangle inequality gives `ecc(t) <= d(t, c) + radius`
            // and a diameter bound equal to the sum of the two largest terminal distances from `c`.
            if let Some(path) = paths.path_to(farthest) {
                let half = eccentricity / 2;
                let center = path
                    .iter()
                    .copied()
                    .find(|&v| paths.exact_distance(v).unwrap_or(0) >= half)
                    .unwrap_or(pivot);
                if measured.insert(center) {
                    let from_center = weighted_paths(graph, center);
                    let mut distances = Vec::with_capacity(terminals.len());
                    for &terminal in terminals {
                        let Some(distance) = from_center.exact_distance(terminal) else {
                            return WeightedTerminalPathBound::Unreachable {
                                endpoints: (pivot, terminal),
                            };
                        };
                        distances.push(distance);
                    }
                    let (mut largest, mut second) = (0u128, 0u128);
                    for &distance in &distances {
                        if distance >= largest {
                            second = largest;
                            largest = distance;
                        } else if distance > second {
                            second = distance;
                        }
                    }
                    global_bound = global_bound.min(largest.saturating_add(second));
                    for (bound, distance) in upper_bounds.iter_mut().zip(&distances) {
                        *bound = (*bound).min(distance.saturating_add(largest));
                    }
                }
            }
            let certified =
                (*upper_bounds.iter().max().expect("non-empty terminal set")).min(global_bound);
            if certified <= lower_bound {
                return WeightedTerminalPathBound::from_exact(lower_bound, endpoints);
            }
            let (next, _) = upper_bounds
                .iter()
                .enumerate()
                .max_by_key(|(index, bound)| (**bound, Reverse(*index)))
                .expect("non-empty terminal set");
            pivot_index = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reachability::{exact_terminal_path_bound, ExactTerminalPathBound as Hop};

    /// Undirected edges with a weight each; `unit` states no weights (the hop graph).
    struct Weighted {
        adjacency: Vec<Vec<(u32, u64)>>,
        unit: bool,
    }

    impl Weighted {
        fn new(vertices: usize, edges: &[(u32, u32, u64)], unit: bool) -> Self {
            let mut adjacency = vec![Vec::new(); vertices];
            for &(a, b, w) in edges {
                adjacency[a as usize].push((b, w));
                adjacency[b as usize].push((a, w));
            }
            Self { adjacency, unit }
        }
    }

    impl TerminalGraph for Weighted {
        fn vertex_count(&self) -> u64 {
            self.adjacency.len() as u64
        }
        fn for_each_neighbor(&self, vertex: u32, visit: &mut dyn FnMut(u32)) {
            for &(n, _) in &self.adjacency[vertex as usize] {
                visit(n);
            }
        }
        fn for_each_weighted_neighbor(&self, vertex: u32, visit: &mut dyn FnMut(u32, u64)) {
            for &(n, w) in &self.adjacency[vertex as usize] {
                visit(n, if self.unit { 1 } else { w });
            }
        }
    }

    #[test]
    fn dijkstra_finds_the_lowest_weight_path_not_the_fewest_hops() {
        // 0 -(10)- 3 directly, or 0-1-2-3 at 1 each: the longer path is lower.
        let graph = Weighted::new(4, &[(0, 3, 10), (0, 1, 1), (1, 2, 1), (2, 3, 1)], false);
        let paths = weighted_paths(&graph, 0);
        assert_eq!(paths.distance, vec![0, 1, 2, 3]);
        assert_eq!(paths.path_to(3).unwrap(), vec![0, 1, 2, 3]);
    }

    #[test]
    fn parallel_edges_use_the_lowest_and_unreachable_stays_unreachable() {
        let graph = Weighted::new(3, &[(0, 1, 7), (0, 1, 3)], false);
        let paths = weighted_paths(&graph, 0);
        assert_eq!(paths.distance[1], 3);
        assert_eq!(paths.distance[2], UNREACHABLE);
        assert!(paths.path_to(2).is_none());
    }

    #[test]
    fn an_equal_weight_keeps_the_first_found_predecessor() {
        // Two routes of weight 2 from 0 to 3: through 1 and through 2. Vertex 1 settles first.
        let graph = Weighted::new(4, &[(0, 1, 1), (0, 2, 1), (1, 3, 1), (2, 3, 1)], false);
        assert_eq!(weighted_paths(&graph, 0).path_to(3).unwrap(), vec![0, 1, 3]);
    }

    #[test]
    fn an_equal_weight_goes_to_the_fewest_hops_before_the_settle_order() {
        // From 0 to 4 at weight 0: through 1 and 2 (three hops, vertex 1 settles first), or
        // through 3 alone (two hops). The shorter wins whatever the vertex numbers say.
        let graph = Weighted::new(
            5,
            &[(0, 1, 0), (1, 2, 0), (2, 4, 0), (0, 3, 0), (3, 4, 0)],
            false,
        );
        let paths = weighted_paths(&graph, 0);
        assert_eq!(paths.distance[4], 0);
        assert_eq!(paths.path_to(4).unwrap(), vec![0, 3, 4]);
        // With every weight zero the shortest paths are the minimum-hop paths, ties by index.
        let graph = Weighted::new(4, &[(0, 1, 0), (0, 2, 0), (1, 3, 0), (2, 3, 0)], false);
        assert_eq!(weighted_paths(&graph, 0).path_to(3).unwrap(), vec![0, 1, 3]);
    }

    /// A graph whose edges carry tie keys.
    struct Keyed {
        adjacency: Vec<Vec<(u32, u64, u32)>>,
    }

    impl TerminalGraph for Keyed {
        fn vertex_count(&self) -> u64 {
            self.adjacency.len() as u64
        }
        fn for_each_neighbor(&self, vertex: u32, visit: &mut dyn FnMut(u32)) {
            for &(n, _, _) in &self.adjacency[vertex as usize] {
                visit(n);
            }
        }
        fn for_each_weighted_neighbor(&self, vertex: u32, visit: &mut dyn FnMut(u32, u64)) {
            for &(n, w, _) in &self.adjacency[vertex as usize] {
                visit(n, w);
            }
        }
        fn for_each_keyed_neighbor(&self, vertex: u32, visit: &mut dyn FnMut(u32, u64, u32)) {
            for &(n, w, k) in &self.adjacency[vertex as usize] {
                visit(n, w, k);
            }
        }
    }

    fn keyed(vertices: usize, edges: &[(u32, u32, u64, u32)]) -> Keyed {
        let mut adjacency = vec![Vec::new(); vertices];
        for &(a, b, w, k) in edges {
            adjacency[a as usize].push((b, w, k));
            adjacency[b as usize].push((a, w, k));
        }
        Keyed { adjacency }
    }

    #[test]
    fn an_equal_weight_and_hops_goes_to_the_least_edge_key_sequence() {
        // Two symmetric routes 0-1-3 and 0-2-3: index order picks vertex 1. The key of the edge
        // 0-2 is the least, so the route through 2 wins whatever the vertex numbers say.
        let graph = keyed(4, &[(0, 1, 1, 5), (0, 2, 1, 2), (1, 3, 1, 1), (2, 3, 1, 9)]);
        assert_eq!(weighted_paths(&graph, 0).path_to(3).unwrap(), vec![0, 2, 3]);
        // The first differing edge decides, not the last: 0-1 (key 1) then 1-3 (key 9) against
        // 0-2 (key 2) then 2-3 (key 1).
        let graph = keyed(4, &[(0, 1, 1, 1), (0, 2, 1, 2), (1, 3, 1, 9), (2, 3, 1, 1)]);
        assert_eq!(weighted_paths(&graph, 0).path_to(3).unwrap(), vec![0, 1, 3]);
    }

    #[test]
    fn equal_key_sequences_keep_the_first_found_predecessor() {
        let graph = keyed(4, &[(0, 1, 1, 3), (0, 2, 1, 3), (1, 3, 1, 4), (2, 3, 1, 4)]);
        assert_eq!(weighted_paths(&graph, 0).path_to(3).unwrap(), vec![0, 1, 3]);
    }

    #[test]
    fn the_keyed_tree_agrees_with_every_path_compared_by_enumeration() {
        use rand::{rngs::StdRng, Rng, SeedableRng};
        let mut rng = StdRng::seed_from_u64(31);
        for _ in 0..300 {
            let n = rng.gen_range(3..9usize);
            let edges: Vec<(u32, u32, u64, u32)> = (0..rng.gen_range(2..16))
                .map(|_| {
                    (
                        rng.gen_range(0..n) as u32,
                        rng.gen_range(0..n) as u32,
                        rng.gen_range(0..3),
                        rng.gen_range(0..4),
                    )
                })
                .filter(|e| e.0 != e.1)
                .collect();
            let graph = keyed(n, &edges);
            let paths = weighted_paths(&graph, 0);
            // Enumerate every simple path to each vertex; the least (weight, hops, key sequence)
            // is the tree's path (equal sequences may differ in vertices, so compare the keys).
            for target in 1..n as u32 {
                let mut best: Option<(u64, u32, Vec<u32>)> = None;
                let mut stack = vec![(0u32, 0u64, 0u32, Vec::<u32>::new(), vec![0u32])];
                while let Some((v, w, h, keys, seen)) = stack.pop() {
                    if v == target {
                        let cand = (w, h, keys.clone());
                        if best.as_ref().is_none_or(|b| cand < *b) {
                            best = Some(cand);
                        }
                        continue;
                    }
                    for &(m, ew, k) in &graph.adjacency[v as usize] {
                        if seen.contains(&m) {
                            continue;
                        }
                        let mut next_keys = keys.clone();
                        next_keys.push(k);
                        let mut next_seen = seen.clone();
                        next_seen.push(m);
                        stack.push((m, w + ew, h + 1, next_keys, next_seen));
                    }
                }
                let Some(best) = best else {
                    assert!(paths.path_to(target).is_none());
                    continue;
                };
                assert_eq!(paths.distance[target as usize], best.0);
                // The tree path's keys: walk it.
                let walk = paths.path_to(target).unwrap();
                let mut keys = Vec::new();
                for pair in walk.windows(2) {
                    // Among parallel edges the walk uses the lightest, and of those the least key.
                    let between: Vec<_> = graph.adjacency[pair[0] as usize]
                        .iter()
                        .filter(|e| e.0 == pair[1])
                        .collect();
                    let lightest = between.iter().map(|e| e.1).min().unwrap();
                    let k = between
                        .iter()
                        .filter(|e| e.1 == lightest)
                        .map(|e| e.2)
                        .min()
                        .unwrap();
                    keys.push(k);
                }
                assert_eq!(
                    (paths.distance[target as usize], walk.len() as u32 - 1, keys),
                    best,
                    "edges {edges:?} target {target}"
                );
            }
        }
    }

    #[test]
    fn the_diameter_of_a_weighted_path_graph_is_exact() {
        // Terminals 0, 2 and 4 on a path with weights 5, 1, 1, 9: the far pair is (0, 4) at 16.
        let graph = Weighted::new(5, &[(0, 1, 5), (1, 2, 1), (2, 3, 1), (3, 4, 9)], false);
        assert_eq!(
            exact_weighted_terminal_diameter(&graph, &[0, 2, 4]),
            WeightedTerminalPathBound::Diameter {
                diameter: 16,
                endpoints: (0, 4)
            }
        );
        assert!(!exact_weighted_terminal_diameter(&graph, &[0, 2, 4]).within(15));
        assert!(exact_weighted_terminal_diameter(&graph, &[0, 2, 4]).within(16));
    }

    #[test]
    fn disconnected_terminals_are_unreachable_and_bad_input_is_named() {
        let graph = Weighted::new(3, &[(0, 1, 1)], false);
        assert_eq!(
            exact_weighted_terminal_diameter(&graph, &[0, 2]),
            WeightedTerminalPathBound::Unreachable { endpoints: (0, 2) }
        );
        assert_eq!(
            exact_weighted_terminal_diameter(&graph, &[]),
            WeightedTerminalPathBound::Empty
        );
        assert_eq!(
            exact_weighted_terminal_diameter(&graph, &[0, 9]),
            WeightedTerminalPathBound::InvalidTerminal { terminal: 9 }
        );
    }

    /// A small deterministic pseudo-random connected graph with weights that the unit graph
    /// ignores.
    fn random_graph(seed: u64, vertices: usize, extra: usize) -> Weighted {
        let mut state = seed;
        let mut next = move || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 33) as u32
        };
        let mut edges = Vec::new();
        for v in 1..vertices as u32 {
            edges.push((next() % v, v, u64::from(next() % 50) + 1));
        }
        for _ in 0..extra {
            let (a, b) = (next() % vertices as u32, next() % vertices as u32);
            if a != b {
                edges.push((a, b, u64::from(next() % 50) + 1));
            }
        }
        Weighted::new(vertices, &edges, true)
    }

    #[test]
    fn with_every_weight_one_the_weighted_bound_equals_the_hop_bound() {
        for seed in 0..200u64 {
            let graph = random_graph(seed, 24, (seed % 30) as usize);
            let terminals: Vec<u32> = (0..24).filter(|v| (v + seed as u32) % 3 != 0).collect();
            let weighted = exact_weighted_terminal_diameter(&graph, &terminals);
            let WeightedTerminalPathBound::Diameter { diameter, .. } = weighted else {
                panic!("a spanning tree connects every terminal: {weighted:?}");
            };
            // A bound far above the diameter, at it and one under it.
            for max in [
                u32::MAX,
                diameter as u32,
                (diameter as u32).saturating_sub(1),
            ] {
                match exact_terminal_path_bound(&graph, &terminals, max) {
                    Hop::Within { diameter: hops, .. } => assert_eq!(u64::from(hops), diameter),
                    Hop::WithinBound {
                        observed_lower_bound,
                        certified_upper_bound,
                        ..
                    } => assert!(
                        u64::from(observed_lower_bound) <= diameter
                            && diameter <= u64::from(certified_upper_bound)
                            && diameter <= u64::from(max),
                        "seed {seed}"
                    ),
                    Hop::Exceeded { distance, .. } => {
                        assert!(u64::from(distance) > u64::from(max), "seed {seed}");
                        assert!(diameter > u64::from(max) && diameter >= u64::from(distance));
                    }
                    other => panic!("seed {seed}: {other:?}"),
                }
            }
        }
    }

    #[test]
    fn with_every_weight_one_a_disconnected_pair_is_the_same_unreachable_result() {
        let graph = Weighted::new(4, &[(0, 1, 9), (2, 3, 9)], true);
        assert!(matches!(
            exact_terminal_path_bound(&graph, &[0, 3], 10),
            Hop::Unreachable { .. }
        ));
        assert!(matches!(
            exact_weighted_terminal_diameter(&graph, &[0, 3]),
            WeightedTerminalPathBound::Unreachable { .. }
        ));
    }

    /// The total weight of every minimum-hop path from `source` to each vertex, by depth-first
    /// enumeration (a path per entry; parallel edges are separate paths).
    fn enumerate(graph: &Weighted, source: u32) -> Vec<Vec<u64>> {
        let n = graph.adjacency.len();
        let mut hop = vec![usize::MAX; n];
        hop[source as usize] = 0;
        let mut queue = std::collections::VecDeque::from([source as usize]);
        while let Some(u) = queue.pop_front() {
            for &(v, _) in &graph.adjacency[u] {
                if hop[v as usize] == usize::MAX {
                    hop[v as usize] = hop[u] + 1;
                    queue.push_back(v as usize);
                }
            }
        }
        fn go(graph: &Weighted, hop: &[usize], at: usize, total: u64, totals: &mut [Vec<u64>]) {
            totals[at].push(total);
            for &(v, w) in &graph.adjacency[at] {
                if hop[v as usize] == hop[at] + 1 {
                    go(graph, hop, v as usize, total + w, totals);
                }
            }
        }
        let mut totals = vec![Vec::new(); n];
        go(graph, &hop, source as usize, 0, &mut totals);
        totals
    }

    #[test]
    fn the_extremes_equal_the_enumeration_of_every_minimum_hop_path() {
        for seed in 0..200u64 {
            let vertices = 5 + (seed % 7) as usize;
            let graph = Weighted {
                unit: false,
                ..random_graph(seed, vertices, (seed % 11) as usize + 2)
            };
            for source in 0..vertices as u32 {
                let found = hop_layered_extremes(&graph, source);
                let all = enumerate(&graph, source);
                for v in 0..vertices {
                    let least = *all[v].iter().min().unwrap();
                    let most = *all[v].iter().max().unwrap();
                    assert_eq!(
                        (found.least[v], found.most[v]),
                        (least, most),
                        "seed {seed}"
                    );
                    for path in [
                        found.least_path_to(v as u32).unwrap(),
                        found.most_path_to(v as u32).unwrap(),
                    ] {
                        assert_eq!(path.len() as u32 - 1, found.hops[v], "seed {seed}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_lower_latency_path_that_is_not_minimum_hop_is_ignored() {
        // 0-3 directly at 100, or 0-1-2-3 at 1 each: the spread of 0 -> 3 sees only the edge.
        let graph = Weighted::new(4, &[(0, 3, 100), (0, 1, 1), (1, 2, 1), (2, 3, 1)], false);
        let found = hop_layered_extremes(&graph, 0);
        assert_eq!(
            (found.hops[3], found.least[3], found.most[3]),
            (1, 100, 100)
        );
        // Dijkstra would say 3.
        assert_eq!(weighted_paths(&graph, 0).distance[3], 3);
    }

    #[test]
    fn with_every_weight_one_the_extremes_are_the_hop_distance() {
        for seed in 0..50u64 {
            let graph = random_graph(seed, 16, (seed % 20) as usize);
            for source in 0..16 {
                let found = hop_layered_extremes(&graph, source);
                for v in 0..16 {
                    assert_eq!(found.least[v], u64::from(found.hops[v]));
                    assert_eq!(found.most[v], u64::from(found.hops[v]));
                }
            }
        }
    }

    #[test]
    fn two_equal_hop_routes_of_different_weight_have_a_spread() {
        // 0-1-3 at 1+1 (or 1+4 over the parallel edge) and 0-2-3 at 5+5.
        let graph = Weighted::new(
            4,
            &[(0, 1, 1), (1, 3, 1), (1, 3, 4), (0, 2, 5), (2, 3, 5)],
            false,
        );
        let found = hop_layered_extremes(&graph, 0);
        assert_eq!((found.least[3], found.most[3]), (2, 10));
        assert_eq!(found.least_path_to(3).unwrap(), vec![0, 1, 3]);
        assert_eq!(found.most_path_to(3).unwrap(), vec![0, 2, 3]);
        let split = Weighted::new(3, &[(0, 1, 1)], false);
        let found = hop_layered_extremes(&split, 0);
        assert_eq!(found.hops[2], u32::MAX);
        assert!(found.least_path_to(2).is_none());
    }

    #[test]
    fn single_edge_with_u64_max_weight_is_reachable_across_all_three_apis() {
        let graph = Weighted::new(2, &[(0, 1, u64::MAX)], false);
        let paths = weighted_paths(&graph, 0);
        assert!(paths.is_reachable(1));
        assert_eq!(paths.distance[1], u64::MAX);
        assert_eq!(paths.exact_distance(1), Some(u128::from(u64::MAX)));
        assert_eq!(paths.path_to(1), Some(vec![0, 1]));

        let bound = exact_weighted_terminal_diameter(&graph, &[0, 1]);
        assert_eq!(
            bound,
            WeightedTerminalPathBound::Diameter {
                diameter: u64::MAX,
                endpoints: (0, 1),
            }
        );
        assert!(bound.within(u64::MAX));
        assert!(!bound.within(u64::MAX - 1));

        let extremes = hop_layered_extremes(&graph, 0);
        assert_eq!(extremes.hops[1], 1);
        assert_eq!(extremes.least[1], u64::MAX);
        assert_eq!(extremes.most[1], u64::MAX);
        assert_eq!(extremes.exact_least(1), Some(u128::from(u64::MAX)));
        assert_eq!(extremes.exact_most(1), Some(u128::from(u64::MAX)));
        assert_eq!(extremes.least_path_to(1), Some(vec![0, 1]));
        assert_eq!(extremes.most_path_to(1), Some(vec![0, 1]));
    }

    #[test]
    fn chain_summing_to_u64_max_without_sentinel_edges_is_reachable() {
        let graph = Weighted::new(3, &[(0, 1, u64::MAX - 1), (1, 2, 1)], false);
        let paths = weighted_paths(&graph, 0);
        assert!(paths.is_reachable(2));
        assert_eq!(paths.distance[2], u64::MAX);
        assert_eq!(paths.exact_distance(2), Some(u128::from(u64::MAX)));
        assert_eq!(paths.path_to(2), Some(vec![0, 1, 2]));

        assert_eq!(
            exact_weighted_terminal_diameter(&graph, &[0, 1, 2]),
            WeightedTerminalPathBound::Diameter {
                diameter: u64::MAX,
                endpoints: (0, 2),
            }
        );

        let extremes = hop_layered_extremes(&graph, 0);
        assert_eq!(extremes.hops[2], 2);
        assert_eq!(extremes.least[2], u64::MAX);
        assert_eq!(extremes.exact_least(2), Some(u128::from(u64::MAX)));
        assert_eq!(extremes.least_path_to(2), Some(vec![0, 1, 2]));
        assert_eq!(extremes.most_path_to(2), Some(vec![0, 1, 2]));
    }

    #[test]
    fn unreachable_vertex_and_overflowing_detour_beside_shorter_valid_path() {
        // 0-1-2 has weight 10 (2 hops); 0-3-2 overflows u64 (2 * u64::MAX, 2 hops); 4 is isolated.
        let graph = Weighted::new(
            5,
            &[(0, 1, 5), (1, 2, 5), (0, 3, u64::MAX), (3, 2, u64::MAX)],
            false,
        );
        let paths = weighted_paths(&graph, 0);
        assert_eq!(paths.distance[2], 10);
        assert_eq!(paths.exact_distance(2), Some(10));
        assert_eq!(paths.path_to(2), Some(vec![0, 1, 2]));
        assert_eq!(paths.path_to(3), Some(vec![0, 3]));
        assert!(!paths.is_reachable(4));
        assert_eq!(paths.exact_distance(4), None);
        assert_eq!(paths.path_to(4), None);

        assert_eq!(
            exact_weighted_terminal_diameter(&graph, &[0, 1, 2]),
            WeightedTerminalPathBound::Diameter {
                diameter: 10,
                endpoints: (0, 2),
            }
        );
        assert_eq!(
            exact_weighted_terminal_diameter(&graph, &[0, 1, 2, 4]),
            WeightedTerminalPathBound::Unreachable { endpoints: (0, 4) }
        );

        let extremes = hop_layered_extremes(&graph, 0);
        assert_eq!(extremes.least[2], 10);
        assert_eq!(extremes.exact_least(2), Some(10));
        assert_eq!(extremes.exact_most(2), Some(2 * u128::from(u64::MAX)));
        assert_eq!(extremes.least_path_to(2), Some(vec![0, 1, 2]));
        assert_eq!(extremes.most_path_to(2), Some(vec![0, 3, 2]));
        assert_eq!(extremes.least_path_to(3), Some(vec![0, 3]));
        assert_eq!(extremes.exact_least(4), None);
        assert_eq!(extremes.exact_most(4), None);
        assert_eq!(extremes.least_path_to(4), None);
        assert_eq!(extremes.most_path_to(4), None);
    }

    #[test]
    fn sums_above_u64_max_preserve_exact_order_witnesses_and_out_of_range_diameter() {
        // 0-1-2 sums to u64::MAX + 1; 0-3-2 sums to 2 * u64::MAX.
        let graph = Weighted::new(
            4,
            &[
                (0, 1, u64::MAX),
                (1, 2, 1),
                (0, 3, u64::MAX),
                (3, 2, u64::MAX),
            ],
            false,
        );
        let paths = weighted_paths(&graph, 0);
        assert!(paths.is_reachable(2));
        assert_eq!(paths.exact_distance(2), Some(u128::from(u64::MAX) + 1));
        assert_eq!(paths.path_to(2), Some(vec![0, 1, 2]));

        let bound = exact_weighted_terminal_diameter(&graph, &[0, 1, 2]);
        assert_eq!(
            bound,
            WeightedTerminalPathBound::OutOfRange {
                diameter: u128::from(u64::MAX) + 1,
                endpoints: (0, 2),
            }
        );
        assert_eq!(
            serial_reference::exact_weighted_terminal_diameter_serial(&graph, &[0, 1, 2]),
            bound
        );
        assert!(!bound.within(u64::MAX));

        let extremes = hop_layered_extremes(&graph, 0);
        assert_eq!(extremes.exact_least(2), Some(u128::from(u64::MAX) + 1));
        assert_eq!(extremes.exact_most(2), Some(2 * u128::from(u64::MAX)));
        assert_eq!(extremes.least_path_to(2), Some(vec![0, 1, 2]));
        assert_eq!(extremes.most_path_to(2), Some(vec![0, 3, 2]));
    }
}
