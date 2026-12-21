//! Connectivity and diameter proofs through saved, typed switch backbones.
use super::super::{
    connectivity::{Dsu, Summary, KIND_ENDPOINT},
    local_graph::{LocalGraphs, Path, PhysicalKind, PortNode, TermRows, TierRole, VClass},
    network::{complete_declared_nic_partition, excluded_transit_terms, is_compute_nic},
};
use crate::build::{
    hop_bound::{certify_anchor_cover, AnchorCover},
    paths::DeviceSites,
    routes::ModelSource,
    wiring::WireSource,
};
use anyhow::Result;
use fabric_model::normalized::{Model, TermKey};
use fabric_verilog::specification::ComponentKind;
use std::collections::{btree_map::Entry, BTreeMap, BTreeSet};

mod commuting_links;
mod cuts;
mod group_links;
mod listed_switches;
mod switch_domains;
mod valley_peers;
pub use cuts::{valley_fabric_cut_impact, valley_fabric_cut_loss, FabricCutImpact};
pub use group_links::repeated_group_hop_bound;
pub use listed_switches::ordered_switch_diameter;
pub use switch_domains::{switch_domain_routes, SwitchDomain};
pub use valley_peers::valley_peer_groups;

const ATTACHMENT: u32 = 2; // NIC to switch port, then to its crossbar.
const SWITCH_LINK: u32 = 3; // Crossbar to port, cable, port to crossbar.

#[derive(Default)]
pub(crate) struct DevicePorts {
    nics: BTreeSet<u32>,
    pub(crate) direct: BTreeSet<u32>,
    pub(crate) crossbar: Option<u32>,
    rank: Option<u8>,
}

impl DevicePorts {
    pub(crate) fn of(row: &TermRows) -> Self {
        let mut ports = Self::default();
        for pin in &row.vertices {
            if is_compute_nic(pin.class, pin.node, pin.pin) {
                ports.nics.extend(pin.pin);
            }
        }
        let mut bars = row.vertices.iter().filter(|v| {
            v.switching && v.physical_kind == PhysicalKind::Crossbar && v.node == PortNode::Plain
        });
        let Some(bar) = bars.next() else { return ports };
        if bars.next().is_some() {
            return ports;
        }
        ports.crossbar = Some(bar.idx);
        ports.rank = match bar.tier {
            Some(TierRole::Leaf) => Some(0),
            Some(TierRole::Spine) => Some(1),
            Some(TierRole::Core) => Some(2),
            _ => None,
        };
        for (a, b) in row.forwarding.iter().copied().chain(
            row.forwarding_runs
                .iter()
                .flat_map(|run| run.rows().map(|(a, b, _)| (a, b))),
        ) {
            let other = if a == bar.idx {
                b
            } else if b == bar.idx {
                a
            } else {
                continue;
            };
            if let Some(v) = row.vertices.get(other as usize) {
                if v.idx == other
                    && v.physical_kind == PhysicalKind::Port
                    && v.class == VClass::Switching
                    && v.node == PortNode::Plain
                    && v.tier == bar.tier
                {
                    ports.direct.extend(v.pin);
                }
            }
        }
        ports
    }
}

type Port = ((u32, TermKey), u32);

#[derive(Default)]
struct Switch {
    kind: Option<TermKey>,
    neighbors: Vec<u32>,
}

#[derive(Default)]
struct Cover {
    // Repeated copies of one term contain disjoint local NICs. The switch
    // links must belong to a single placement so their site IDs are global.
    attachment_term: Option<TermKey>,
    nics: BTreeMap<(u32, u32), u32>,
    anchor_types: BTreeSet<TermKey>,
    fabric_term: Option<TermKey>,
    switches: Vec<Switch>,
    forest: Option<Dsu>,
    retain_neighbors: bool,
}

