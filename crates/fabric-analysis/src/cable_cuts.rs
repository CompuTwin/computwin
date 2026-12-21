//! Cable-level cut analysis (RT-ARCH-772).
//!
//! GraphIR lowers a cable to one edge per strand and a switch to ports joined
//! through a crossbar by internal forwarding edges. Counting graph edges
//! therefore overstates redundancy by the strand count and finds "bridges" on
//! crossbar forwarding instead of on cables.
//!
//! [`CableGraph`] contracts every internal forwarding edge (a switch and its
//! ports become one node) and makes one unit per cable route (every strand of
//! one cable identity) and one per internal link. Cuts and bridges are then
//! counted in units, so a cable is cut whole or not at all.
//!
//! A unit may join more than two contracted nodes (a breakout); it is modeled
//! as an auxiliary node, so one unit carries at most one unit of flow and its
//! removal is a vertex removal. Shared trunk, breakout and assembly segments
//! that carry several routes are counted, not cut-analyzed: shared-risk cuts
//! belong to RT-ARCH-742.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

mod neighborhood;
pub use neighborhood::{cable_connectivity_from_neighbors, CableNeighborhood};

use fabric_graph::{CableId, EdgeRelation, FabricGraph, GraphError};
use thiserror::Error;

/// A cable-level analysis could not be built or answered.
#[derive(Debug, Error)]
pub enum CableCutError {
    /// Both endpoints contract to the same node (one device, or a vertex
    /// queried against itself): no cable separates them.
    #[error("both endpoints belong to one contracted device; no cable separates them")]
    SameEndpoint,
    /// A queried vertex index is outside the graph.
    #[error("vertex index {0} is outside the graph")]
    VertexOutOfBounds(u32),
    /// The graph lacks the typed evidence the analysis needs.
    #[error(transparent)]
    Graph(#[from] GraphError),
}

/// What a cable bridge separates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CableBridgeKind {
    /// Both sides contain switch- or NVSwitch-owned vertices: one cable
    /// splits the fabric.
    Fabric,
    /// One side has no switch: a single-homed endpoint's attachment.
    EndpointAttachment,
}

/// One cable or internal link whose loss disconnects the graph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CableBridge {
    /// Public cable segment names, or the internal link identity.
    pub label: String,
    /// What the unit separates.
    pub kind: CableBridgeKind,
    /// Required in-domain compute pairs (persisted reachability domains)
    /// whose endpoints both survive but are disconnected by losing the unit.
    pub lost_required_pairs: u64,
    /// The same pairs by reachability domain: `(domain index, pairs)` for each domain that loses
    /// at least one, in domain order. The pairs sum to `lost_required_pairs`.
    pub lost_pairs_by_domain: Vec<(u32, u64)>,
    /// The unit's index, for [`CableGraph::member_parts_without`].
    pub unit: usize,
}

/// The cable-disjoint path count between two endpoints and one minimum cut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CableCut {
    /// Number of cable-disjoint paths (the minimum number of units to cut).
    pub count: u32,
    /// Labels of one minimum cut, sorted.
    pub cut: Vec<String>,
}

struct Unit {
    label: String,
    /// Distinct contracted nodes the unit joins (at least two).
    nodes: Vec<usize>,
}

/// GraphIR contracted over internal forwarding, with one unit per cable route
/// and internal link.
pub struct CableGraph {
    node_of_vertex: Vec<usize>,
    node_count: usize,
    node_has_switch: Vec<bool>,
    /// (contracted node, reachability domain) of every domain member vertex.
    members: Vec<(usize, u32)>,
    /// The vertex of each entry of `members`, in the same order.
    member_vertices: Vec<u32>,
    domain_count: usize,
    units: Vec<Unit>,
    shared_segments: usize,
}

