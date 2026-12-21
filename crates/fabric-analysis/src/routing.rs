//! Routing policies for path, reachability and failure analysis (RT-ARCH-772,
//! RT-ARCH-751).
//!
//! [`RoutingPolicy::Any`] accepts every undirected graph path, which is what
//! the analyses did before routing policies existed. [`RoutingPolicy::ValleyFree`]
//! accepts only up/down paths over the persisted switch tier roles (leaf <
//! spine < core): a path may climb, then descend, and never climb again after
//! descending. Clos fabrics forward by destination this way (BGP/ECMP), so a
//! path that goes down into a leaf and back up to another spine (a valley) is
//! not a path real routing uses.
//!
//! The rules follow RT-ARCH-751's XIAO retest:
//! - A move between two switches of the same tier keeps the phase, whether it
//!   is a switch's internal forwarding or a cable between two same-tier
//!   switches (the XIAO Pico two-board leaf).
//! - An endpoint's first hop counts as up, whatever tier it attaches to (a
//!   management host on a spine port).
//! - Compute NICs are endpoints and never transit. Other vertices owned by a
//!   compute, GPU or NVSwitch device never transit either. Patch panel ports
//!   are passive and keep the phase.
//!
//! Up/down reachability is not transitive, so it cannot be summarized by
//! connected components. Callers count required pairs from per-source searches.

use std::collections::VecDeque;

use fabric_graph::{
    FabricGraph, FailureSet, GraphColumns, GraphError, HierarchyKind, NodeType, SwitchTierRole,
};
use roaring::RoaringBitmap;
use thiserror::Error;

use crate::reachability::{
    bfs_reachable_excluding, bfs_reachable_with_distances, exact_terminal_path_bound,
    ExactTerminalPathBound,
};

/// Which graph paths an analysis accepts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RoutingPolicy {
    /// Every undirected graph path.
    #[default]
    Any,
    /// Up/down (valley-free) paths over the persisted leaf/spine/core tiers.
    ValleyFree,
}

impl RoutingPolicy {
    /// Parse the CLI spelling (`any`, `valley-free`).
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "any" => Some(Self::Any),
            "valley-free" => Some(Self::ValleyFree),
            _ => None,
        }
    }

    /// CLI spelling of the policy.
    pub fn name(self) -> &'static str {
        match self {
            Self::Any => "any",
            Self::ValleyFree => "valley-free",
        }
    }
}

/// Exact longest shortest accepted path over every pair of a terminal set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LongestTerminalPath {
    /// Fewer than two terminals: no pair to measure.
    Empty,
    /// The longest shortest path, in graph-edge hops, and one pair at it.
    Longest {
        /// Graph-edge hops.
        hops: u32,
        /// A terminal pair at that distance.
        endpoints: (u32, u32),
    },
    /// A terminal pair has no accepted path.
    Unreachable {
        /// The unreachable pair.
        endpoints: (u32, u32),
    },
}

/// A graph cannot be analyzed under the requested policy.
#[derive(Debug, Error)]
pub enum RoutingError {
    /// A switch tier has a role with no up/down rank (for example a
    /// `processor` or `nvlink` tier with the Generic role).
    #[error(
        "switch tier '{tier}' has no leaf/spine/core role, so valley-free routing cannot rank it"
    )]
    UnrankedTier {
        /// Display name of the tier.
        tier: String,
    },
    /// A switch that owns graph vertices has no persisted tier. One template with
    /// [`untiered_forwarder_text`], the refusal for any part that forwards (RT-ARCH-993).
    #[error(
        "'{switch}' forwards but has no persisted tier, so valley-free routing cannot rank it"
    )]
    UntieredSwitch {
        /// Display label of the switch.
        switch: String,
    },
    /// The graph lacks the typed identity valley-free routing needs.
    #[error("valley-free routing needs typed tier identity: {0}")]
    MissingEvidence(#[from] GraphError),
    /// The graph lacks the persisted reachability scope that required-pair
    /// counts are defined by (RT-ARCH-763).
    #[error("required-pair analysis needs the persisted reachability scope: {0}")]
    MissingScope(GraphError),
}

const ENDPOINT: u8 = 0xF0;
const BLOCKED: u8 = 0xF1;
const PASSIVE: u8 = 0xF2;

