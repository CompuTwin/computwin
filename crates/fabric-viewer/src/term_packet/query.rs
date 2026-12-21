use super::directory::{Directory, Neighbor};
use super::logical::CheckedWireBodies;
use super::{graph_switch_tier_role, TermPacketTopology};
use anyhow::{Context, Result};
use fabric_engine::build::domains::packet::PacketDomains;
use fabric_engine::scoped_records::ScopedRecords;
use fabric_graph::{CableId, GraphError, NodeType, SwitchTierRef};
use fabric_sim::error::SimError;
use fabric_sim::stats::AggregationError;
use fabric_sim::topology::{
    ordered_packet_flow_links, PacketFlowLink, PacketOwner, PacketScope, PacketTopology,
    PacketVertex,
};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use crate::term::TermModel;

type Grouped = Arc<[PacketFlowLink]>;

/// One checked topology, with named packet incidences resolved only on demand.
pub(super) struct QueryPacketTopology {
    model: Arc<TermModel>,
    directory: Directory,
    wires: CheckedWireBodies,
    domains: Option<PacketDomains>,
    groups: Mutex<HashMap<u32, Grouped>>,
    admitted: bool,
    complete: OnceLock<std::result::Result<TermPacketTopology, String>>,
}

impl QueryPacketTopology {
    pub(super) fn new(
        model: Arc<TermModel>,
        directory: Directory,
        wires: CheckedWireBodies,
        domains: Option<PacketDomains>,
    ) -> Self {
        Self {
            model,
            directory,
            wires,
            domains,
            groups: Mutex::new(HashMap::new()),
            admitted: false,
            complete: OnceLock::new(),
        }
    }

    pub(super) fn read(model: Arc<TermModel>) -> Result<Option<Self>> {
        use fabric_engine::build::routes;
        use fabric_model::normalized::Table;

        let records = model.scoped()?;
        let Some(directory) = Directory::read(records)? else {
            return Ok(None);
        };
        if directory.vertices == 0 || directory.nics == 0 {
            return Ok(None);
        }
        let Some(domains) = PacketDomains::read(&model.stored, directory.nics)? else {
            return Ok(None);
        };
        let Some(wires) = CheckedWireBodies::read(records, |path| directory.rank(path))? else {
            return Ok(None);
        };
        let Some(paths) = model.packet_path_usage()? else {
            return Ok(None);
        };
        if !directory.covers_connections(records, &paths) {
            return Ok(None);
        }
        if routes::prove_packet_cable_rows(&model.stored)?.is_none() {
            return Ok(None);
        }
        // The complete projection gives an undirected edge one global ordinal.
        // Bound the complete declared population before offering its local view.
        let normalized = records.model();
        let mut types = std::collections::BTreeMap::new();
        for (key, raw) in &normalized.rows {
            if key.table == Table::CableTypes {
                let ty: routes::CableTypeRow = serde_json::from_value(raw.clone())?;
                if types.insert(key.term, ty).is_some() {
                    return Ok(None);
                }
            }
        }
        let mut edges = directory.forwarding_edges;
        for (&owner, lanes) in paths.classes() {
            let copies = normalized.placement_counts[&owner];
            for (path, &count) in lanes {
                let Some(strands) = path.compatible_cable_strands(&types) else {
                    return Ok(None);
                };
                let used = copies
                    .checked_mul(u128::from(count))
                    .and_then(|count| count.checked_mul(u128::from(strands)))
                    .context("packet edge count overflow")?;
                edges = edges
                    .checked_add(used)
                    .context("packet edge count overflow")?;
            }
        }
        for (&owner, ports) in &wires.by_term {
            let count = normalized.placement_counts[&owner]
                .checked_mul((ports.len() / 2) as u128)
                .context("packet logical edge count overflow")?;
            edges = edges
                .checked_add(count)
                .context("packet edge count overflow")?;
        }
        if edges > u128::from(u32::MAX) {
            return Ok(None);
        }
        let mut topology = Self::new(model, directory, wires, Some(domains));
        topology.admitted = true;
        Ok(Some(topology))
    }

