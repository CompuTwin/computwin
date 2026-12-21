//! Destination routing over lazily queried local incidence.

use super::{flow_hash, hop, vertex_level, Hop, LEVEL_UNKNOWN, UNREACHABLE};
use crate::{
    engine::RoutingMode,
    error::{Result, SimError},
    topology::PacketFlowLink,
    topology::PacketTopology,
};
use fabric_graph::{NodeType, SwitchTierRole};
use rustc_hash::FxHashMap;
use std::collections::VecDeque;

mod paired;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Phase {
    Down,
    Up,
}

struct Vertex {
    endpoint: bool,
    level: u8,
    distances: [u32; 2],
    links: Option<Vec<PacketFlowLink>>,
    checked_links: bool,
}

/// One destination search. The frontier and local results survive successive
/// requests for other origins or ECMP flow keys.
pub(crate) struct QueryRoutes<'a> {
    graph: &'a dyn PacketTopology,
    mode: RoutingMode,
    dst: u32,
    roles: Vec<SwitchTierRole>,
    vertices: FxHashMap<u32, Vertex>,
    frontier: VecDeque<(u32, Phase)>,
    pending_down: usize,
    candidates: FxHashMap<u32, Box<[u16]>>,
}

impl<'a> QueryRoutes<'a> {
    pub(crate) fn new(graph: &'a dyn PacketTopology, mode: RoutingMode, dst: u32) -> Result<Self> {
        let count = u32::try_from(graph.num_vertices()).map_err(|_| {
            SimError::RoutingBuild("vertex count exceeds the simulation index range".into())
        })?;
        if count == 0 {
            return Err(SimError::EmptyGraph);
        }
        if dst >= count {
            return Err(SimError::VertexOutOfRange(dst, u64::from(count)));
        }
        let roles = match mode {
            RoutingMode::ShortestPath => Vec::new(),
            RoutingMode::FatTree => graph
                .tiers()
                .map_err(|error| SimError::RoutingBuild(format!("switch tiers: {error}")))?
                .into_iter()
                .map(|tier| tier.role)
                .collect(),
        };
        let mut search = Self {
            graph,
            mode,
            dst,
            roles,
            vertices: FxHashMap::default(),
            frontier: VecDeque::new(),
            pending_down: 0,
            candidates: FxHashMap::default(),
        };
        search.read_vertex(dst)?;
        search.discover(dst, Phase::Down, 0);
        if matches!(mode, RoutingMode::FatTree) {
            search.discover(dst, Phase::Up, 0);
        }
        Ok(search)
    }

    pub(crate) fn next_hop(&mut self, v: u32, src: u32) -> Result<Option<u16>> {
        let dst = self.dst;
        let candidates = self.candidates(v)?;
        Ok((!candidates.is_empty()).then(|| {
            let index = (flow_hash(src, dst, v) % candidates.len() as u64) as usize;
            candidates[index]
        }))
    }

    fn read_vertex(&mut self, v: u32) -> Result<()> {
        use std::collections::hash_map::Entry;
        if let Entry::Vacant(slot) = self.vertices.entry(v) {
            let count = self.graph.num_vertices();
            if u64::from(v) >= count {
                return Err(SimError::VertexOutOfRange(v, count));
            }
            let kind = self.graph.vertex_kind(v).ok_or_else(|| {
                SimError::RoutingBuild(format!("missing vertex {v} in packet topology"))
            })?;
            let level = match self.mode {
                RoutingMode::ShortestPath => LEVEL_UNKNOWN,
                RoutingMode::FatTree => vertex_level(self.graph, &self.roles, v, kind),
            };
            slot.insert(Vertex {
                endpoint: kind == NodeType::ComputeNic,
                level,
                distances: [UNREACHABLE; 2],
                links: None,
                checked_links: false,
            });
        }
        Ok(())
    }