const UP: usize = 0;
const DOWN: usize = 1;
/// Per vertex: 2 phases x 4 last-rank slots (none, leaf, spine, core).
const STATES_PER_VERTEX: usize = 8;

/// A graph classified for one routing policy.
pub struct RoutingView<'a, G = FabricGraph> {
    graph: &'a G,
    policy: RoutingPolicy,
    /// Valley-free only: per-vertex class (rank 0..=2, or ENDPOINT, BLOCKED,
    /// PASSIVE).
    class: Vec<u8>,
    /// The tie key of each directed hop (RT-ARCH-1029), built on the first single-path query: a
    /// tie between equal-length paths goes to the one whose hop keys are least from the source
    /// end, the order the term model's trace reproduces.
    rank: Option<std::sync::OnceLock<rustc_hash::FxHashMap<(u32, u32), u32>>>,
}

impl<'a> RoutingView<'a> {
    /// Classify `graph` for `policy`. `Any` needs no evidence.
    pub fn new(graph: &'a FabricGraph, policy: RoutingPolicy) -> Result<Self, RoutingError> {
        Self::with_order(graph, policy, Some(std::sync::OnceLock::new()))
    }
}

impl<'a> RoutingView<'a, GraphColumns> {
    /// Trace on admitted historical columns, sorting each visited adjacency
    /// row by the ordinary hop key instead of preparing a graph-wide rank.
    pub fn for_trace(graph: &'a GraphColumns, policy: RoutingPolicy) -> Result<Self, RoutingError> {
        Self::with_order(graph, policy, None)
    }
}

impl<'a, G: AsRef<GraphColumns>> RoutingView<'a, G> {
    fn with_order(
        graph: &'a G,
        policy: RoutingPolicy,
        rank: Option<std::sync::OnceLock<rustc_hash::FxHashMap<(u32, u32), u32>>>,
    ) -> Result<Self, RoutingError> {
        let class = match policy {
            RoutingPolicy::Any => Vec::new(),
            RoutingPolicy::ValleyFree => classify(graph.as_ref())?,
        };
        Ok(Self {
            graph,
            policy,
            class,
            rank,
        })
    }

    /// The valley-free class of every vertex (empty under the any-path policy): what a term's
    /// summary needs to carry the same rule (`valley_free_summary`).
    pub fn vertex_classes(&self) -> Vec<crate::valley_free_summary::VertexClass> {
        use crate::valley_free_summary::VertexClass;
        self.class
            .iter()
            .map(|&class| match class {
                ENDPOINT => VertexClass::Endpoint,
                BLOCKED => VertexClass::Blocked,
                PASSIVE => VertexClass::Passive,
                rank => VertexClass::Rank(rank),
            })
            .collect()
    }

    /// Every directed hop `(from, to, edge, key)` with its tie key: the position of the hop in
    /// the order of its own instance path under natural path order (RT-ARCH-1029). A cable's
    /// path is the least of its segment paths; a forwarding or internal-link edge's path is the
    /// path of the vertex it enters. Hops of equal path go by the path of the vertex entered and
    /// then the edge index. The term model ranks the same paths, so equal paths give equal ties.
    pub fn ranked_hops(&self) -> Vec<(u32, u32, u32, u32)> {
        let graph = self.graph.as_ref();
        let mut hops = Vec::new();
        for from in 0..graph.num_vertices() as u32 {
            for (to, edge) in graph.neighbors_with_edges(from) {
                hops.push((hop_key(graph, to, edge), from, to));
            }
        }
        hops.sort_by(|a, b| compare_hop_keys(a.0, b.0).then(a.1.cmp(&b.1)));
        hops.into_iter()
            .enumerate()
            .map(|(key, ((_, _, edge), from, to))| (from, to, edge, key as u32))
            .collect()
    }

    fn keys(&self) -> Option<&rustc_hash::FxHashMap<(u32, u32), u32>> {
        Some(self.rank.as_ref()?.get_or_init(|| {
            self.ranked_hops()
                .into_iter()
                .map(|(from, _, edge, key)| ((from, edge), key))
                .collect()
        }))
    }

    fn order(&self, source: u32, a: (u32, u32), b: (u32, u32)) -> std::cmp::Ordering {
        if let Some(keys) = self.keys() {
            return keys[&(source, a.1)].cmp(&keys[&(source, b.1)]);
        }
        let graph = self.graph.as_ref();
        compare_hop_keys(hop_key(graph, a.0, a.1), hop_key(graph, b.0, b.1))
    }