    fn complete(&self) -> std::result::Result<&TermPacketTopology, GraphError> {
        self.complete
            .get_or_init(|| {
                TermPacketTopology::read(&self.model).map_err(|error| format!("{error:#}"))
            })
            .as_ref()
            .map_err(|error| GraphError::InvalidFormat(error.clone()))
    }

    fn scoped(&self) -> Result<&ScopedRecords> {
        self.model.scoped()
    }

    fn index(&self, path: &str) -> Result<u32> {
        self.directory
            .rank(path)
            .with_context(|| format!("unknown packet terminal '{path}'"))
    }

    fn compose_groups(&self, vertex: u32) -> Result<Vec<PacketFlowLink>> {
        let Some(selected) = self.directory.selected(vertex, false) else {
            return Ok(Vec::new());
        };
        let scoped = self.scoped()?;
        let mut rows = Vec::new();
        if selected.kind() != NodeType::CrossbarPort {
            let path = selected.path();
            if let Some((peer, cable, strands)) = scoped.packet_physical_lane(&path)? {
                let peer = self.index(&peer)?;
                rows.push((peer, Some(cable), strands));
                if peer == vertex {
                    rows.push((peer, Some(cable), strands));
                }
            }
            if !self.wires.by_term.is_empty() {
                let (chain, _) = scoped.chain_of(&path);
                let mut prefix = 0;
                for (index, cell) in chain.into_iter().enumerate() {
                    if index != 0 {
                        prefix += 1;
                    }
                    prefix += cell.local.len();
                    if let Some(body) = self.wires.by_term.get(&cell.term) {
                        if let Some(peer) = path.get(prefix + 1..).and_then(|tail| body.get(tail)) {
                            let peer = self.index(&format!("{}/{peer}", &path[..prefix]))?;
                            rows.push((peer, None, 1));
                        }
                        break;
                    }
                }
            }
        }
        let mut failure = None;
        selected.visit_crossbar(|neighbor| {
            let peer = match neighbor {
                Neighbor::Rank(id) => Ok(id),
                Neighbor::Path(path) => self.index(&path),
            };
            match peer {
                Ok(peer) => rows.push((peer, None, 1)),
                Err(error) => failure = Some(error),
            }
        });
        if let Some(error) = failure {
            return Err(error);
        }
        // Stable ascending peer order preserves first insertion for each cable
        // going to that peer. Physical, authored and forwarding incidence were
        // appended in the complete reader's canonical order.
        rows.sort_by_key(|row| row.0);
        ordered_packet_flow_links(rows).map_err(anyhow::Error::from)
    }

    fn groups_at(&self, vertex: u32) -> Result<Grouped> {
        let mut cache = self
            .groups
            .lock()
            .map_err(|_| anyhow::anyhow!("packet incidence cache is poisoned"))?;
        if let Some(groups) = cache.get(&vertex) {
            return Ok(Arc::clone(groups));
        }
        let groups = Grouped::from(self.compose_groups(vertex)?);
        cache.insert(vertex, Arc::clone(&groups));
        Ok(groups)
    }

    fn resolve_reverse(&self, vertex: u32, link: &mut PacketFlowLink) -> Result<()> {
        let peer = self.groups_at(link.neighbor_idx)?;
        let reverse = peer
            .iter()
            .position(|other| other.neighbor_idx == vertex && other.cable_id == link.cable_id)
            .context("saved packet incidence lacks its reverse")?;
        link.reverse_link_idx = u16::try_from(reverse).context("too many local packet links")?;
        Ok(())
    }

    fn flow_links_at(&self, index: u32) -> Result<Vec<PacketFlowLink>> {
        let mut groups = self.groups_at(index)?.to_vec();
        for link in &mut groups {
            self.resolve_reverse(index, link)?;
        }
        Ok(groups)
    }

    fn addressed_flow_link(&self, index: u32, slot: u16) -> Result<Option<PacketFlowLink>> {
        let row = self.groups_at(index)?;
        let Some(mut link) = row.get(usize::from(slot)).copied() else {
            return Ok(None);
        };
        self.resolve_reverse(index, &mut link)?;
        Ok(Some(link))
    }
}