impl Cover {
    fn add(
        &mut self,
        term: TermKey,
        a: Port,
        b: Port,
        ports: &BTreeMap<TermKey, DevicePorts>,
        model: &Model,
        sites: &DeviceSites,
    ) -> Option<()> {
        let ((aid, at), apin) = a;
        let ((bid, bt), bpin) = b;
        let (ap, bp) = (ports.get(&at)?, ports.get(&bt)?);
        let attachment = if ap.nics.contains(&apin) && bp.direct.contains(&bpin) {
            Some((aid, apin, bid, bt))
        } else if bp.nics.contains(&bpin) && ap.direct.contains(&apin) {
            Some((bid, bpin, aid, at))
        } else {
            None
        };
        if let Some((nic, pin, anchor, switch)) = attachment {
            if self
                .attachment_term
                .replace(term)
                .is_some_and(|old| old != term)
            {
                return None;
            }
            let entry = self.nics.entry((nic, pin));
            if !self.retain_neighbors && matches!(entry, Entry::Occupied(_)) {
                return None;
            }
            entry.or_insert(anchor);
            self.anchor_types.insert(switch);
        } else if ap.direct.contains(&apin) && bp.direct.contains(&bpin) {
            if self
                .fabric_term
                .replace(term)
                .is_some_and(|old| old != term)
                || model.placement_counts.get(&term) != Some(&1)
            {
                return None;
            }
            if self.switches.is_empty() {
                self.switches
                    .resize_with(sites.size(term)? as usize, Switch::default);
                self.forest = Some(Dsu::new(self.switches.len()));
            }
            for (id, kind, neighbor) in [(aid, at, bid), (bid, bt, aid)] {
                let hub = self.switches.get_mut(id as usize)?;
                if hub.kind.replace(kind).is_some_and(|old| old != kind) {
                    return None;
                }
                if self.retain_neighbors && hub.neighbors.last() != Some(&neighbor) {
                    hub.neighbors.push(neighbor);
                }
            }
            if !self.retain_neighbors {
                self.forest.as_mut()?.union(aid as usize, bid as usize);
            }
        } else {
            return None;
        }
        Some(())
    }

    fn attachment_components(
        &mut self,
        model: &Model,
        groups: usize,
        terminals: u128,
    ) -> Option<BTreeMap<usize, Vec<u32>>> {
        let copies = self
            .attachment_term
            .and_then(|term| model.placement_counts.get(&term))?;
        if (self.nics.len() as u128).checked_mul(*copies) != Some(terminals) {
            return None;
        }
        let dsu = self.forest.as_mut()?;
        let mut anchors = BTreeMap::<TermKey, u128>::new();
        for (id, hub) in self.switches.iter_mut().enumerate() {
            let Some(kind) = hub.kind else { continue };
            if self.anchor_types.contains(&kind) {
                *anchors.entry(kind).or_default() += 1;
            }
            if self.retain_neighbors {
                hub.neighbors.sort_unstable();
                hub.neighbors.dedup();
                for &peer in &hub.neighbors {
                    dsu.union(id, peer as usize);
                }
            }
        }
        if self
            .anchor_types
            .iter()
            .any(|kind| anchors.get(kind) != model.placement_counts.get(kind))
        {
            return None;
        }
        let mut components = BTreeMap::<usize, Vec<u32>>::new();
        for (id, hub) in self.switches.iter().enumerate() {
            if hub
                .kind
                .is_some_and(|kind| self.anchor_types.contains(&kind))
            {
                components.entry(dsu.find(id)).or_default().push(id as u32);
            }
        }
        // Every declared NIC is attached to one of these components. An intact
        // physical component contains at most one domain. With at most as many
        // backbone components as domains, each domain has one backbone here.
        (components.len() == groups).then_some(components)
    }

    fn proves(
        &self,
        ports: &BTreeMap<TermKey, DevicePorts>,
        components: &BTreeMap<usize, Vec<u32>>,
        cap: u32,
        valley_free: bool,
    ) -> bool {
        for anchors in components.values() {
            let mut ordinals = BTreeMap::<u32, usize>::new();
            for &id in anchors {
                for &neighbor in &self.switches[id as usize].neighbors {
                    let next = ordinals.len();
                    ordinals.entry(neighbor).or_insert(next);
                }
            }
            let mut cover = Vec::new();
            for &id in anchors {
                let hub = &self.switches[id as usize];
                let rank = hub.kind.and_then(|kind| ports[&kind].rank);
                if valley_free && rank.is_none() {
                    return false;
                }
                let mut tight = vec![0; ordinals.len().div_ceil(64)];
                for &neighbor in &hub.neighbors {
                    if valley_free {
                        let other = self.switches[neighbor as usize]
                            .kind
                            .and_then(|kind| ports[&kind].rank);
                        if !rank.zip(other).is_some_and(|(a, b)| a <= b) {
                            continue;
                        }
                    }
                    let ix = ordinals[&neighbor];
                    tight[ix / 64] |= 1u64 << (ix % 64);
                }
                cover.push(AnchorCover {
                    reach: ATTACHMENT + SWITCH_LINK,
                    tight,
                });
            }
            if !certify_anchor_cover(&cover, cap) {
                return false;
            }
        }
        true
    }
}

