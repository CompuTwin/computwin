//! Routing for packet forwarding decisions (RT-ARCH-756).
//!
//! Routes are computed per destination, lazily, over a neighbour CSR in
//! [`LinkTable`] order: O(V + L) shared memory plus O(V) per destination
//! actually used. ComputeNic endpoints are never transit. Among equal-cost
//! next hops a fixed hash of `(src, dst, vertex)` picks one, so every flow
//! keeps one path and different flows spread.
//!
//! - [`RoutingMode::ShortestPath`]: shortest paths in hops.
//! - [`RoutingMode::FatTree`]: valley-free (up/down) paths over persisted
//!   switch tier roles. Endpoints are level 0 and vertices owned by a Leaf,
//!   Spine or Core switch are levels 1, 2 and 3. A hop between two known,
//!   different levels is up or down; every other hop, including hops to or
//!   between Generic or untiered switches, is lateral and keeps the phase. A
//!   path never rises after it has fallen. The paths are not always the
//!   shortest valley-free ones: a vertex that can still reach the
//!   destination by down or lateral hops only takes a shortest such descent,
//!   even when climbing first would be shorter. Only a vertex with no such
//!   descent climbs, along a shortest up-then-down path.

use std::collections::VecDeque;
use std::sync::{Arc, OnceLock};

use fabric_graph::{FabricGraph, NodeType, SwitchTierRole};

use crate::engine::RoutingMode;
use crate::error::{Result, SimError};
use crate::link::LinkTable;
use crate::topology::PacketTopology;

mod fixed;
mod query;
pub(crate) use query::QueryRoutes;

/// Read-only shared routing handle used in tick contexts.
#[derive(Clone)]
pub struct RoutingView {
    routes: RoutesView,
}

#[derive(Clone)]
enum RoutesView {
    Complete(Arc<RoutingTable>),
    Fixed(Arc<fixed::FixedRoutes>),
}

impl RoutingView {
    /// Look up the next-hop link index for a packet from `vertex_idx` to `dst`.
    /// Returns None if no route exists (packet should be dropped).
    #[inline]
    pub fn next_hop(&self, vertex_idx: u32, dst: u32, src: u32) -> Option<u16> {
        match &self.routes {
            RoutesView::Complete(table) => table.next_hop(vertex_idx, dst, src),
            RoutesView::Fixed(flows) if dst == flows.target => {
                flows.hops.get(&(src, vertex_idx)).copied().flatten()
            }
            RoutesView::Fixed(_) => None,
        }
    }

    pub(crate) fn full_table(&self) -> Option<&RoutingTable> {
        match &self.routes {
            RoutesView::Complete(table) => Some(table),
            RoutesView::Fixed(_) => None,
        }
    }

    pub(crate) fn is_compute_nic(&self, v: u32) -> bool {
        match &self.routes {
            RoutesView::Complete(table) => table.is_compute_nic(v),
            RoutesView::Fixed(flows) => flows.graph.is_compute_nic(v),
        }
    }
}

/// Full routing table for the simulation.
pub struct RoutingTable {
    num_vertices: u32,
    routes: DestinationRoutes,
}

/// Distance marker for a vertex that cannot reach a destination.
const UNREACHABLE: u32 = u32::MAX;

/// Switching level of a vertex for valley-free routing: ComputeNic endpoints
/// are 0 and switch vertices take their owning switch's persisted tier role.
const LEVEL_UNKNOWN: u8 = u8::MAX;

const DESTINATIONS_PER_PAGE: usize = 1024;

type DestinationTable = OnceLock<Box<[u32]>>;
type DestinationPage = OnceLock<Box<[DestinationTable]>>;

/// Lazily built per-destination routes over a neighbour CSR in [`LinkTable`]
/// order (RT-ARCH-756). The cache reserves only a page directory until a
/// destination is used. Each computed route table still needs O(V) space.
struct DestinationRoutes {
    mode: RoutingMode,
    /// `neighbors[offsets[v]..offsets[v + 1]]` are `v`'s link neighbours; the
    /// position within that slice is the local link index.
    offsets: Vec<u32>,
    neighbors: Vec<u32>,
    /// ComputeNic endpoints never forward packets addressed elsewhere.
    endpoint: Vec<bool>,
    /// FatTree levels (unused for ShortestPath).
    level: Vec<u8>,
    /// Per destination vertex: ShortestPath holds `dist[V]`; FatTree holds
    /// `D[V]` (down/lateral-only distance) followed by `U[V]` (distance when
    /// an up phase is still allowed).
    tables: Vec<DestinationPage>,
}