    /// The neighbors of `vertex` with their edges, by hop tie key.
    fn ordered_neighbors(&self, vertex: u32) -> Vec<(u32, u32)> {
        let mut out: Vec<_> = self.graph.as_ref().neighbors_with_edges(vertex).collect();
        out.sort_by(|&a, &b| self.order(vertex, a, b));
        out
    }

    /// The policy this view applies.
    pub fn policy(&self) -> RoutingPolicy {
        self.policy
    }

    /// The graph this view classifies.
    pub fn graph(&self) -> &'a G {
        self.graph
    }

    /// Shortest accepted path as `(from, to, edge index)` hops, or `None`.
    /// `source == target` gives an empty path.
    pub fn shortest_path(
        &self,
        source: u32,
        target: u32,
        failed: &FailureSet,
    ) -> Option<Vec<(u32, u32, u32)>> {
        if failed.is_vertex_failed(source) || failed.is_vertex_failed(target) {
            return None;
        }
        if source == target {
            return Some(Vec::new());
        }
        match self.policy {
            RoutingPolicy::Any => {
                any_shortest_path(self.graph.as_ref(), source, target, failed, |at| {
                    self.ordered_neighbors(at)
                })
            }
            RoutingPolicy::ValleyFree => {
                let search = self.search(source, Some(target), failed);
                let mut state = search.target_state?;
                let mut reversed = Vec::new();
                // Only the start state has no parent.
                while let Some((previous, edge)) = search.parent[state] {
                    reversed.push((
                        (previous / STATES_PER_VERTEX) as u32,
                        (state / STATES_PER_VERTEX) as u32,
                        edge,
                    ));
                    state = previous;
                }
                reversed.reverse();
                Some(reversed)
            }
        }
    }

    /// Every minimum-hop accepted path from `source` to `target`, at most `cap`, in the same
    /// directed hop-key order as [`Self::shortest_path`].
    ///
    /// Algorithm: a breadth-first layering from the source over (vertex, routing state) states,
    /// stopped at the layer where the target is first reached (distance D); then a backward pass
    /// over the visited states in reverse layer order marks the states from which a layer-D
    /// target state is reachable by distance-increasing steps; then a depth-first walk from the
    /// source that takes the marked successors in ascending hop-key order. Every branch of the walk
    /// ends at the target, so the walk costs at most `(cap + 1) * D` steps; the layering and
    /// the marking cost one pass over the states within D hops of the source. Collection stops
    /// at `cap + 1` paths: over `cap` the result is truncated and `complete` is false. The
    /// strands of one cable between the same two vertices count as one path, shown by its first
    /// hop in that order; paths through different cables are different paths.
    pub fn shortest_paths(
        &self,
        source: u32,
        target: u32,
        failed: &FailureSet,
        cap: usize,
    ) -> ShortestPaths {
        let none = ShortestPaths {
            paths: Vec::new(),
            complete: true,
        };
        if failed.is_vertex_failed(source) || failed.is_vertex_failed(target) {
            return none;
        }
        if source == target {
            return ShortestPaths {
                paths: vec![Vec::new()],
                complete: true,
            };
        }
        match self.policy {
            RoutingPolicy::Any => enumerate_shortest(
                source as usize,
                target,
                cap,
                |state| state as u32,
                |state, out| {
                    let vertex = state as u32;
                    for (neighbor, edge) in self.graph.as_ref().neighbors_with_edges(vertex) {
                        if failed.is_vertex_failed(neighbor) || failed.is_edge_failed(edge) {
                            continue;
                        }
                        out.push((neighbor as usize, edge));
                    }
                    self.collapse_strands(vertex, out);
                },
            ),
            RoutingPolicy::ValleyFree => {
                let start_last = match self.class[source as usize] {
                    ENDPOINT | BLOCKED | PASSIVE => 0,
                    rank => rank as usize + 1,
                };
                let start = source as usize * STATES_PER_VERTEX + UP * 4 + start_last;
                enumerate_shortest(
                    start,
                    target,
                    cap,
                    |state| (state / STATES_PER_VERTEX) as u32,
                    |state, out| {
                        let vertex = (state / STATES_PER_VERTEX) as u32;
                        if vertex != source && !self.transits(vertex) {
                            return;
                        }
                        let phase = (state % STATES_PER_VERTEX) / 4;
                        let last = state % 4;
                        for (neighbor, edge) in self.graph.as_ref().neighbors_with_edges(vertex) {
                            if failed.is_vertex_failed(neighbor) || failed.is_edge_failed(edge) {
                                continue;
                            }
                            let Some((next_phase, next_last)) = self.enter(phase, last, neighbor)
                            else {
                                continue;
                            };
                            out.push((
                                neighbor as usize * STATES_PER_VERTEX + next_phase * 4 + next_last,
                                edge,
                            ));
                        }
                        self.collapse_strands(vertex, out);
                    },
                )
            }
        }
    }

    /// Keep the first parallel edge to one next state for each cable, in directed hop-key order.
    /// The strands of one cable are one alternative. Two distinct cables are two alternatives.
    fn collapse_strands(&self, vertex: u32, out: &mut Vec<(usize, u32)>) {
        let entered = |state| match self.policy {
            RoutingPolicy::Any => state as u32,
            RoutingPolicy::ValleyFree => (state / STATES_PER_VERTEX) as u32,
        };
        out.sort_by(|&(a, edge_a), &(b, edge_b)| {
            self.order(vertex, (entered(a), edge_a), (entered(b), edge_b))
        });
        let mut seen = std::collections::HashSet::new();
        out.retain(|&(state, edge)| {
            match self.graph.as_ref().edge(edge).and_then(|e| e.cable_id()) {
                Some(cable) => seen.insert((state, cable)),
                None => true,
            }
        });
    }
}