    fn read_links(&mut self, v: u32) -> Result<()> {
        self.read_vertex(v)?;
        let record = self.vertices.get_mut(&v).expect("queried vertex");
        if record.links.is_none() {
            let links = self.graph.flow_links(v)?;
            if links.len() > usize::from(u16::MAX) + 1 {
                return Err(SimError::RoutingBuild(format!(
                    "vertex {v} exceeds the local link index range"
                )));
            }
            record.links = Some(links);
        }
        Ok(())
    }

    fn links(&self, v: u32) -> &[PacketFlowLink] {
        self.vertices[&v].links.as_deref().expect("queried links")
    }

    pub(super) fn checked_links(&mut self, v: u32) -> Result<&[PacketFlowLink]> {
        self.check_links(v)?;
        Ok(self.links(v))
    }

    fn reverse_link(&mut self, peer: u32, slot: u16) -> Result<Option<PacketFlowLink>> {
        self.read_vertex(peer)?;
        let ordinal = usize::from(slot);
        if let Some(links) = &self.vertices[&peer].links {
            return Ok(links.get(ordinal).copied());
        }
        if let Some(link) = self.graph.flow_link_at(peer, slot)? {
            return Ok(Some(link));
        }
        self.read_links(peer)?;
        Ok(self.links(peer).get(ordinal).copied())
    }

    fn check_links(&mut self, v: u32) -> Result<()> {
        self.read_links(v)?;
        if self.vertices[&v].checked_links {
            return Ok(());
        }
        for index in 0..self.links(v).len() {
            let link = self.links(v)[index];
            let n = link.neighbor_idx;
            let reverse = self.reverse_link(n, link.reverse_link_idx)?;
            if reverse.is_none_or(|reverse| {
                reverse.neighbor_idx != v
                    || reverse.cable_id != link.cable_id
                    || usize::from(reverse.reverse_link_idx) != index
            }) {
                return Err(SimError::RoutingBuild(format!(
                    "link {v}:{index} has no matching reverse incidence at vertex {n}"
                )));
            }
        }
        self.vertices
            .get_mut(&v)
            .expect("queried vertex")
            .checked_links = true;
        Ok(())
    }

    fn distance(&self, v: u32, phase: Phase) -> u32 {
        self.vertices[&v].distances[phase as usize]
    }

    fn discover(&mut self, v: u32, phase: Phase, distance: u32) {
        let known =
            &mut self.vertices.get_mut(&v).expect("queried vertex").distances[phase as usize];
        if *known == UNREACHABLE {
            *known = distance;
            self.frontier.push_back((v, phase));
            self.pending_down += usize::from(phase == Phase::Down);
        }
    }

    fn may_enter(&self, v: u32) -> bool {
        v == self.dst || !self.vertices[&v].endpoint
    }

    fn direction(&self, from: u32, to: u32) -> Hop {
        hop(self.vertices[&from].level, self.vertices[&to].level)
    }

    fn expand_next(&mut self) -> Result<()> {
        let &(v, phase) = self.frontier.front().expect("pending route state");
        if self.may_enter(v) {
            // Validate the complete local incidence before recording any
            // new distances. A failed query cannot leave a partial frontier.
            self.check_links(v)?;
            let next = self
                .distance(v, phase)
                .checked_add(1)
                .filter(|&next| next != UNREACHABLE)
                .ok_or_else(|| {
                    SimError::RoutingBuild("route distance exceeds the index range".into())
                })?;
            for index in 0..self.links(v).len() {
                let n = self.links(v)[index].neighbor_idx;
                if matches!(self.mode, RoutingMode::ShortestPath) {
                    self.discover(n, Phase::Down, next);
                } else {
                    // The search moves backwards. Classify the real forward hop n -> v.
                    let direction = self.direction(n, v);
                    if phase == Phase::Down && direction != Hop::Up {
                        self.discover(n, Phase::Down, next);
                    }
                    if phase == Phase::Down || direction != Hop::Down {
                        self.discover(n, Phase::Up, next);
                    }
                }
            }
        }
        self.frontier.pop_front();
        self.pending_down -= usize::from(phase == Phase::Down);
        Ok(())
    }