/// Hop direction between two vertices for valley-free routing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Hop {
    Up,
    Down,
    Lateral,
}

fn hop(from: u8, to: u8) -> Hop {
    if from == LEVEL_UNKNOWN || to == LEVEL_UNKNOWN || from == to {
        Hop::Lateral
    } else if to > from {
        Hop::Up
    } else {
        Hop::Down
    }
}

/// splitmix64 finaliser over one flow and the forwarding vertex: a fixed
/// per-flow ECMP choice, so one flow stays on one path.
fn flow_hash(src: u32, dst: u32, vertex: u32) -> u64 {
    let mut z = (u64::from(src) << 32 | u64::from(dst))
        ^ u64::from(vertex).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Switching level of `vertex`: 0 for an endpoint, 1/2/3 for a vertex owned
/// by a Leaf/Spine/Core switch, unknown for Generic or untiered owners.
fn vertex_level(
    graph: &(impl PacketTopology + ?Sized),
    roles: &[SwitchTierRole],
    vertex: u32,
    kind: NodeType,
) -> u8 {
    if kind == NodeType::ComputeNic {
        return 0;
    }
    match graph
        .vertex_tier(vertex)
        .ok()
        .flatten()
        .and_then(|tier| roles.get(tier as usize))
    {
        Some(SwitchTierRole::Leaf) => 1,
        Some(SwitchTierRole::Spine) => 2,
        Some(SwitchTierRole::Core) => 3,
        _ => LEVEL_UNKNOWN,
    }
}

impl DestinationRoutes {
    fn build(
        graph: &(impl PacketTopology + ?Sized),
        links: &LinkTable,
        mode: RoutingMode,
    ) -> Result<Self> {
        let nv = links.num_vertices();
        let mut offsets = Vec::with_capacity(nv as usize + 1);
        let mut neighbors = Vec::with_capacity(links.total_links());
        offsets.push(0);
        for v in 0..nv {
            neighbors.extend(links.links_of(v).iter().map(|link| link.neighbor_idx));
            offsets.push(neighbors.len() as u32);
        }
        let endpoint = (0..nv).map(|v| graph.is_compute_nic(v)).collect();
        let level = match mode {
            RoutingMode::ShortestPath => Vec::new(),
            RoutingMode::FatTree => {
                let roles: Vec<SwitchTierRole> = graph
                    .tiers()
                    .map_err(|error| SimError::RoutingBuild(format!("switch tiers: {error}")))?
                    .into_iter()
                    .map(|tier| tier.role)
                    .collect();
                (0..nv)
                    .map(|v| {
                        graph
                            .vertex_kind(v)
                            .map_or(LEVEL_UNKNOWN, |kind| vertex_level(graph, &roles, v, kind))
                    })
                    .collect()
            }
        };
        Ok(Self {
            mode,
            offsets,
            neighbors,
            endpoint,
            level,
            tables: (0..(nv as usize).div_ceil(DESTINATIONS_PER_PAGE))
                .map(|_| OnceLock::new())
                .collect(),
        })
    }

    fn neighbors_of(&self, v: u32) -> &[u32] {
        &self.neighbors[self.offsets[v as usize] as usize..self.offsets[v as usize + 1] as usize]
    }

    /// Whether a packet for `dst` may be handed to `n`: endpoints are never transit.
    fn may_enter(&self, n: u32, dst: u32) -> bool {
        n == dst || !self.endpoint[n as usize]
    }

    fn table(&self, dst: u32) -> &[u32] {
        let vertex = dst as usize;
        let page_index = vertex / DESTINATIONS_PER_PAGE;
        let page_start = page_index * DESTINATIONS_PER_PAGE;
        let page = self.tables[page_index].get_or_init(|| {
            let count = (self.endpoint.len() - page_start).min(DESTINATIONS_PER_PAGE);
            (0..count).map(|_| OnceLock::new()).collect()
        });
        page[vertex - page_start].get_or_init(|| match self.mode {
            RoutingMode::ShortestPath => self.shortest_path_table(dst),
            RoutingMode::FatTree => self.valley_free_table(dst),
        })
    }

    /// BFS from `dst` that never expands another endpoint.
    fn shortest_path_table(&self, dst: u32) -> Box<[u32]> {
        let nv = self.endpoint.len();
        let mut dist = vec![UNREACHABLE; nv].into_boxed_slice();
        let mut queue = VecDeque::new();
        dist[dst as usize] = 0;
        queue.push_back(dst);
        while let Some(v) = queue.pop_front() {
            if v != dst && self.endpoint[v as usize] {
                continue;
            }
            let next = dist[v as usize] + 1;
            for &n in self.neighbors_of(v) {
                if dist[n as usize] == UNREACHABLE {
                    dist[n as usize] = next;
                    queue.push_back(n);
                }
            }
        }
        dist
    }

    /// Valley-free distances toward `dst` over (vertex, phase) states. `D(v)`
    /// uses only down or lateral hops; `U(v)` may still go up or lateral
    /// first, then continue as `D`. Endpoints other than `dst` are never
    /// expanded. Both are computed backwards from `dst` by one BFS.
    fn valley_free_table(&self, dst: u32) -> Box<[u32]> {
        let nv = self.endpoint.len();
        let mut table = vec![UNREACHABLE; 2 * nv].into_boxed_slice();
        let (d, u) = table.split_at_mut(nv);
        // Queue entries: (vertex, phase) with phase false = D, true = U.
        let mut queue = VecDeque::new();
        d[dst as usize] = 0;
        u[dst as usize] = 0;
        queue.push_back((dst, false));
        queue.push_back((dst, true));
        while let Some((v, up_phase)) = queue.pop_front() {
            if v != dst && self.endpoint[v as usize] {
                continue;
            }
            let base = if up_phase {
                u[v as usize]
            } else {
                d[v as usize]
            };
            let next = base + 1;
            for &n in self.neighbors_of(v) {
                // Predecessor n reaches v by the hop n -> v.
                let kind = hop(self.level[n as usize], self.level[v as usize]);
                if !up_phase {
                    // n -> v then down/lateral to dst: n's D, if the hop is
                    // down or lateral; n's U by any hop (an up hop starts the
                    // descent at v, which is valley-free).
                    if kind != Hop::Up && d[n as usize] == UNREACHABLE {
                        d[n as usize] = next;
                        queue.push_back((n, false));
                    }
                    if u[n as usize] == UNREACHABLE {
                        u[n as usize] = next;
                        queue.push_back((n, true));
                    }
                } else if kind != Hop::Down && u[n as usize] == UNREACHABLE {
                    // Still climbing: n -> v is up or lateral.
                    u[n as usize] = next;
                    queue.push_back((n, true));
                }
            }
        }
        table
    }

    /// Whether the hop `v -> n` is an allowed next hop toward `dst`.
    /// `None` when `v` has no next hop toward `dst` at all.
    fn hop_rule(&self, v: u32, dst: u32) -> Option<impl Fn(u32) -> bool + '_> {
        let nv = self.endpoint.len() as u32;
        if v >= nv || dst >= nv || v == dst {
            return None;
        }
        let table = self.table(dst);
        let (d, u) = match self.mode {
            RoutingMode::ShortestPath => (table, None),
            RoutingMode::FatTree => {
                let (d, u) = table.split_at(nv as usize);
                (d, Some(u))
            }
        };
        let level = move |x: u32| self.level[x as usize];
        // (distance table, required distance, forbidden hop direction)
        let (dist, here, forbidden) = match u {
            None => (d, d[v as usize], None),
            Some(_) if d[v as usize] != UNREACHABLE => (d, d[v as usize], Some(Hop::Up)),
            // U(n) <= D(n) holds for every reached n.
            Some(u) => (u, u[v as usize], Some(Hop::Down)),
        };
        if here == UNREACHABLE {
            return None;
        }
        Some(move |n: u32| {
            self.may_enter(n, dst)
                && dist[n as usize] == here - 1
                && forbidden.is_none_or(|hop_kind| hop(level(v), level(n)) != hop_kind)
        })
    }

    /// Local link indices of every allowed next hop from `v` toward `dst`.
    fn candidates(&self, v: u32, dst: u32) -> Vec<u16> {
        let Some(allowed) = self.hop_rule(v, dst) else {
            return Vec::new();
        };
        self.neighbors_of(v)
            .iter()
            .enumerate()
            .filter(|&(_, &n)| allowed(n))
            .map(|(li, _)| li as u16)
            .collect()
    }

    /// One allowed next hop per flow, without allocating: count the
    /// candidates, then take the hashed one.
    fn next_hop(&self, v: u32, dst: u32, src: u32) -> Option<u16> {
        let allowed = self.hop_rule(v, dst)?;
        let nbrs = self.neighbors_of(v);
        let count = nbrs.iter().filter(|&&n| allowed(n)).count();
        if count == 0 {
            return None;
        }
        let index = (flow_hash(src, dst, v) % count as u64) as usize;
        nbrs.iter()
            .enumerate()
            .filter(|&(_, &n)| allowed(n))
            .nth(index)
            .map(|(li, _)| li as u16)
    }

    fn allocated_bytes(&self) -> usize {
        use std::mem::size_of;
        let cached: usize = self
            .tables
            .iter()
            .filter_map(OnceLock::get)
            .map(|page| {
                let distances: usize = page
                    .iter()
                    .filter_map(OnceLock::get)
                    .map(|table| table.len() * size_of::<u32>())
                    .sum();
                page.len() * size_of::<DestinationTable>() + distances
            })
            .sum();
        self.offsets.capacity() * size_of::<u32>()
            + self.neighbors.capacity() * size_of::<u32>()
            + self.endpoint.capacity()
            + self.level.capacity()
            + self.tables.capacity() * size_of::<DestinationPage>()
            + cached
    }
}