impl RoutingView<'_> {
    /// Every vertex an accepted path from `source` reaches, `source` included.
    pub fn reachable_from(&self, source: u32, failed: &FailureSet) -> RoaringBitmap {
        match self.policy {
            RoutingPolicy::Any => bfs_reachable_excluding(self.graph, source, failed).reachable,
            RoutingPolicy::ValleyFree => {
                if failed.is_vertex_failed(source) {
                    return RoaringBitmap::new();
                }
                self.search(source, None, failed).reached
            }
        }
    }

    /// Accepted-path hop distance from `source` to every vertex; `u32::MAX`
    /// for unreachable vertices.
    pub fn distances_from(&self, source: u32, failed: &FailureSet) -> Vec<u32> {
        match self.policy {
            RoutingPolicy::Any => bfs_reachable_with_distances(self.graph, source, failed)
                .distances
                .unwrap_or_else(|| vec![u32::MAX; self.graph.num_vertices() as usize]),
            RoutingPolicy::ValleyFree => {
                let mut distances = vec![u32::MAX; self.graph.num_vertices() as usize];
                if failed.is_vertex_failed(source) {
                    return distances;
                }
                let search = self.search(source, None, failed);
                for (vertex, distance) in search.distance.iter().enumerate() {
                    distances[vertex] = *distance;
                }
                distances
            }
        }
    }

    /// Check that every pair in `terminals` has an accepted shortest path of
    /// at most `max_hops` graph edges.
    ///
    /// `Any` is [`exact_terminal_path_bound`], whose eccentricity certificates
    /// rest on the triangle inequality. Valley-free distances do not satisfy
    /// it, so `ValleyFree` runs an exact search from every terminal and stops
    /// at the first pair that is unreachable or over the bound.
    pub fn terminal_path_bound(&self, terminals: &[u32], max_hops: u32) -> ExactTerminalPathBound {
        if self.policy == RoutingPolicy::Any {
            return exact_terminal_path_bound(self.graph, terminals, max_hops);
        }
        let Some(&first) = terminals.first() else {
            return ExactTerminalPathBound::Empty;
        };
        if let Some(&terminal) = terminals
            .iter()
            .find(|&&terminal| terminal as u64 >= self.graph.num_vertices())
        {
            return ExactTerminalPathBound::InvalidTerminal { terminal };
        }
        let failed = FailureSet::new();
        let mut diameter = 0;
        let mut endpoints = (first, first);
        for (position, &source) in terminals.iter().enumerate() {
            let distances = self.distances_from(source, &failed);
            for &target in &terminals[position + 1..] {
                let distance = distances[target as usize];
                if distance == u32::MAX {
                    return ExactTerminalPathBound::Unreachable {
                        endpoints: (source, target),
                    };
                }
                if distance > max_hops {
                    return ExactTerminalPathBound::Exceeded {
                        distance,
                        endpoints: (source, target),
                    };
                }
                if distance > diameter {
                    diameter = distance;
                    endpoints = (source, target);
                }
            }
        }
        ExactTerminalPathBound::Within {
            diameter,
            endpoints,
        }
    }

    /// Exact longest shortest accepted path over every pair in `terminals`.
    pub fn longest_terminal_path(&self, terminals: &[u32]) -> LongestTerminalPath {
        if terminals.len() < 2 {
            return LongestTerminalPath::Empty;
        }
        // Any: tighten the certified bound until it is exact. `proven` is the
        // largest exact pair distance any round has measured (a WithinBound
        // lower bound or an Exceeded witness), and the bound asked for next is
        // never below it. Each round either certifies `proven` as the diameter
        // or returns a witness above it, so `proven` strictly grows until the
        // search ends.
        let mut proven = 0;
        let mut proven_endpoints = (terminals[0], terminals[0]);
        let mut max_hops = u32::MAX - 1;
        loop {
            match self.terminal_path_bound(terminals, max_hops) {
                ExactTerminalPathBound::Within {
                    diameter,
                    endpoints,
                } => {
                    return LongestTerminalPath::Longest {
                        hops: diameter,
                        endpoints,
                    }
                }
                ExactTerminalPathBound::WithinBound {
                    observed_lower_bound,
                    certified_upper_bound,
                    endpoints,
                } => {
                    if observed_lower_bound > proven {
                        proven = observed_lower_bound;
                        proven_endpoints = endpoints;
                    }
                    if certified_upper_bound <= proven {
                        return LongestTerminalPath::Longest {
                            hops: proven,
                            endpoints: proven_endpoints,
                        };
                    }
                    max_hops = proven;
                }
                ExactTerminalPathBound::Exceeded {
                    distance,
                    endpoints,
                } => {
                    if distance > proven {
                        proven = distance;
                        proven_endpoints = endpoints;
                    }
                    max_hops = proven;
                }
                ExactTerminalPathBound::Unreachable { endpoints } => {
                    return LongestTerminalPath::Unreachable { endpoints }
                }
                ExactTerminalPathBound::Empty | ExactTerminalPathBound::InvalidTerminal { .. } => {
                    return LongestTerminalPath::Empty
                }
            }
        }
    }
}

