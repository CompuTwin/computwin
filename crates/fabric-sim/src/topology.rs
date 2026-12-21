//! The immutable topology facts real packet execution and readers consume.
use std::borrow::Cow;

use fabric_graph::{
    CableId, FabricGraph, GraphError, HierarchyKind, HierarchyNodeId, NodeType,
    ReachabilityScopeView, SwitchTierRef,
};

use crate::error::{Result, SimError};
use crate::link::LogicalLink;
use crate::stats::AggregationError;

/// Vertex identity and role in the simulation's dense index space.
pub struct PacketVertex<'a> {
    pub path: &'a str,
    pub kind: NodeType,
}

/// One link in a vertex's canonical local order, with its peer's reverse slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PacketFlowLink {
    pub neighbor_idx: u32,
    pub cable_id: Option<CableId>,
    pub strand_count: Option<u16>,
    pub reverse_link_idx: u16,
}

impl From<LogicalLink> for PacketFlowLink {
    fn from(link: LogicalLink) -> Self {
        Self {
            neighbor_idx: link.neighbor_idx,
            cable_id: link.cable_id,
            strand_count: link.strand_count,
            reverse_link_idx: link.reverse_link_idx,
        }
    }
}

/// The owning device and its typed placement for statistics.
pub struct PacketOwner<'a> {
    pub kind: HierarchyKind,
    pub tier: Option<u32>,
    pub placement: PacketPlacement<'a>,
}

pub struct PacketPlacement<'a> {
    pub id: HierarchyNodeId,
    pub kind: HierarchyKind,
    pub label: &'a str,
}

/// Reachability membership already checked by the topology provider.
pub enum PacketScope<'a> {
    Archived(ReachabilityScopeView<'a>),
    Global {
        members: &'a [u32],
    },
    Declared {
        members: &'a [Vec<u32>],
        by_vertex: &'a [Option<u32>],
    },
}

impl<'a> PacketScope<'a> {
    pub fn is_global(&self) -> bool {
        match self {
            Self::Archived(scope) => scope.is_global(),
            Self::Global { .. } => true,
            Self::Declared { .. } => false,
        }
    }

    pub fn domain_count(&self) -> usize {
        match self {
            Self::Archived(scope) => scope.domain_count(),
            Self::Global { .. } => 1,
            Self::Declared { members, .. } => members.len(),
        }
    }

    pub fn domain(&self, domain: u32) -> Option<&'a [u32]> {
        match self {
            Self::Archived(scope) => scope.domain(domain),
            Self::Global { members } => (domain == 0).then_some(*members),
            Self::Declared { members, .. } => members.get(domain as usize).map(Vec::as_slice),
        }
    }

    pub fn domain_of(&self, vertex: u32) -> Option<u32> {
        match self {
            Self::Archived(scope) => scope.domain_of(vertex),
            Self::Global { members } => members.binary_search(&vertex).is_ok().then_some(0),
            Self::Declared { by_vertex, .. } => by_vertex.get(vertex as usize).copied().flatten(),
        }
    }
}

pub trait PacketTopology: Send + Sync {
    fn num_vertices(&self) -> u64;
    fn vertex(&self, index: u32) -> Option<PacketVertex<'_>>;
    fn vertex_index(&self, path: &str) -> Option<u32>;
    /// The public label, either borrowed or rendered for this query.
    fn vertex_path(&self, index: u32) -> Option<Cow<'_, str>> {
        self.vertex(index).map(|vertex| Cow::Borrowed(vertex.path))
    }
    /// The vertex capability used by routing and endpoint selection.
    fn vertex_kind(&self, index: u32) -> Option<NodeType> {
        self.vertex(index).map(|vertex| vertex.kind)
    }
    /// The owning switch tier used by routing.
    fn vertex_tier(&self, index: u32) -> std::result::Result<Option<u32>, AggregationError> {
        self.owner(index).map(|owner| owner.tier)
    }
    /// Test the endpoint role without requiring a label from a query-backed topology.
    fn is_compute_nic(&self, index: u32) -> bool {
        self.vertex_kind(index) == Some(NodeType::ComputeNic)
    }
    /// The final compute NIC in the same canonical vertex order used by routing.
    fn last_compute_nic(&self) -> Option<u32> {
        let count = u32::try_from(self.num_vertices()).ok()?;
        (0..count).rev().find(|&vertex| self.is_compute_nic(vertex))
    }
    /// Select the first NICs other than `target` in its authenticated reachability domain.
    fn incast_senders(&self, target: u32, limit: usize) -> Result<Vec<u32>> {
        let scope = self
            .scope()
            .map_err(|error| SimError::Other(format!("reachability scope: {error}")))?;
        let (domain, members, senders) = if scope.is_global() {
            let senders = (0..self.num_vertices() as u32)
                .filter(|&vertex| vertex != target && self.is_compute_nic(vertex))
                .take(limit)
                .collect::<Vec<_>>();
            // When this selection is empty the target is the only NIC.
            (None, 1, senders)
        } else {
            let domain =
                scope
                    .domain_of(target)
                    .ok_or(SimError::TargetOutsideReachabilityScope {
                        target,
                        domains: scope.domain_count(),
                    })?;
            let mut members: Vec<_> = scope
                .domain(domain)
                .unwrap_or_default()
                .iter()
                .copied()
                .filter(|&vertex| self.is_compute_nic(vertex))
                .collect();
            members.sort_unstable();
            let count = members.len();
            let senders = members
                .into_iter()
                .filter(|&vertex| vertex != target)
                .take(limit)
                .collect();
            (Some(domain), count, senders)
        };
        if senders.is_empty() {
            return Err(SimError::NoSendersInDomain {
                target,
                domain,
                members,
            });
        }
        Ok(senders)
    }
    /// Visit one vertex's physical and forwarding edges in canonical adjacency order.
    fn visit_neighbors(
        &self,
        index: u32,
        visit: &mut dyn FnMut(u32, Option<CableId>, u32),
    ) -> Result<()>;
    /// Coalesce the ordered incidence of one vertex and recover each peer's reverse ordinal.
    fn local_links(&self, index: u32) -> Result<Vec<LogicalLink>> {
        crate::link::local_links(self, index)
    }
    /// The local transport slots used by packet flows.
    fn flow_links(&self, index: u32) -> Result<Vec<PacketFlowLink>> {
        Ok(self
            .local_links(index)?
            .into_iter()
            .map(PacketFlowLink::from)
            .collect())
    }
    /// Resolve one complete transport slot in canonical order, including its
    /// reverse ordinal. A provider may defer to its complete row by returning None.
    fn flow_link_at(&self, _vertex: u32, _slot: u16) -> Result<Option<PacketFlowLink>> {
        Ok(None)
    }
    /// Whether the graph has checked every incidence needed by on-demand packet queries.
    fn checked_local_packet_queries(&self) -> bool {
        false
    }
    fn tiers(&self) -> std::result::Result<Vec<SwitchTierRef<'_>>, GraphError>;
    fn scope(&self) -> std::result::Result<PacketScope<'_>, GraphError>;
    fn owner(&self, index: u32) -> std::result::Result<PacketOwner<'_>, AggregationError>;
}