    fn settled_phase(&mut self, v: u32) -> Result<Phase> {
        // A discovered distance is final. Every possible preceding layer has
        // already been discovered, so all equal-cost candidates are known.
        let mut checked_descent = false;
        while self.distance(v, Phase::Down) == UNREACHABLE && self.pending_down != 0 {
            if matches!(self.mode, RoutingMode::FatTree)
                && !checked_descent
                && self.distance(v, Phase::Up) != UNREACHABLE
            {
                self.check_links(v)?;
                if !self.links(v).iter().any(|link| {
                    self.may_enter(link.neighbor_idx)
                        && self.direction(v, link.neighbor_idx) != Hop::Up
                }) {
                    return Ok(Phase::Up);
                }
                checked_descent = true;
            }
            self.expand_next()?;
        }
        if matches!(self.mode, RoutingMode::ShortestPath)
            || self.distance(v, Phase::Down) != UNREACHABLE
        {
            return Ok(Phase::Down);
        }
        while self.distance(v, Phase::Up) == UNREACHABLE && !self.frontier.is_empty() {
            self.expand_next()?;
        }
        Ok(Phase::Up)
    }

    fn candidates(&mut self, v: u32) -> Result<&[u16]> {
        self.read_vertex(v)?;
        if v == self.dst {
            return Ok(&[]);
        }
        if !self.candidates.contains_key(&v) {
            // A selected flow already has a verified origin row. Start there as
            // well when the shared destination search has yet to reach it.
            let candidates = if self.vertices[&v].checked_links
                && self.distance(v, Phase::Down) == UNREACHABLE
                && !self.frontier.is_empty()
            {
                self.selected_choices(v)?
            } else {
                self.destination_choices(v)?
            };
            self.candidates.insert(v, candidates);
        }
        Ok(&self.candidates[&v])
    }