impl<G: AsRef<GraphColumns>> RoutingView<'_, G> {
    /// Whether a non-source vertex may be left again (transit). Endpoints and
    /// blocked vertices are reached but never transit.
    fn transits(&self, vertex: u32) -> bool {
        let class = self.class[vertex as usize];
        class != ENDPOINT && class != BLOCKED
    }

    /// Phase and last-rank slot after entering `vertex`, or `None` when the
    /// move is a valley (climbing after descending).
    fn enter(&self, phase: usize, last: usize, vertex: u32) -> Option<(usize, usize)> {
        match self.class[vertex as usize] {
            ENDPOINT | BLOCKED | PASSIVE => Some((phase, last)),
            rank => {
                let slot = rank as usize + 1;
                if last == 0 {
                    // An endpoint's first ranked hop counts as up.
                    Some((UP, slot))
                } else if slot > last {
                    (phase == UP).then_some((UP, slot))
                } else if slot < last {
                    Some((DOWN, slot))
                } else {
                    Some((phase, slot))
                }
            }
        }
    }

    /// Breadth-first search over (vertex, phase, last rank) states.
    fn search(&self, source: u32, target: Option<u32>, failed: &FailureSet) -> Search {
        let vertices = self.graph.as_ref().num_vertices() as usize;
        let mut parent = vec![None::<(usize, u32)>; vertices * STATES_PER_VERTEX];
        let mut seen = vec![false; vertices * STATES_PER_VERTEX];
        let mut distance = vec![u32::MAX; vertices];
        let mut state_distance = vec![u32::MAX; vertices * STATES_PER_VERTEX];
        let mut reached = RoaringBitmap::new();
        let mut queue = VecDeque::new();

        let start_last = match self.class[source as usize] {
            ENDPOINT | BLOCKED | PASSIVE => 0,
            rank => rank as usize + 1,
        };
        let start = source as usize * STATES_PER_VERTEX + UP * 4 + start_last;
        seen[start] = true;
        state_distance[start] = 0;
        distance[source as usize] = 0;
        reached.insert(source);
        queue.push_back(start);

        while let Some(state) = queue.pop_front() {
            let vertex = (state / STATES_PER_VERTEX) as u32;
            if vertex != source && !self.transits(vertex) {
                continue;
            }
            let phase = (state % STATES_PER_VERTEX) / 4;
            let last = state % 4;
            let neighbors: Vec<(u32, u32)> = if target.is_some() {
                self.ordered_neighbors(vertex)
            } else {
                self.graph.as_ref().neighbors_with_edges(vertex).collect()
            };
            for (neighbor, edge) in neighbors {
                if failed.is_vertex_failed(neighbor) || failed.is_edge_failed(edge) {
                    continue;
                }
                let Some((next_phase, next_last)) = self.enter(phase, last, neighbor) else {
                    continue;
                };
                let next = neighbor as usize * STATES_PER_VERTEX + next_phase * 4 + next_last;
                if seen[next] {
                    continue;
                }
                seen[next] = true;
                parent[next] = Some((state, edge));
                state_distance[next] = state_distance[state] + 1;
                if distance[neighbor as usize] == u32::MAX {
                    distance[neighbor as usize] = state_distance[next];
                }
                reached.insert(neighbor);
                if Some(neighbor) == target {
                    return Search {
                        parent,
                        distance,
                        reached,
                        target_state: Some(next),
                    };
                }
                queue.push_back(next);
            }
        }
        Search {
            parent,
            distance,
            reached,
            target_state: None,
        }
    }
}