impl PacketTopology for FabricGraph {
    fn num_vertices(&self) -> u64 {
        FabricGraph::num_vertices(self)
    }

    fn vertex(&self, index: u32) -> Option<PacketVertex<'_>> {
        let vertex = FabricGraph::vertex(self, index)?;
        Some(PacketVertex {
            path: vertex.path(),
            kind: vertex.node_type(),
        })
    }

    fn vertex_index(&self, path: &str) -> Option<u32> {
        self.vertex_by_path(path).map(|vertex| vertex.index())
    }

    fn visit_neighbors(
        &self,
        index: u32,
        visit: &mut dyn FnMut(u32, Option<CableId>, u32),
    ) -> Result<()> {
        for (neighbor, index) in self.neighbors_with_edges(index) {
            let edge = self
                .edge(index)
                .ok_or_else(|| SimError::LinkTableBuild(format!("edge {index} not found")))?;
            visit(neighbor, edge.cable_id(), index);
        }
        Ok(())
    }

    fn tiers(&self) -> std::result::Result<Vec<SwitchTierRef<'_>>, GraphError> {
        self.switch_tiers()
    }

    fn scope(&self) -> std::result::Result<PacketScope<'_>, GraphError> {
        self.reachability_scope().map(PacketScope::Archived)
    }

    fn owner(&self, index: u32) -> std::result::Result<PacketOwner<'_>, AggregationError> {
        let vertex = FabricGraph::vertex(self, index)
            .ok_or(AggregationError::MissingVertex { vertex: index })?;
        let owner =
            vertex
                .parent_device()
                .map_err(|source| AggregationError::InvalidOwnership {
                    vertex: index,
                    source,
                })?;
        let placement = owner.ancestor_of_kind(HierarchyKind::Rack).unwrap_or(owner);
        let mut tier = None;
        let mut node = Some(owner);
        while let Some(current) = node {
            if let Some(ordinal) = current.switch_tier_ordinal() {
                tier = Some(ordinal);
                break;
            }
            node = current.parent();
        }
        Ok(PacketOwner {
            kind: owner.kind(),
            tier,
            placement: PacketPlacement {
                id: placement.id(),
                kind: placement.kind(),
                label: placement.label(),
            },
        })
    }
}

/// Group an already canonically ordered sequence of local physical incidences.
/// The keyed iteration order is the order of the simulator's full link table.
pub fn ordered_packet_flow_links(
    rows: impl IntoIterator<Item = (u32, Option<CableId>, u16)>,
) -> Result<Vec<PacketFlowLink>> {
    let mut counts = rustc_hash::FxHashMap::default();
    for (neighbor, cable, strands) in rows {
        let count = crate::link::group_strands(&mut counts, neighbor, cable, ());
        *count = count
            .checked_add(strands)
            .ok_or_else(|| SimError::LinkTableBuild("too many cable strands".into()))?;
    }
    Ok(counts
        .into_iter()
        .map(|((neighbor_idx, cable_id), (count, ()))| PacketFlowLink {
            neighbor_idx,
            cable_id,
            strand_count: cable_id.map(|_| count),
            reverse_link_idx: 0,
        })
        .collect())
}