impl CableGraph {
    /// Contract `graph`. Needs typed vertex ownership.
    pub fn new(graph: &FabricGraph) -> Result<Self, CableCutError> {
        let vertices = graph.num_vertices() as usize;
        let mut parent = (0..vertices).collect::<Vec<_>>();
        fn find(parent: &mut [usize], mut x: usize) -> usize {
            while parent[x] != x {
                parent[x] = parent[parent[x]];
                x = parent[x];
            }
            x
        }
        let mut endpoints = Vec::new();
        for edge in graph.edges() {
            let (a, b) = edge
                .endpoints()
                .map(|(a, b)| (a.index() as usize, b.index() as usize))
                .ok_or_else(|| {
                    GraphError::InvalidFormat(format!(
                        "edge {} has no resolvable endpoints",
                        edge.id()
                    ))
                })?;
            if let EdgeRelation::InternalForwarding { .. } = edge.relation() {
                let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
                if ra != rb {
                    parent[ra] = rb;
                }
            }
            endpoints.push((a, b));
        }
        let mut node_by_root = HashMap::new();
        let mut node_of_vertex = vec![0; vertices];
        for vertex in 0..vertices {
            let root = find(&mut parent, vertex);
            let next = node_by_root.len();
            node_of_vertex[vertex] = *node_by_root.entry(root).or_insert(next);
        }
        let node_count = node_by_root.len();
        let mut node_has_switch = vec![false; node_count];
        for vertex in graph.vertices() {
            if vertex.parent_device()?.kind().is_switching() {
                node_has_switch[node_of_vertex[vertex.index() as usize]] = true;
            }
        }

        let scope = graph.reachability_scope()?;
        let domain_count = scope.domain_count();
        let members = (0..vertices as u32)
            .filter_map(|vertex| {
                scope
                    .domain_of(vertex)
                    .map(|domain| (node_of_vertex[vertex as usize], domain))
            })
            .collect();
        let member_vertices = (0..vertices as u32)
            .filter(|&vertex| scope.domain_of(vertex).is_some())
            .collect();

        // Cable routes keyed by cable identity, internal links per edge.
        let mut cables = BTreeMap::<CableId, (String, BTreeSet<usize>)>::new();
        let mut routes_by_segment = BTreeMap::<String, BTreeSet<CableId>>::new();
        let mut units = Vec::new();
        for (edge, &(a, b)) in graph.edges().zip(&endpoints) {
            let (na, nb) = (node_of_vertex[a], node_of_vertex[b]);
            match edge.relation() {
                EdgeRelation::InternalForwarding { .. } => {}
                EdgeRelation::InternalLink { identity, .. } => {
                    if na != nb {
                        units.push(Unit {
                            label: identity,
                            nodes: vec![na, nb],
                        });
                    }
                }
                EdgeRelation::PhysicalCable => {
                    let attrs = edge.attrs_ref().ok_or_else(|| {
                        GraphError::InvalidFormat(format!(
                            "physical cable edge {} has no cable attributes",
                            edge.id()
                        ))
                    })?;
                    for segment in attrs.segment_cable_names {
                        routes_by_segment
                            .entry(segment.clone())
                            .or_default()
                            .insert(attrs.cable_id);
                    }
                    let entry = cables.entry(attrs.cable_id).or_insert_with(|| {
                        let label = if attrs.segment_cable_names.is_empty() {
                            attrs
                                .cable_name
                                .map(str::to_string)
                                .unwrap_or_else(|| attrs.cable_id.to_string())
                        } else {
                            let mut names = attrs.segment_cable_names.to_vec();
                            names.sort();
                            names.join(" -> ")
                        };
                        (label, BTreeSet::new())
                    });
                    entry.1.insert(na);
                    entry.1.insert(nb);
                }
            }
        }
        for (label, nodes) in cables.into_values() {
            if nodes.len() >= 2 {
                units.push(Unit {
                    label,
                    nodes: nodes.into_iter().collect(),
                });
            }
        }
        let shared_segments = routes_by_segment
            .values()
            .filter(|routes| routes.len() > 1)
            .count();
        Ok(Self {
            node_of_vertex,
            node_count,
            node_has_switch,
            members,
            member_vertices,
            domain_count,
            units,
            shared_segments,
        })
    }

    /// A graph given as its contraction (RT-ARCH-814 step 7m, the islands of a unit): `node_count`
    /// contracted nodes, which of them hold a switching part, and the units as a label and the
    /// nodes each joins. It has no reachability-domain member and no vertex, so
    /// [`cable_bridges`] counts its bridges that separate two switching parts and
    /// [`CableGraph::member_parts_without`] has nothing to list. A unit that joins fewer than two
    /// distinct nodes is no unit and is dropped, as [`CableGraph::new`] drops it.
    pub fn from_parts(
        node_count: usize,
        node_has_switch: Vec<bool>,
        units: Vec<(String, Vec<usize>)>,
    ) -> Self {
        assert_eq!(node_has_switch.len(), node_count, "one flag per node");
        Self::from_contracted(node_has_switch, units, Vec::new(), 0, 0)
    }