/// The minimum-hop paths of a [`RoutingView::shortest_paths`] query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortestPaths {
    /// `(from, to, edge index)` hops of each path, in lexicographic order of the edge indices;
    /// at most the cap. Empty when no accepted path exists.
    pub paths: Vec<Vec<(u32, u32, u32)>>,
    /// False when more paths exist than the cap: `paths` holds the first `cap`.
    pub complete: bool,
}

/// Layered enumeration over an abstract state graph (see [`RoutingView::shortest_paths`]).
/// `vertex_of` maps a state to its graph vertex; `successors` pushes `(next state, edge)` in hop-key order.
fn enumerate_shortest(
    start: usize,
    target: u32,
    cap: usize,
    vertex_of: impl Fn(usize) -> u32,
    successors: impl Fn(usize, &mut Vec<(usize, u32)>),
) -> ShortestPaths {
    use std::collections::HashMap;
    let mut dist: HashMap<usize, u32> = HashMap::new();
    let mut order: Vec<usize> = vec![start];
    dist.insert(start, 0);
    let mut found_at: Option<u32> = None;
    let mut next = Vec::new();
    let mut head = 0;
    while head < order.len() {
        let state = order[head];
        head += 1;
        let d = dist[&state];
        if found_at.is_some_and(|limit| d >= limit) {
            break;
        }
        next.clear();
        successors(state, &mut next);
        for &(to, _) in &next {
            if dist.contains_key(&to) {
                continue;
            }
            dist.insert(to, d + 1);
            if vertex_of(to) == target && found_at.is_none() {
                found_at = Some(d + 1);
            }
            order.push(to);
        }
    }
    let Some(limit) = found_at else {
        return ShortestPaths {
            paths: Vec::new(),
            complete: true,
        };
    };
    // Backward pass: a state is good when a layer-`limit` target state follows it.
    let mut good: std::collections::HashSet<usize> = std::collections::HashSet::new();
    for &state in order.iter().rev() {
        let d = dist[&state];
        if d > limit {
            continue;
        }
        if d == limit {
            if vertex_of(state) == target {
                good.insert(state);
            }
            continue;
        }
        next.clear();
        successors(state, &mut next);
        if next
            .iter()
            .any(|(to, _)| dist.get(to) == Some(&(d + 1)) && good.contains(to))
        {
            good.insert(state);
        }
    }
    // Take branches in hop-key order by popping them from a reversed list.
    let mut paths: Vec<Vec<(u32, u32, u32)>> = Vec::new();
    let mut complete = true;
    let mut stack: Vec<(usize, Vec<(usize, u32)>)> = Vec::new();
    let mut hops: Vec<(u32, u32, u32)> = Vec::new();
    let branches = |state: usize, scratch: &mut Vec<(usize, u32)>| -> Vec<(usize, u32)> {
        scratch.clear();
        successors(state, scratch);
        let d = dist[&state];
        scratch
            .iter()
            .rev()
            .copied()
            .filter(|(to, _)| dist.get(to) == Some(&(d + 1)) && good.contains(to))
            .collect()
    };
    stack.push((start, branches(start, &mut next)));
    while let Some((state, pending)) = stack.last_mut() {
        let state = *state;
        match pending.pop() {
            None => {
                stack.pop();
                hops.pop();
            }
            Some((to, edge)) => {
                hops.push((vertex_of(state), vertex_of(to), edge));
                if dist[&to] == limit {
                    if paths.len() == cap {
                        complete = false;
                        break;
                    }
                    paths.push(hops.clone());
                    hops.pop();
                } else {
                    let kept = branches(to, &mut next);
                    stack.push((to, kept));
                }
            }
        }
    }
    ShortestPaths { paths, complete }
}