    fn destination_choices(&mut self, v: u32) -> Result<Box<[u16]>> {
        let phase = self.settled_phase(v)?;
        let here = self.distance(v, phase);
        Ok(if here == UNREACHABLE {
            Box::default()
        } else {
            self.check_links(v)?;
            let forbidden = match (self.mode, phase) {
                (RoutingMode::ShortestPath, _) => None,
                (RoutingMode::FatTree, Phase::Down) => Some(Hop::Up),
                (RoutingMode::FatTree, Phase::Up) => Some(Hop::Down),
            };
            self.links(v)
                .iter()
                .enumerate()
                .filter_map(|(index, link)| {
                    let n = link.neighbor_idx;
                    (self.may_enter(n)
                        && self.distance(n, phase) == here - 1
                        && forbidden.is_none_or(|kind| self.direction(v, n) != kind))
                    .then_some(index as u16)
                })
                .collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        link::{self, LinkTable, LogicalLink},
        routing::RoutingTable,
        stats::AggregationError,
        topology::{PacketOwner, PacketPlacement, PacketScope, PacketVertex},
    };
    use fabric_graph::{CableId, GraphError, HierarchyKind, HierarchyNodeId, SwitchTierRef};
    use std::sync::atomic::{AtomicUsize, Ordering};

    type Edge = (u32, Option<CableId>, u32);

    struct Fixture {
        count: u64,
        kinds: Vec<Option<NodeType>>,
        tiers: Vec<Option<u32>>,
        adjacency: Vec<Vec<Edge>>,
        queries: Vec<AtomicUsize>,
        next_edge: u32,
        borrowed_labels: bool,
        peer_coordinates_only: bool,
        addressed: Option<Vec<Vec<PacketFlowLink>>>,
    }

    impl Fixture {
        fn new(vertices: &[(NodeType, Option<u32>)]) -> Self {
            Self {
                count: vertices.len() as u64,
                kinds: vertices.iter().map(|&(kind, _)| Some(kind)).collect(),
                tiers: vertices.iter().map(|&(_, tier)| tier).collect(),
                adjacency: vec![Vec::new(); vertices.len()],
                queries: (0..vertices.len()).map(|_| AtomicUsize::new(0)).collect(),
                next_edge: 0,
                borrowed_labels: true,
                peer_coordinates_only: false,
                addressed: None,
            }
        }

        fn connect(&mut self, a: u32, b: u32, cable: Option<&str>) {
            let id = cable.map(CableId::from_name);
            self.adjacency[a as usize].push((b, id, self.next_edge));
            self.adjacency[b as usize].push((a, id, self.next_edge));
            self.next_edge += 1;
        }

        fn queries(&self, v: usize) -> usize {
            self.queries[v].load(Ordering::Relaxed)
        }
    }

    impl PacketTopology for Fixture {
        fn num_vertices(&self) -> u64 {
            self.count
        }

        fn vertex(&self, index: u32) -> Option<PacketVertex<'_>> {
            if !self.borrowed_labels {
                return None;
            }
            Some(PacketVertex {
                path: "fixture-port",
                kind: self.vertex_kind(index)?,
            })
        }

        fn vertex_index(&self, _path: &str) -> Option<u32> {
            None
        }

        fn vertex_kind(&self, index: u32) -> Option<NodeType> {
            self.kinds.get(index as usize).copied().flatten()
        }

        fn visit_neighbors(
            &self,
            index: u32,
            visit: &mut dyn FnMut(u32, Option<CableId>, u32),
        ) -> Result<()> {
            for &(v, cable, edge) in &self.adjacency[index as usize] {
                visit(v, cable, edge);
            }
            Ok(())
        }

        fn local_links(&self, index: u32) -> Result<Vec<LogicalLink>> {
            if self.peer_coordinates_only {
                return Err(SimError::LinkTableBuild(
                    "global edge coordinates are not loaded".into(),
                ));
            }
            self.queries[index as usize].fetch_add(1, Ordering::Relaxed);
            link::local_links(self, index)
        }

        fn flow_links(&self, index: u32) -> Result<Vec<crate::topology::PacketFlowLink>> {
            self.queries[index as usize].fetch_add(1, Ordering::Relaxed);
            Ok(link::local_links(self, index)?
                .into_iter()
                .map(crate::topology::PacketFlowLink::from)
                .collect())
        }

        fn flow_link_at(&self, vertex: u32, slot: u16) -> Result<Option<PacketFlowLink>> {
            Ok(self
                .addressed
                .as_ref()
                .and_then(|rows| rows.get(vertex as usize)?.get(usize::from(slot)).copied()))
        }

        fn tiers(&self) -> std::result::Result<Vec<SwitchTierRef<'_>>, GraphError> {
            Ok([
                (SwitchTierRole::Leaf, "access"),
                (SwitchTierRole::Spine, "aggregation"),
                (SwitchTierRole::Generic, "untiered"),
            ]
            .into_iter()
            .enumerate()
            .map(|(ordinal, (role, name))| SwitchTierRef {
                ordinal: ordinal as u32,
                role,
                name,
            })
            .collect())
        }

        fn scope(&self) -> std::result::Result<PacketScope<'_>, GraphError> {
            Ok(PacketScope::Global { members: &[] })
        }