impl RoutingTable {
    pub(crate) fn is_compute_nic(&self, vertex: u32) -> bool {
        self.routes.endpoint[vertex as usize]
    }

    /// Build the routing table for `mode`. No per-destination table is built
    /// until a packet is routed toward that destination.
    pub fn build(graph: &FabricGraph, links: &LinkTable, mode: RoutingMode) -> Result<Self> {
        Self::from_topology(graph, links, mode)
    }

    pub(crate) fn from_topology(
        graph: &(impl PacketTopology + ?Sized),
        links: &LinkTable,
        mode: RoutingMode,
    ) -> Result<Self> {
        let nv = u32::try_from(graph.num_vertices()).map_err(|_| {
            SimError::RoutingBuild("vertex count exceeds the simulation index range".into())
        })?;
        if nv == 0 {
            return Err(SimError::EmptyGraph);
        }
        Ok(Self {
            num_vertices: nv,
            routes: DestinationRoutes::build(graph, links, mode)?,
        })
    }

    /// The routing mode the table implements.
    pub fn mode(&self) -> RoutingMode {
        self.routes.mode
    }

    /// Every allowed next-hop link index from `vertex_idx` toward `dst`;
    /// [`Self::next_hop`] picks one of them per flow.
    pub fn candidates(&self, vertex_idx: u32, dst: u32) -> Vec<u16> {
        self.routes.candidates(vertex_idx, dst)
    }

    /// Heap bytes held by the routing structures, including every
    /// per-destination table built so far.
    pub fn allocated_bytes(&self) -> usize {
        self.routes.allocated_bytes()
    }

    /// Look up next-hop link index for a packet from `vertex_idx` to `dst`.
    /// `src` is the original source: `(src, dst, vertex_idx)` is hashed to
    /// pick one equal-cost next hop per flow.
    #[inline]
    pub fn next_hop(&self, vertex_idx: u32, dst: u32, src: u32) -> Option<u16> {
        self.routes.next_hop(vertex_idx, dst, src)
    }

    /// Number of vertices in this routing table.
    pub fn num_vertices(&self) -> u32 {
        self.num_vertices
    }

    /// Create a RoutingView (shared reference for tick contexts).
    pub fn view(self: &Arc<Self>) -> RoutingView {
        RoutingView {
            routes: RoutesView::Complete(Arc::clone(self)),
        }
    }
}