/// A proven two-tier route through a common transit switch for every pair.
/// The NIC-to-switch map is local to one term and reused by its placements.
pub struct CommonSwitchCover {
    sites: DeviceSites,
    term: TermKey,
    nics: BTreeMap<(u32, u32), u32>,
}

impl CommonSwitchCover {
    /// The longest of the certified routes through one common neighbor.
    pub const MAX_HOPS: u32 = 2 * (ATTACHMENT + SWITCH_LINK);

    /// At most this many local NICs can have a four-hop route via one switch.
    pub fn local_fanout(&self) -> usize {
        let mut counts = BTreeMap::new();
        for &anchor in self.nics.values() {
            *counts.entry(anchor).or_insert(0usize) += 1;
        }
        counts.into_values().max().unwrap_or(0)
    }

    /// Concrete placement of the local switch that provides a certified
    /// two-hop attachment to this NIC. Its site ordinal is local to the prefix.
    pub fn attachment(&self, graph: &LocalGraphs, name: &str) -> Option<(Path, u32)> {
        let (path, owner, vertex) = graph.resolve_terminal(name)?;
        let pin = graph.info.get(owner)?.get(vertex as usize)?.pin?;
        let attachment = *graph.ids.get(&i64::from(self.term.0))?;
        let mut term = graph.root;
        let mut steps = path.iter();
        while term != attachment {
            let &(placement, _) = steps.next()?;
            term = graph.terms[term].children[placement].term;
        }
        let prefix = path[..path.len() - steps.len()].to_vec();
        let (device, _) = self.sites.device(
            self.term,
            steps.map(|&(placement, cell)| {
                let slot = graph.cell_of(term, placement, cell);
                term = graph.terms[term].children[placement].term;
                Some(slot)
            }),
        )?;
        Some((prefix, *self.nics.get(&(device, pin))?))
    }
}

/// Prove an upper bound from authenticated local cable and forwarding rows.
/// The caller supplies the intact physical partition of those same rows.
pub fn common_switch_cover(
    model: &Model,
    rows: &[TermRows],
    partitions: &Summary,
    cap: u32,
    valley_free: bool,
) -> Result<Option<CommonSwitchCover>> {
    if cap < 2 * ATTACHMENT {
        return Ok(None);
    }
    let Some(Backbone {
        cover,
        sites,
        ports,
        components,
    }) = switch_backbone(model, rows, partitions, true, |_, _, _, _| Some(()))?
    else {
        return Ok(None);
    };
    if !cover.proves(&ports, &components, cap, valley_free) {
        return Ok(None);
    }
    Ok(cover.attachment_term.map(|term| CommonSwitchCover {
        sites,
        term,
        nics: cover.nics,
    }))
}

/// Bound unrestricted paths between every pair of attachment switches on the
/// authenticated switch backbone. Each switch-to-switch link costs three
/// graph edges and both terminal attachments cost two edges each.
pub fn switch_backbone_hop_bound(
    model: &Model,
    rows: &[TermRows],
    partitions: &Summary,
    cap: u32,
) -> Result<bool> {
    let Some(budget) = cap.checked_sub(2 * ATTACHMENT) else {
        return Ok(false);
    };
    let Some(backbone) = switch_backbone(model, rows, partitions, true, |_, _, _, _| Some(()))?
    else {
        return Ok(false);
    };
    if backbone
        .cover
        .proves(&backbone.ports, &backbone.components, cap, false)
    {
        return Ok(true);
    }
    let depth = budget / SWITCH_LINK;
    Ok(backbone
        .components
        .values()
        .all(|anchors| anchors_within(&backbone.cover.switches, anchors, depth)))
}

/// Search each source once, stopping at the number of switch links the
/// budget allows. Parallel ports were deduplicated by attachment_components.
fn anchors_within(switches: &[Switch], anchors: &[u32], depth: u32) -> bool {
    use std::collections::VecDeque;

    for (index, &anchor) in anchors
        .iter()
        .enumerate()
        .take(anchors.len().saturating_sub(1))
    {
        let mut visited = BTreeSet::from([anchor]);
        let mut queue = VecDeque::from([(anchor, 0)]);
        while let Some((hub, steps)) = queue.pop_front() {
            if steps == depth {
                continue;
            }
            for &neighbor in &switches[hub as usize].neighbors {
                if visited.insert(neighbor) {
                    queue.push_back((neighbor, steps + 1));
                }
            }
        }
        if anchors[index + 1..]
            .iter()
            .any(|other| !visited.contains(other))
        {
            return false;
        }
    }
    true
}