    /// Use the same cable-cut kernel when the caller already has contracted incidence rows.
    /// Members name their contracted node and reachability domain, one entry per terminal.
    /// Used for bridge analysis when there is no source vertex index.
    pub fn from_contracted(
        node_has_switch: Vec<bool>,
        units: Vec<(String, Vec<usize>)>,
        members: Vec<(usize, u32)>,
        domain_count: usize,
        shared_segments: usize,
    ) -> Self {
        let node_count = node_has_switch.len();
        assert!(
            members
                .iter()
                .all(|&(node, domain)| node < node_count && (domain as usize) < domain_count),
            "each member names a node and a domain of the graph"
        );
        let units = units
            .into_iter()
            .filter_map(|(label, mut nodes)| {
                nodes.sort_unstable();
                nodes.dedup();
                assert!(
                    nodes.last().is_none_or(|&last| last < node_count),
                    "a unit joins a node the graph has"
                );
                (nodes.len() >= 2).then_some(Unit { label, nodes })
            })
            .collect();
        Self {
            node_of_vertex: Vec::new(),
            node_count,
            node_has_switch,
            members,
            member_vertices: Vec::new(),
            domain_count,
            units,
            shared_segments,
        }
    }

    /// Number of public cable segments that carry more than one route. Their
    /// shared-risk cuts are not counted (RT-ARCH-742).
    pub fn shared_segment_count(&self) -> usize {
        self.shared_segments
    }

    /// The reachability-domain member vertices of each part that removing unit `unit` leaves
    /// apart: one list per distinct connected part the unit joined, members of every domain in
    /// vertex order. A unit that is not a bridge leaves one part.
    pub fn member_parts_without(&self, unit: usize) -> Vec<Vec<u32>> {
        let Some(removed) = self.units.get(unit) else {
            return Vec::new();
        };
        let mut incident = vec![Vec::new(); self.node_count];
        for (index, other) in self.units.iter().enumerate() {
            if index == unit {
                continue;
            }
            for &node in &other.nodes {
                incident[node].push(index);
            }
        }
        let mut part_of = vec![usize::MAX; self.node_count];
        let mut parts = 0;
        for &start in &removed.nodes {
            if part_of[start] != usize::MAX {
                continue;
            }
            let mut stack = vec![start];
            part_of[start] = parts;
            while let Some(node) = stack.pop() {
                for &index in &incident[node] {
                    for &next in &self.units[index].nodes {
                        if part_of[next] == usize::MAX {
                            part_of[next] = parts;
                            stack.push(next);
                        }
                    }
                }
            }
            parts += 1;
        }
        let mut lists = vec![Vec::new(); parts];
        for (&(node, _), &vertex) in self.members.iter().zip(&self.member_vertices) {
            if part_of[node] != usize::MAX {
                lists[part_of[node]].push(vertex);
            }
        }
        lists
    }

    /// Number of cut units (cable routes and internal links).
    pub fn unit_count(&self) -> usize {
        self.units.len()
    }

    fn node(&self, vertex: u32) -> Result<usize, CableCutError> {
        self.node_of_vertex
            .get(vertex as usize)
            .copied()
            .ok_or(CableCutError::VertexOutOfBounds(vertex))
    }
}

/// Count cable-disjoint paths between two vertices and give one minimum cut.
pub fn cable_connectivity(
    cables: &CableGraph,
    source: u32,
    target: u32,
) -> Result<CableCut, CableCutError> {
    let (s, t) = (cables.node(source)?, cables.node(target)?);
    if s == t {
        return Err(CableCutError::SameEndpoint);
    }
    // Flow network: contracted nodes, then for unit u nodes in(u), out(u).
    let unit_in = |u: usize| cables.node_count + 2 * u;
    let unit_out = |u: usize| cables.node_count + 2 * u + 1;
    let size = cables.node_count + 2 * cables.units.len();
    let mut network = FlowNetwork::new(size);
    let unbounded = cables.units.len() as u32 + 1;
    for (u, unit) in cables.units.iter().enumerate() {
        network.add_arc(unit_in(u), unit_out(u), 1);
        for &node in &unit.nodes {
            network.add_arc(node, unit_in(u), unbounded);
            network.add_arc(unit_out(u), node, unbounded);
        }
    }
    let (count, reachable) = network
        .max_flow_with(s, t, |_, _| Some(()))
        .expect("the materialized flow network is complete");
    let mut cut = cables
        .units
        .iter()
        .enumerate()
        .filter(|&(u, _)| reachable[unit_in(u)] && !reachable[unit_out(u)])
        .map(|(_, unit)| unit.label.clone())
        .collect::<Vec<_>>();
    cut.sort();
    Ok(CableCut { count, cut })
}