struct Search {
    parent: Vec<Option<(usize, u32)>>,
    distance: Vec<u32>,
    reached: RoaringBitmap,
    target_state: Option<usize>,
}

fn classify(graph: &GraphColumns) -> Result<Vec<u8>, RoutingError> {
    let tiers = graph.switch_tiers()?;
    let mut class = Vec::with_capacity(graph.num_vertices() as usize);
    for index in 0..graph.num_vertices() as u32 {
        let vertex = graph
            .vertex(index)
            .expect("vertex index below the vertex count");
        if vertex.node_type() == NodeType::ComputeNic {
            class.push(ENDPOINT);
            continue;
        }
        let owner = vertex.parent_device()?;
        if owner.is_conductor() {
            // A conductor is a connection, crossed as a cable is (RT-ARCH-996), unless a device
            // that encloses it ends traffic: a host is no transit through its own wiring.
            let mut enclosing = owner.parent();
            let mut blocked = false;
            while let Some(node) = enclosing {
                blocked |= node.kind().blocks_transit();
                enclosing = node.parent();
            }
            class.push(if blocked { BLOCKED } else { PASSIVE });
            continue;
        }
        class.push(match owner.kind() {
            HierarchyKind::Switch => {
                let ordinal =
                    owner
                        .switch_tier_ordinal()
                        .ok_or_else(|| RoutingError::UntieredSwitch {
                            switch: owner.label().to_string(),
                        })?;
                let tier = tiers.get(ordinal as usize).ok_or_else(|| {
                    RoutingError::MissingEvidence(GraphError::InvalidFormat(format!(
                        "switch tier {ordinal} is outside the tier table"
                    )))
                })?;
                match tier.role {
                    SwitchTierRole::Leaf => 0,
                    SwitchTierRole::Spine => 1,
                    SwitchTierRole::Core => 2,
                    SwitchTierRole::Generic => {
                        return Err(RoutingError::UnrankedTier {
                            tier: tier.name.to_string(),
                        })
                    }
                }
            }
            HierarchyKind::PatchPanel => PASSIVE,
            // A chip of a composite switch (RT-ARCH-1003) is part of its switch: it takes the
            // rank of the enclosing switch when that switch has a leaf, spine or core tier, so a
            // move between the chips of one switch is a move inside it. Any other part is not
            // transit (an NVLink chip's switch has no ranked tier).
            _ => match enclosing_ranked_tier(&owner, &tiers) {
                Some(rank) => rank,
                None => BLOCKED,
            },
        });
    }
    Ok(class)
}