/// Prove that each declared NIC domain is connected by usable network
/// attachments and switch-to-switch cables. Only the device quotient is kept.
/// The caller supplies the intact physical partition of those same rows.
pub fn proves_fabric_only_components(
    model: &Model,
    rows: &[TermRows],
    partitions: &Summary,
) -> Result<bool> {
    if !model.variant_contexts.is_empty()
        || !model.context_overrides.is_empty()
        || !model.placement_overrides.is_empty()
        || rows.iter().any(|row| {
            row.chains.iter().any(|chain| {
                chain
                    .attrs
                    .status
                    .as_deref()
                    .is_some_and(|status| !matches!(status, "active" | "degraded"))
            })
        })
    {
        return Ok(false);
    }
    Ok(switch_backbone(model, rows, partitions, false, |_, _, _, _| Some(()))?.is_some())
}

struct Backbone {
    cover: Cover,
    sites: DeviceSites,
    ports: BTreeMap<TermKey, DevicePorts>,
    components: BTreeMap<usize, Vec<u32>>,
}

fn switch_backbone(
    model: &Model,
    rows: &[TermRows],
    partitions: &Summary,
    retain_neighbors: bool,
    mut observe: impl FnMut(TermKey, Port, Port, &BTreeMap<TermKey, DevicePorts>) -> Option<()>,
) -> Result<Option<Backbone>> {
    if !complete_declared_nic_partition(&model.placement_counts, rows) {
        return Ok(None);
    }
    let mut domains = BTreeSet::new();
    let mut terminals = 0u128;
    for (counts, &copies) in &partitions.closed_by_counts {
        let mut endpoints = counts
            .iter()
            .filter(|((kind, _), _)| *kind == KIND_ENDPOINT);
        if let Some((&(_, domain), &count)) = endpoints.next() {
            if copies != 1 || !domains.insert(domain) || endpoints.next().is_some() {
                return Ok(None);
            }
            terminals += count;
        }
    }
    if domains.is_empty() {
        return Ok(None);
    }
    let source = ModelSource::new(model, model);
    let excluded = if retain_neighbors {
        BTreeSet::new()
    } else {
        let rows = rows.iter().map(|row| (row.id, row)).collect();
        let Some(excluded) = excluded_transit_terms(&source, model, &rows)? else {
            return Ok(None);
        };
        excluded
    };
    let mut ports = BTreeMap::new();
    for row in rows {
        let term = TermKey(u32::try_from(row.id)?);
        let mut evidence = DevicePorts::of(row);
        if !retain_neighbors {
            match source.kind(term)? {
                Some(ComponentKind::Computer) => evidence.direct.clear(),
                Some(ComponentKind::Switch) if !excluded.contains(&row.id) => {
                    evidence.nics.clear();
                    let switching_bar = evidence.crossbar.is_some_and(|id| {
                        row.vertices
                            .get(id as usize)
                            .is_some_and(|bar| bar.idx == id && bar.class == VClass::Switching)
                    });
                    if !switching_bar {
                        evidence.direct.clear();
                    }
                }
                _ => continue,
            }
        }
        ports.insert(term, evidence);
    }
    let sites = DeviceSites::of(model)?;
    let mut cover = Cover {
        retain_neighbors,
        ..Cover::default()
    };
    for row in rows {
        let term = TermKey(u32::try_from(row.id)?);
        if sites
            .visit_lanes(term, row, |a, b| {
                observe(term, a, b, &ports)?;
                cover.add(term, a, b, &ports, model, &sites)
            })
            .is_none()
        {
            return Ok(None);
        }
    }
    let Some(components) = cover.attachment_components(model, domains.len(), terminals) else {
        return Ok(None);
    };
    Ok(Some(Backbone {
        cover,
        sites,
        ports,
        components,
    }))
}

#[cfg(test)]
mod tests {
    use super::{anchors_within, Switch};

    #[test]
    fn switch_bound_checks_paths_between_all_attachment_switches() {
        let switches: Vec<_> = [vec![1, 3], vec![0, 2], vec![1], vec![0, 4], vec![3], vec![]]
            .into_iter()
            .map(|neighbors| Switch {
                kind: None,
                neighbors,
            })
            .collect();
        // Anchor zero is close to both others, which are four links apart.
        assert!(!anchors_within(&switches, &[0, 2, 4], 3));
        assert!(anchors_within(&switches, &[0, 2, 4], 4));
        assert!(!anchors_within(&switches, &[0, 5], 4));
        assert!(anchors_within(&switches, &[0], 0));
    }
}