/// Every unit whose loss disconnects the contracted graph, with the required
/// compute pairs it disconnects. Fabric bridges come first; each group sorts
/// by required pairs lost (most first), then label.
pub fn cable_bridges(cables: &CableGraph) -> Vec<CableBridge> {
    // Bipartite graph: contracted nodes, then one auxiliary node per unit.
    // A unit is a bridge exactly when its auxiliary node is an articulation
    // point; parallel units give alternate paths and are never bridges.
    let n = cables.node_count;
    let size = n + cables.units.len();
    let mut adjacency = vec![Vec::new(); size];
    for (u, unit) in cables.units.iter().enumerate() {
        for &node in &unit.nodes {
            adjacency[node].push(n + u);
            adjacency[n + u].push(node);
        }
    }
    let switches = |v: usize| u64::from(v < n && cables.node_has_switch[v]);
    // Reachability endpoints (members of a persisted domain) per contracted node.
    let mut node_endpoints = vec![0u64; n];
    for &(node, _) in &cables.members {
        node_endpoints[node] += 1;
    }
    let endpoints = |v: usize| if v < n { node_endpoints[v] } else { 0 };

    let mut disc = vec![u32::MAX; size];
    let mut low = vec![0u32; size];
    let mut switch_count = vec![0u64; size];
    let mut endpoint_count = vec![0u64; size];
    // For each auxiliary node: switch and endpoint counts of the subtrees it separates.
    let mut separated = vec![Vec::<(u64, u64)>::new(); size];
    // For each auxiliary node: the DFS children whose subtrees it separates.
    let mut separated_children = vec![Vec::<usize>::new(); size];
    // Highest discovery time inside each DFS subtree: a subtree is the
    // discovery-time interval [disc, last].
    let mut last = vec![0u32; size];
    let mut component_switches = vec![0u64; size];
    let mut component_endpoints = vec![0u64; size];
    let mut component_root = vec![usize::MAX; size];
    let mut timer = 0u32;
    for root in 0..size {
        if disc[root] != u32::MAX {
            continue;
        }
        let mut visited = Vec::new();
        // (vertex, parent, next neighbor position)
        let mut stack = vec![(root, usize::MAX, 0usize)];
        disc[root] = timer;
        low[root] = timer;
        timer += 1;
        switch_count[root] = switches(root);
        endpoint_count[root] = endpoints(root);
        visited.push(root);
        while let Some(&mut (v, parent, ref mut next)) = stack.last_mut() {
            if let Some(&w) = adjacency[v].get(*next) {
                *next += 1;
                if disc[w] == u32::MAX {
                    disc[w] = timer;
                    low[w] = timer;
                    timer += 1;
                    switch_count[w] = switches(w);
                    endpoint_count[w] = endpoints(w);
                    visited.push(w);
                    stack.push((w, v, 0));
                } else if w != parent {
                    low[v] = low[v].min(disc[w]);
                }
            } else {
                stack.pop();
                last[v] = timer - 1;
                if parent != usize::MAX {
                    low[parent] = low[parent].min(low[v]);
                    switch_count[parent] += switch_count[v];
                    endpoint_count[parent] += endpoint_count[v];
                    if low[v] >= disc[parent] {
                        separated[parent].push((switch_count[v], endpoint_count[v]));
                        separated_children[parent].push(v);
                    }
                }
            }
        }
        for v in visited {
            component_root[v] = root;
        }
        component_switches[root] = switch_count[root];
        component_endpoints[root] = endpoint_count[root];
    }

    // Domain members by discovery time, per domain, so the members inside a
    // subtree are a range count.
    let mut member_times = vec![Vec::<u32>::new(); cables.domain_count];
    for &(node, domain) in &cables.members {
        member_times[domain as usize].push(disc[node]);
    }
    for times in &mut member_times {
        times.sort_unstable();
    }
    let members_in = |times: &[u32], from: u32, to: u32| -> u64 {
        (times.partition_point(|&t| t <= to) - times.partition_point(|&t| t < from)) as u64
    };
    // Pairs split by removing `aux`: per domain, all pairs among the
    // component's members minus the pairs inside each remaining part.
    let lost_pairs = |aux: usize, root: usize| -> Vec<(u32, u64)> {
        let mut lost = Vec::new();
        for (domain, times) in member_times.iter().enumerate() {
            let total = members_in(times, disc[root], last[root]);
            if total < 2 {
                continue;
            }
            let mut rest = total;
            let mut kept = 0u64;
            for &child in &separated_children[aux] {
                let inside = members_in(times, disc[child], last[child]);
                rest -= inside;
                kept += inside * inside.saturating_sub(1) / 2;
            }
            kept += rest * rest.saturating_sub(1) / 2;
            let split = total * (total - 1) / 2 - kept;
            if split > 0 {
                lost.push((domain as u32, split));
            }
        }
        lost
    };

    let mut bridges = Vec::new();
    for (u, unit) in cables.units.iter().enumerate() {
        let aux = n + u;
        let root = component_root[aux];
        // The DFS root separates its children only when it has two or more;
        // any other vertex separates each child subtree from the rest.
        let parts = if aux == root {
            if separated[aux].len() < 2 {
                continue;
            }
            separated[aux].clone()
        } else {
            if separated[aux].is_empty() {
                continue;
            }
            // Each separated child subtree, and the rest of the component
            // (above aux and its non-separated children).
            let (below_switches, below_endpoints) = separated[aux]
                .iter()
                .fold((0, 0), |(a, b), &(x, y)| (a + x, b + y));
            let mut parts = separated[aux].clone();
            parts.push((
                component_switches[root] - below_switches,
                component_endpoints[root] - endpoints(aux) - below_endpoints,
            ));
            parts
        };
        // A bridge separates two parts that matter: each holds a reachability endpoint or a
        // switch. A pendant stub or a link inside an island that holds neither is a dead
        // end, not a bridge of the fabric.
        if parts
            .iter()
            .filter(|&&(held_switches, held_endpoints)| held_switches > 0 || held_endpoints > 0)
            .count()
            < 2
        {
            continue;
        }
        let kind = if parts.iter().filter(|&&(held, _)| held > 0).count() >= 2 {
            CableBridgeKind::Fabric
        } else {
            CableBridgeKind::EndpointAttachment
        };
        let lost_pairs_by_domain = lost_pairs(aux, root);
        bridges.push(CableBridge {
            label: unit.label.clone(),
            kind,
            lost_required_pairs: lost_pairs_by_domain.iter().map(|&(_, pairs)| pairs).sum(),
            lost_pairs_by_domain,
            unit: u,
        });
    }
    bridges.sort_by(|a, b| {
        (
            a.kind != CableBridgeKind::Fabric,
            std::cmp::Reverse(a.lost_required_pairs),
            &a.label,
        )
            .cmp(&(
                b.kind != CableBridgeKind::Fabric,
                std::cmp::Reverse(b.lost_required_pairs),
                &b.label,
            ))
    });
    bridges
}