impl PacketTopology for QueryPacketTopology {
    fn checked_local_packet_queries(&self) -> bool {
        self.admitted
    }

    fn num_vertices(&self) -> u64 {
        u64::from(self.directory.vertices)
    }

    fn vertex(&self, index: u32) -> Option<PacketVertex<'_>> {
        self.complete().ok()?.vertex(index)
    }

    fn vertex_index(&self, path: &str) -> Option<u32> {
        self.directory.rank(path)
    }

    fn vertex_path(&self, index: u32) -> Option<Cow<'_, str>> {
        Some(Cow::Owned(self.directory.selected(index, false)?.path()))
    }

    fn vertex_kind(&self, index: u32) -> Option<NodeType> {
        Some(self.directory.selected(index, false)?.kind())
    }

    fn vertex_tier(&self, index: u32) -> std::result::Result<Option<u32>, AggregationError> {
        let selected = self
            .directory
            .selected(index, false)
            .ok_or(AggregationError::MissingVertex { vertex: index })?;
        Ok(selected.tier())
    }

    fn last_compute_nic(&self) -> Option<u32> {
        self.directory
            .selected(self.directory.nics.checked_sub(1)?, true)
            .map(|slot| slot.id)
    }

    fn incast_senders(&self, target: u32, limit: usize) -> fabric_sim::error::Result<Vec<u32>> {
        let (domain, members, senders) = if let Some(domains) = &self.domains {
            let path = self
                .vertex_path(target)
                .ok_or(SimError::VertexOutOfRange(target, self.num_vertices()))?;
            let selected = domains
                .select(&self.model.stored.model, &path, limit, |path| {
                    self.directory.rank(path)
                })
                .map_err(|error| SimError::Other(format!("reachability scope: {error:#}")))?
                .ok_or(SimError::TargetOutsideReachabilityScope {
                    target,
                    domains: domains.count(),
                })?;
            (Some(selected.domain), selected.members, selected.senders)
        } else {
            let senders = (0..self.directory.nics)
                .filter_map(|rank| self.directory.selected(rank, true))
                .map(|slot| slot.id)
                .filter(|&vertex| vertex != target)
                .take(limit)
                .collect::<Vec<_>>();
            (None, 1, senders)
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

    fn flow_links(&self, index: u32) -> fabric_sim::error::Result<Vec<PacketFlowLink>> {
        self.flow_links_at(index)
            .map_err(|error| SimError::LinkTableBuild(format!("{error:#}")))
    }

    fn flow_link_at(
        &self,
        index: u32,
        slot: u16,
    ) -> fabric_sim::error::Result<Option<PacketFlowLink>> {
        self.addressed_flow_link(index, slot)
            .map_err(|error| SimError::LinkTableBuild(format!("{error:#}")))
    }

    fn visit_neighbors(
        &self,
        index: u32,
        visit: &mut dyn FnMut(u32, Option<CableId>, u32),
    ) -> fabric_sim::error::Result<()> {
        self.complete()
            .map_err(|error| SimError::LinkTableBuild(error.to_string()))?
            .visit_neighbors(index, visit)
    }

    fn tiers(&self) -> std::result::Result<Vec<SwitchTierRef<'_>>, GraphError> {
        Ok(self
            .directory
            .authored_tiers
            .iter()
            .enumerate()
            .map(|(ordinal, tier)| SwitchTierRef {
                ordinal: ordinal as u32,
                role: graph_switch_tier_role(tier.role),
                name: &tier.name,
            })
            .collect())
    }

    fn scope(&self) -> std::result::Result<PacketScope<'_>, GraphError> {
        self.complete()?.scope()
    }

    fn owner(&self, index: u32) -> std::result::Result<PacketOwner<'_>, AggregationError> {
        self.complete()
            .map_err(|source| AggregationError::InvalidOwnership {
                vertex: index,
                source,
            })?
            .owner(index)
    }
}