        fn owner(&self, index: u32) -> std::result::Result<PacketOwner<'_>, AggregationError> {
            Ok(PacketOwner {
                kind: HierarchyKind::Switch,
                tier: self.tiers[index as usize],
                placement: PacketPlacement {
                    id: HierarchyNodeId::from_raw(u64::from(index)),
                    kind: HierarchyKind::Rack,
                    label: "fixture-rack",
                },
            })
        }
    }

    #[test]
    fn a_fixed_incast_needs_only_ordered_peer_slots_for_execution() {
        use crate::{engine::SimEngine, scenarios::IncastScenario};
        use NodeType::{ComputeNic, LeafPort};
        let mut graph =
            Fixture::new(&[(ComputeNic, None), (LeafPort, Some(0)), (ComputeNic, None)]);
        graph.peer_coordinates_only = true;
        graph.connect(0, 1, Some("source"));
        graph.connect(1, 2, Some("destination"));
        let graph: std::sync::Arc<dyn PacketTopology> = std::sync::Arc::new(graph);
        assert!(graph.local_links(0).is_err());
        let scenario = IncastScenario {
            num_senders: 1,
            ..Default::default()
        };
        let (selected, destination) = scenario.prepare(graph.as_ref()).unwrap();
        let mut sim = SimEngine::for_selected_incast(graph, RoutingMode::FatTree, &selected)
            .expect("a fixed flow requires only peer slots");
        scenario.apply(&mut sim, &selected, destination);
        sim.run(12);
        let balance = sim.packet_balance();
        assert!(balance.delivered > 0);
        assert!(balance.is_balanced());
    }

    #[test]
    fn complete_routing_preserves_typed_roles_without_a_borrowed_label() {
        use NodeType::{ComputeNic, LeafPort};
        let mut graph = Fixture::new(&[
            (LeafPort, Some(0)),
            (ComputeNic, None),
            (LeafPort, Some(0)),
            (ComputeNic, None),
        ]);
        graph.borrowed_labels = false;
        for (a, b) in [(0, 1), (1, 2), (2, 3)] {
            graph.connect(a, b, None);
        }
        let links = LinkTable::from_topology(&graph).unwrap();
        for mode in [RoutingMode::ShortestPath, RoutingMode::FatTree] {
            let table = RoutingTable::from_topology(&graph, &links, mode).unwrap();
            assert!(
                table.is_compute_nic(1),
                "routing must use the typed endpoint role"
            );
            assert_eq!(table.next_hop(0, 3, 0), None);
        }
    }

    #[test]
    fn query_route_candidates_and_flow_choices_equal_dense_orders() {
        use NodeType::{ComputeNic, GenericPort, LeafPort, SpinePort};
        let mut graph = Fixture::new(&[
            (ComputeNic, None),  // 0: target
            (LeafPort, Some(0)), // 1: target leaf
            (LeafPort, Some(0)), // 2: source leaf
            (GenericPort, Some(2)),
            (GenericPort, None),
            (GenericPort, None),
            (SpinePort, Some(1)),
            (SpinePort, Some(1)),
            (GenericPort, None),
            (ComputeNic, None), // 9: endpoint with two links, never transit
            (ComputeNic, None),
            (ComputeNic, None), // disconnected
            (GenericPort, None),
        ]);
        for (a, b) in [
            (0, 1),
            (1, 5),
            (5, 4),
            (4, 3),
            (4, 8),
            (2, 3),
            (2, 8),
            (1, 6),
            (1, 7),
            (2, 6),
            (2, 7),
            (2, 9),
            (1, 9),
            (1, 10),
            (11, 12),
        ] {
            graph.connect(a, b, None);
        }
        graph.connect(2, 6, Some("parallel-cable"));
        graph.connect(2, 6, Some("parallel-cable"));
        let links = LinkTable::from_topology(&graph).unwrap();
        for mode in [RoutingMode::ShortestPath, RoutingMode::FatTree] {
            let dense = RoutingTable::from_topology(&graph, &links, mode).unwrap();
            // The longer lateral path wins only in FatTree. The extra NIC is
            // never a forwarding candidate despite its shorter two-hop path.
            let chosen: Vec<_> = dense
                .candidates(2, 0)
                .into_iter()
                .map(|link| links.links_of(2)[usize::from(link)].neighbor_idx)
                .collect();
            match mode {
                RoutingMode::ShortestPath => {
                    assert_eq!(chosen.len(), 3);
                    assert!(chosen.iter().all(|&peer| peer == 6 || peer == 7));
                }
                RoutingMode::FatTree => {
                    assert_eq!(chosen.len(), 2);
                    assert!(chosen.iter().all(|&peer| peer == 3 || peer == 8));
                }
            }
            for dst in 0..dense.num_vertices() {
                let mut query = QueryRoutes::new(&graph, mode, dst).unwrap();
                let mut paired = QueryRoutes::new(&graph, mode, dst).unwrap();
                for vertex in (0..dense.num_vertices()).rev() {
                    paired.checked_links(vertex).unwrap();
                    paired.next_hop(vertex, vertex).unwrap();
                    if vertex != dst {
                        assert_eq!(&*paired.candidates[&vertex], dense.candidates(vertex, dst));
                    }
                    assert_eq!(
                        query.candidates(vertex).unwrap(),
                        dense.candidates(vertex, dst),
                        "{mode:?}, {vertex} toward {dst}"
                    );
                    for source in [0, 1, 3, 9, u32::MAX] {
                        assert_eq!(
                            query.next_hop(vertex, source).unwrap(),
                            dense.next_hop(vertex, dst, source),
                            "{mode:?}, {vertex} toward {dst}, flow from {source}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn query_route_resumes_only_its_needed_frontier_and_caches_local_links() {
        for mode in [RoutingMode::ShortestPath, RoutingMode::FatTree] {
            let mut graph = Fixture::new(&[(NodeType::GenericPort, None); 10]);
            for v in 0..6 {
                graph.connect(v, v + 1, None);
            }
            graph.connect(8, 9, None);
            graph.count = 250_000_000;
            let mut query = QueryRoutes::new(&graph, mode, 0).unwrap();
            assert!(graph
                .queries
                .iter()
                .all(|calls| calls.load(Ordering::Relaxed) == 0));
            assert_eq!(query.next_hop(1, 1).unwrap(), Some(0));
            assert_eq!(graph.queries(0), 1);
            assert_eq!(graph.queries(5), 0);
            assert!(query.next_hop(6, 6).unwrap().is_some());
            assert!(query.next_hop(6, 8).unwrap().is_some());
            assert_eq!(graph.queries(0), 1);
            assert_eq!(graph.queries(6), 1);
            assert_eq!(query.next_hop(8, 8).unwrap(), None);
            assert_eq!((graph.queries(8), graph.queries(9)), (0, 0));
            assert!(query.vertices.len() <= 8);
        }
    }

    #[test]
    fn addressed_reverse_slots_preserve_routes_without_fetching_the_peers_complete_rows() {
        use NodeType::{ComputeNic, LeafPort};
        let mut graph = Fixture::new(&[(LeafPort, Some(0)); 67]);
        graph.kinds[0] = Some(ComputeNic);
        graph.connect(0, 1, Some("destination"));
        graph.connect(1, 2, None);
        for port in 3..35 {
            graph.connect(2, port, None);
            graph.connect(port, port + 32, Some("physical"));
        }
        let links = LinkTable::from_topology(&graph).unwrap();
        let rows: Vec<Vec<PacketFlowLink>> = (0..67)
            .map(|v| {
                links
                    .links_of(v)
                    .iter()
                    .copied()
                    .map(PacketFlowLink::from)
                    .collect()
            })
            .collect();
        graph.addressed = Some(rows.clone());
        for mode in [RoutingMode::ShortestPath, RoutingMode::FatTree] {
            let dense = RoutingTable::from_topology(&graph, &links, mode).unwrap();
            let mut query = QueryRoutes::new(&graph, mode, 0).unwrap();
            assert_eq!(query.checked_links(2).unwrap(), rows[2]);
            for source in [3, 35] {
                assert_eq!(
                    query.next_hop(2, source).unwrap(),
                    dense.next_hop(2, 0, source)
                );
            }
            let peer_rows: usize = (3..35).map(|peer| graph.queries(peer)).sum();
            assert_eq!(
                peer_rows, 0,
                "complete rows fetched to check their reverse slots"
            );
        }
        let slot = usize::from(
            rows[2]
                .iter()
                .find(|link| link.neighbor_idx == 3)
                .unwrap()
                .reverse_link_idx,
        );
        graph.addressed.as_mut().unwrap()[3][slot].reverse_link_idx = u16::MAX;
        let mut query = QueryRoutes::new(&graph, RoutingMode::FatTree, 0).unwrap();
        assert!(query
            .checked_links(2)
            .unwrap_err()
            .to_string()
            .contains("no matching reverse incidence"));
        assert!(!query.vertices[&2].checked_links);
    }

    #[test]
    fn selected_flows_cross_a_wide_fabric_without_expanding_the_target_side() {
        use NodeType::{ComputeNic, LeafPort};
        // Two uplinks have the same length and different local ordinals. The
        // target's access switch also fans out to many unrelated switches.
        let mut graph = Fixture::new(&[(LeafPort, Some(0)); 1040]);
        graph.kinds[0] = Some(ComputeNic);
        graph.kinds[15] = Some(ComputeNic);
        for (a, b) in [
            (0, 1),
            (1, 2),
            (2, 3),
            (3, 4),
            (4, 5),
            (5, 6),
            (2, 7),
            (7, 8),
            (8, 9),
            (9, 6),
            (6, 10),
            (10, 15),
        ] {
            graph.connect(a, b, None);
        }
        for branch in 0..32 {
            let switch = 16 + branch * 32;
            graph.connect(1, switch, None);
            for port in 1..32 {
                graph.connect(switch, switch + port, None);
            }
        }
        let links = LinkTable::from_topology(&graph).unwrap();
        graph.addressed = Some(
            (0..1040)
                .map(|v| {
                    links
                        .links_of(v)
                        .iter()
                        .copied()
                        .map(PacketFlowLink::from)
                        .collect()
                })
                .collect(),
        );
        for mode in [RoutingMode::ShortestPath, RoutingMode::FatTree] {
            for counter in &graph.queries {
                counter.store(0, Ordering::Relaxed);
            }
            let dense = RoutingTable::from_topology(&graph, &links, mode).unwrap();
            let mut query = QueryRoutes::new(&graph, mode, 0).unwrap();
            for origin in [15, 10, 6] {
                query.checked_links(origin).unwrap();
                for sender in [15, 41, 93] {
                    assert_eq!(
                        query.next_hop(origin, sender).unwrap(),
                        dense.next_hop(origin, 0, sender)
                    );
                }
            }
            let remote_ports: usize = (16..1040)
                .filter(|v| (v - 16) % 32 != 0)
                .map(|v| graph.queries(v))
                .sum();
            assert_eq!(
                remote_ports, 0,
                "complete rows read beyond the target-side access switches"
            );
        }
    }

    #[test]
    fn query_route_rejects_bad_incidence_before_recording_distances() {
        let mut graph = Fixture::new(&[(NodeType::GenericPort, None); 3]);
        graph.connect(0, 1, None);
        graph.connect(0, 2, None);
        graph.adjacency[2].clear();
        let mut query = QueryRoutes::new(&graph, RoutingMode::ShortestPath, 0).unwrap();
        for _ in 0..2 {
            let error = query.next_hop(1, 1).unwrap_err().to_string();
            assert!(
                error.contains("no matching reverse incidence at vertex 2"),
                "{error}"
            );
            assert_eq!(query.distance(1, Phase::Down), UNREACHABLE);
        }
        let mut graph = Fixture::new(&[(NodeType::GenericPort, None); 2]);
        graph.adjacency[0].push((2, None, 0));
        let mut query = QueryRoutes::new(&graph, RoutingMode::ShortestPath, 0).unwrap();
        assert!(matches!(
            query.next_hop(1, 1),
            Err(SimError::VertexOutOfRange(2, 2))
        ));

        let mut graph = Fixture::new(&[(NodeType::GenericPort, None); 3]);
        graph.connect(0, 2, None);
        graph.kinds[2] = None;
        let mut query = QueryRoutes::new(&graph, RoutingMode::ShortestPath, 0).unwrap();
        let error = query.next_hop(1, 1).unwrap_err().to_string();
        assert!(error.contains("missing vertex 2"), "{error}");
    }
}