struct Arc {
    to: usize,
    capacity: u32,
}

/// Small residual network with BFS augmentation (Edmonds-Karp).
struct FlowNetwork {
    arcs: Vec<Arc>,
    out: Vec<Vec<usize>>,
}

impl FlowNetwork {
    fn new(size: usize) -> Self {
        Self {
            arcs: Vec::new(),
            out: vec![Vec::new(); size],
        }
    }

    fn add_arc(&mut self, from: usize, to: usize, capacity: u32) {
        self.out[from].push(self.arcs.len());
        self.arcs.push(Arc { to, capacity });
        self.out[to].push(self.arcs.len());
        self.arcs.push(Arc {
            to: from,
            capacity: 0,
        });
    }

    fn max_flow_with(
        &mut self,
        source: usize,
        target: usize,
        mut expand: impl FnMut(&mut Self, usize) -> Option<()>,
    ) -> Option<(u32, Vec<bool>)> {
        let mut flow = 0;
        loop {
            let mut via = vec![usize::MAX; self.out.len()];
            let mut seen = vec![false; self.out.len()];
            seen[source] = true;
            let mut queue = VecDeque::from([source]);
            while let Some(v) = queue.pop_front() {
                if v == target {
                    break;
                }
                expand(self, v)?;
                via.resize(self.out.len(), usize::MAX);
                seen.resize(self.out.len(), false);
                for &arc in &self.out[v] {
                    let to = self.arcs[arc].to;
                    if self.arcs[arc].capacity > 0 && !seen[to] {
                        seen[to] = true;
                        via[to] = arc;
                        queue.push_back(to);
                    }
                }
            }
            if !seen[target] {
                return Some((flow, seen));
            }
            let mut bottleneck = u32::MAX;
            let mut v = target;
            while v != source {
                let arc = via[v];
                bottleneck = bottleneck.min(self.arcs[arc].capacity);
                v = self.arcs[arc ^ 1].to;
            }
            let mut v = target;
            while v != source {
                let arc = via[v];
                self.arcs[arc].capacity -= bottleneck;
                self.arcs[arc ^ 1].capacity += bottleneck;
                v = self.arcs[arc ^ 1].to;
            }
            flow += bottleneck;
        }
    }
}