/// The rank (0 leaf, 1 spine, 2 core) of the nearest switch that encloses `part`, when it has a
/// ranked persisted tier (RT-ARCH-1003: the chips of a composite switch carry the switch's tier,
/// read here and stored nowhere).
fn enclosing_ranked_tier(
    part: &fabric_graph::HierarchyNodeRef<'_>,
    tiers: &[fabric_graph::identity::SwitchTierRef<'_>],
) -> Option<u8> {
    let mut at = part.parent();
    while let Some(node) = at {
        if node.kind() == HierarchyKind::Switch {
            let tier = tiers.get(node.switch_tier_ordinal()? as usize)?;
            return match tier.role {
                SwitchTierRole::Leaf => Some(0),
                SwitchTierRole::Spine => Some(1),
                SwitchTierRole::Core => Some(2),
                SwitchTierRole::Generic => None,
            };
        }
        at = node.parent();
    }
    None
}

/// The refusal text for a part that forwards and has no persisted tier: the one template of
/// [`RoutingError::UntieredSwitch`] and of the valley-free no-path explanation (RT-ARCH-993).
pub(crate) fn untiered_forwarder_text(part: &str) -> String {
    format!("'{part}' forwards but has no persisted tier, so valley-free routing cannot rank it")
}

/// The first part on an any-path route from `source` to `target` that forwards (it owns a
/// forwarding-hub vertex, a typed flag of the vertex kind) and has no persisted tier, by the
/// part's label. Valley-free routing cannot rank such a part, so it never crosses it.
pub(crate) fn first_untiered_forwarder(
    graph: &GraphColumns,
    source: u32,
    target: u32,
) -> Option<String> {
    let route = any_shortest_path(graph, source, target, &FailureSet::new(), |at| {
        graph.neighbors_with_edges(at).collect()
    })?;
    route.iter().find_map(|&(_, vertex, _)| {
        let vertex = graph.vertex(vertex)?;
        if !vertex.is_forwarding_hub() {
            return None;
        }
        let owner = vertex.parent_device().ok()?;
        // A conductor is a connection, crossed as a cable is (RT-ARCH-996), not a part to rank.
        (!owner.is_conductor()
            && owner.switch_tier_ordinal().is_none()
            && !has_ranked_switch_above(&owner))
        .then(|| owner.label().to_string())
    })
}

/// Whether a switch with a persisted tier encloses `part` (a chip of a composite switch).
fn has_ranked_switch_above(part: &fabric_graph::HierarchyNodeRef<'_>) -> bool {
    let mut at = part.parent();
    while let Some(node) = at {
        if node.kind() == HierarchyKind::Switch {
            return node.switch_tier_ordinal().is_some();
        }
        at = node.parent();
    }
    false
}

fn hop_key(graph: &GraphColumns, entered: u32, ordinal: u32) -> (&str, &str, u32) {
    let entered = graph.vertex(entered).map_or("", |vertex| vertex.path());
    let cable = graph
        .edge(ordinal)
        .and_then(|edge| edge.attrs_ref())
        .and_then(|attrs| fabric_model::path_order::least_path(attrs.segment_cable_names))
        .unwrap_or(entered);
    (cable, entered, ordinal)
}

fn compare_hop_keys(a: (&str, &str, u32), b: (&str, &str, u32)) -> std::cmp::Ordering {
    fabric_model::path_order::compare_paths(a.0, b.0)
        .then_with(|| fabric_model::path_order::compare_paths(a.1, b.1))
        .then(a.2.cmp(&b.2))
}

/// Plain undirected BFS shortest path (the `Any` policy).
fn any_shortest_path(
    graph: &GraphColumns,
    source: u32,
    target: u32,
    failed: &FailureSet,
    neighbors_of: impl Fn(u32) -> Vec<(u32, u32)>,
) -> Option<Vec<(u32, u32, u32)>> {
    let num_vertices = graph.num_vertices() as usize;
    let mut visited = vec![false; num_vertices];
    let mut previous = vec![None::<(u32, u32)>; num_vertices]; // vertex -> (previous vertex, edge)
    let mut queue = VecDeque::new();

    visited[source as usize] = true;
    queue.push_back(source);

    let mut found = false;
    'search: while let Some(vertex) = queue.pop_front() {
        for (neighbor, edge_index) in neighbors_of(vertex) {
            if failed.is_vertex_failed(neighbor)
                || failed.is_edge_failed(edge_index)
                || visited[neighbor as usize]
            {
                continue;
            }

            visited[neighbor as usize] = true;
            previous[neighbor as usize] = Some((vertex, edge_index));

            if neighbor == target {
                found = true;
                break 'search;
            }

            queue.push_back(neighbor);
        }
    }

    if !found {
        return None;
    }

    let mut reversed = Vec::new();
    let mut current = target;
    while current != source {
        let (prev, edge_index) = previous[current as usize]?;
        reversed.push((prev, current, edge_index));
        current = prev;
    }
    reversed.reverse();
    Some(reversed)
}
