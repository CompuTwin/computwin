//! The forwarding fabric's connected components, reachability and degree, composed over the
//! unexpanded model (RT-ARCH-814 step 7f).
//!
//! Over the expansion budget there is no flat graph, but four design rows depend on its connected
//! components: `graph.full_mesh_reachability`, `graph.fabric_only_reachability`, the fabric part of
//! `graph.no_partitions`, and `graph.uniform_degree` on the port degrees of the switches. The
//! long-range part of the graph (members, switches, the cables between them) is the
//! [`SkeletonAll`] fact: one component per declared domain, with forwarding hubs and bookkeeping
//! anchors for direct terminal links. This module derives from it:
//!
//! - [`fabric_components`]: union-find over the hub *sites* (global, so two domains over one
//!   fabric merge) united by every edge class of every skeleton component; the members of each
//!   domain attach through the groups of their anchors. A member is a device with no crossbar, so
//!   two members are connected exactly when their anchors are in one class.
//! - the guards: every skeleton component is supported; each direct terminal link has a distinct pair
//!   of terminals, with either both in the same domain or one in the inferred NIC contract and one
//!   at a proved one-port switch; and the *link identity*: the lanes the merged
//!   skeleton holds are the lanes of every closed link (`paths::closed_flat`), so no cabled link is
//!   outside every declared domain. A guard that fails is `unsupported`, a named refusal and never
//!   a wrong row.
//! - [`switch_port_degrees`]: per (switch type, pin) the degree of its cabled ports, which is the
//!   forwarding spoke of the crossbar plus one per strand of the cable, summed over the closed
//!   link classes that end there.
//!
//! Members that no cable reaches are not in any group: each is a component of its own in the flat
//! graph (a computer port with no crossbar), counted as `unattached`.
use super::constraints::Whole;
use super::domains::{ClassBody, DomainSet, Domains};
use super::flat_order::{FlatVertexKey, VertexOrder};
use super::hop_runs::Sites;
use super::ids::LocalCell;
use super::paths::shared_closed_flat;
use super::skeleton::{site_path, strands_of, Renderer, SkeletonAll};
use super::wiring::WireSource;
use super::BuildCx;
use anyhow::{ensure, Context, Result};
use fabric_model::{identifier_escape::escape, normalized::TermKey};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// One connected component of the fabric.
#[derive(Debug, Clone, Default)]
pub struct FabricComponent {
    /// The hubs (switch sites with a crossbar of three or more ports) in it.
    pub hubs: u64,
    /// Per declared domain (its index in declaration order), the members attached in it.
    pub members: BTreeMap<usize, u128>,
    /// The global site ids of its hubs, sorted.
    pub hub_sites: Vec<u32>,
    /// Proved physical ports of one-port switches outside the inferred NIC contract.
    pub direct_peer_ports: u64,
    /// Per domain, the sorted disjoint inclusive position intervals of its member list that are
    /// attached in this component.
    pub intervals: BTreeMap<usize, Vec<(u64, u64)>>,
}

/// What one declared domain reaches.
#[derive(Debug, Clone, Default)]
pub struct DomainReach {
    pub name: String,
    /// Declared by the design (a domain the tool infers is not built by this module).
    pub declared: bool,
    pub members: u128,
    /// The indexes of the components its members are attached in, ascending.
    pub components: Vec<usize>,
    /// Members that no cable reaches: each is a component of its own.
    pub unattached: u128,
}

impl DomainReach {
    /// The parts the domain splits into: the components it is attached in and its lone members.
    pub fn parts(&self) -> u128 {
        self.components.len() as u128 + self.unattached
    }
}

#[derive(Debug, Clone, Default)]
pub struct FabricComponents {
    /// One entry per connected component of the fabric that holds a hub, by least hub site.
    pub components: Vec<FabricComponent>,
    /// Per declared domain, in declaration order.
    pub domains: Vec<DomainReach>,
    /// One-port switch placements reached by proved single-member direct links, by term.
    pub direct_switch_ports: BTreeMap<TermKey, u128>,
    /// Why the fabric cannot be composed, if it cannot (the row is then a named refusal).
    pub unsupported: Option<String>,
    /// Cabled links (cables, as `paths::closed_flat` counts them). The identity behind it: the
    /// group lanes and edge-class lanes of the merged skeleton, one for each strand of each cable,
    /// equal the strands of the closed links, else the fabric is unsupported.
    pub links: u128,
    /// With no declared domain: the NIC ports no cable reaches, each a one-member domain the tool
    /// infers and a component of its own (`DomainReach::unattached` is then zero).
    pub lone: u128,
}

impl FabricComponents {
    fn refused(why: impl Into<String>) -> Self {
        Self {
            unsupported: Some(why.into()),
            ..Default::default()
        }
    }

    /// The members no cable reaches, each a component of its own.
    pub fn lone_members(&self) -> u128 {
        self.lone + self.domains.iter().map(|d| d.unattached).sum::<u128>()
    }

    /// The components that hold a member of some domain, with the lone members each counted as one.
    /// The flat `no_partitions` cut counts exactly these (a member's component is a partition).
    pub fn member_components(&self) -> u128 {
        self.components
            .iter()
            .filter(|c| c.members.values().any(|n| *n > 0))
            .count() as u128
            + self.lone_members()
    }

    /// The member count of each cabled component that holds a member, in descending order. The
    /// lone members ([`Self::lone_members`]) are components of one member each, not listed here.
    pub fn component_sizes(&self) -> Vec<u128> {
        let mut sizes: Vec<u128> = self
            .components
            .iter()
            .map(|c| c.members.values().sum::<u128>())
            .filter(|n| *n > 0)
            .collect();
        sizes.sort_unstable_by(|a, b| b.cmp(a));
        sizes
    }
}

pub(super) struct Union {
    parent: Vec<u32>,
}

impl Union {
    pub(super) fn new(n: usize) -> Self {
        Self {
            parent: (0..n as u32).collect(),
        }
    }

    pub(super) fn find(&mut self, mut x: u32) -> u32 {
        while self.parent[x as usize] != x {
            let up = self.parent[self.parent[x as usize] as usize];
            self.parent[x as usize] = up;
            x = up;
        }
        x
    }

    pub(super) fn unite(&mut self, a: u32, b: u32) -> bool {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            // The lower index stays the root, so a class is named by its least hub.
            let (lo, hi) = if a < b { (a, b) } else { (b, a) };
            self.parent[hi as usize] = lo;
        }
        a != b
    }
}

/// The closed links (cables) and their strands: the cabled links of the design, and the lanes the
/// skeleton counts (a class holds a lane for each strand of each cable).
fn closed_lanes(cx: &BuildCx<'_>) -> Result<(u128, u128)> {
    let (mut cables, mut strands) = (0u128, 0u128);
    for (flat, &n) in shared_closed_flat(cx)?.iter() {
        cables += n;
        strands += n * u128::from(strands_of(cx, flat)?);
    }
    Ok((cables, strands))
}

/// Sample uncabled NICs in flat declaration order. Each subtree spans a contiguous
/// range of sites, so an attachment prefix count can skip fully attached subtrees.
pub(super) fn inferred_lone_paths(
    cx: &BuildCx<'_>,
    fc: &FabricComponents,
    limit: usize,
) -> Result<Vec<String>> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let attached = fc
        .components
        .iter()
        .filter_map(|component| component.intervals.get(&0))
        .flatten()
        .map(|&(lo, hi)| (u128::from(lo), u128::from(hi) + 1))
        .collect();
    sample_inferred_paths(
        cx,
        attached,
        fc.domains.first().map_or(0, |domain| domain.members),
        fc.lone,
        limit,
        false,
    )
}

pub(super) fn inferred_nic_paths(
    cx: &BuildCx<'_>,
    nics: u128,
    limit: usize,
) -> Result<Vec<String>> {
    sample_inferred_paths(cx, Vec::new(), 0, nics, limit, false)
}

/// Sample the NICs held by one inferred component in the flat domain's order.
pub(super) fn inferred_component_paths(
    cx: &BuildCx<'_>,
    fc: &FabricComponents,
    component: usize,
    limit: usize,
) -> Result<Vec<String>> {
    let component = &fc.components[component];
    let members = component.members.get(&0).copied().unwrap_or(0);
    let nics = fc.domains.first().map_or(0, |domain| domain.members) + fc.lone;
    let spans = component
        .intervals
        .get(&0)
        .into_iter()
        .flatten()
        .map(|&(lo, hi)| (u128::from(lo), u128::from(hi) + 1))
        .collect();
    let other = nics
        .checked_sub(members)
        .context("inferred component overcounts NICs")?;
    sample_inferred_paths(cx, spans, members, other, limit, true)
}

fn sample_inferred_paths(
    cx: &BuildCx<'_>,
    mut spans: Vec<(u128, u128)>,
    attached: u128,
    unselected: u128,
    limit: usize,
    sample_covered: bool,
) -> Result<Vec<String>> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let skeleton = cx.get::<SkeletonAll>(Whole)?;
    let names = &skeleton.inferred_pin_names;
    let width = names.len() as u128;
    let order = cx.get::<FlatVertexKey>(Whole)?;
    let root = cx.ids().root();

    spans.sort_unstable();
    let mut ends = Vec::with_capacity(spans.len());
    let mut total = 0;
    for (lo, hi) in spans {
        ensure!(
            ends.last().is_none_or(|&(_, prev_hi, _)| prev_hi <= lo),
            "inferred NIC attachment positions overlap"
        );
        ends.push((lo, hi, total));
        total += hi - lo;
    }
    let attached_before = |position| {
        let index = ends.partition_point(|&(lo, _, _)| lo < position);
        index.checked_sub(1).map_or(0, |i| {
            let (lo, hi, before) = ends[i];
            before + position.min(hi) - lo
        })
    };
    ensure!(
        total == attached,
        "inferred NIC attachment positions do not match the attached member count"
    );

    fn nic_count(
        cx: &BuildCx<'_>,
        order: &VertexOrder,
        term: TermKey,
        counts: &mut HashMap<TermKey, u128>,
    ) -> Result<u128> {
        if let Some(&count) = counts.get(&term) {
            return Ok(count);
        }
        let count = if let Some(info) = order.device(term) {
            if info.seq == super::flat_order::Seq::Compute {
                u128::from(info.ports)
            } else {
                0
            }
        } else {
            let sites = cx.get::<Sites>(term)?;
            let mut count = 0;
            for &(_, cell) in &sites.order {
                count += nic_count(cx, order, cx.ids().child(term, LocalCell(cell)), counts)?;
            }
            count
        };
        counts.insert(term, count);
        Ok(count)
    }

    let mut counts = HashMap::new();
    ensure!(
        nic_count(cx, &order, root, &mut counts)? == total + unselected,
        "inferred NIC inventory does not match the fabric member count"
    );
    let mut pending = vec![(root, 0u128)];
    let mut sample = Vec::new();
    while let Some((term, base)) = pending.pop() {
        let sites = cx.get::<Sites>(term)?;
        let count = counts[&term];
        let have = attached_before((base + u128::from(sites.count)) * width)
            - attached_before(base * width);
        ensure!(have <= count, "inferred NIC range overcounts attachments");
        if (sample_covered && have == 0) || (!sample_covered && have == count) {
            continue;
        }
        if let Some(info) = order.device(term) {
            let owner = site_path(cx, u64::try_from(base)?)?;
            let mut slots: Vec<_> = info
                .slots
                .iter()
                .filter(|(_, slot)| **slot < info.ports)
                .collect();
            slots.sort_unstable_by_key(|(_, slot)| **slot);
            for (name, _) in slots {
                let position = names
                    .binary_search(name)
                    .ok()
                    .map(|index| base * width + index as u128);
                let covered =
                    position.is_some_and(|p| attached_before(p + 1) != attached_before(p));
                if covered == sample_covered {
                    sample.push(format!("{owner}/{name}"));
                    if sample.len() == limit {
                        return Ok(sample);
                    }
                }
            }
        } else {
            // Site order follows natural names. Visit in declaration order
            // instead, as the flat contract lists NICs by device and slot.
            for (cell, &offset) in sites.offset.iter().enumerate().rev() {
                let child = cx.ids().child(term, LocalCell(cell as u32));
                if counts.get(&child).is_some_and(|&count| count != 0) {
                    pending.push((child, base + u128::from(offset)));
                }
            }
        }
    }
    ensure!(
        sample.len() as u128
            == (if sample_covered { attached } else { unselected }).min(limit as u128),
        "{}",
        if sample_covered {
            "inferred NIC names do not match the selected member count"
        } else {
            "inferred NIC gap names do not match the lone member count"
        }
    );
    Ok(sample)
}

/// The connected components of the fabric over every declared domain.
pub fn fabric_components(cx: &BuildCx<'_>) -> Result<FabricComponents> {
    let domains = cx.get::<Domains>(Whole)?;
    let inferred = domains.is_empty();
    let order = cx.get::<FlatVertexKey>(Whole)?;
    let skeleton = cx.get::<SkeletonAll>(Whole)?;
    if let Some(why) = &skeleton.unsupported {
        return Ok(FabricComponents::refused(why.clone()));
    }
    for component in &skeleton.components {
        if let Some(why) = &component.unsupported {
            return Ok(FabricComponents::refused(format!(
                "domain {}: {why}",
                component.key
            )));
        }
    }
    // The anchors of every component, numbered densely over their union.
    let mut sites: Vec<u32> = skeleton
        .components
        .iter()
        .flat_map(|c| c.hubs.iter().copied())
        .collect();
    let listed = sites.len();
    sites.sort_unstable();
    sites.dedup();
    let disjoint = sites.len() == listed;
    let mut union = Union::new(sites.len());
    let dense_of = |component: &super::skeleton::Component| -> Vec<u32> {
        component
            .hubs
            .iter()
            .map(|s| sites.binary_search(s).expect("a hub of the union") as u32)
            .collect()
    };
    // Edge classes, merged across components when two share hubs (one cabled link is one lane).
    let mut edge_lanes = 0u128;
    let mut shared: Vec<(u32, u32, u32, bool, u64)> = Vec::new();
    let mut dense: Vec<Vec<u32>> = Vec::with_capacity(skeleton.components.len());
    for component in &skeleton.components {
        let at = dense_of(component);
        for (index, e) in component.edges.iter().enumerate() {
            union.unite(at[e.lo as usize], at[e.hi as usize]);
            // The internal link between two chips of a composite switch joins hubs but is no cable.
            let mask = component.edge_chains[index];
            if mask != 0
                && (0..64)
                    .filter(|bit| mask >> bit & 1 == 1)
                    .all(|bit| skeleton.chains[bit].is_internal_link())
            {
                continue;
            }
            if disjoint {
                edge_lanes += u128::from(e.lanes);
            } else {
                shared.push((
                    component.hubs[e.lo as usize],
                    component.hubs[e.hi as usize],
                    e.hops,
                    e.mark,
                    e.lanes,
                ));
            }
        }
        dense.push(at);
    }
    if !disjoint {
        shared.sort_unstable();
        shared.dedup();
        edge_lanes = shared.iter().map(|e| u128::from(e.4)).sum();
    }
    let direct = direct_anchors(cx, &domains, &skeleton, &order)?;
    let anchors = direct.as_ref().ok();
    // The classes, named by their least anchor. Direct links have a component with no hub.
    let mut class_of_root: BTreeMap<u32, usize> = BTreeMap::new();
    let mut out = FabricComponents::default();
    let mut class_of: Vec<usize> = Vec::with_capacity(sites.len());
    for i in 0..sites.len() as u32 {
        let root = union.find(i);
        let next = class_of_root.len();
        let class = *class_of_root.entry(root).or_insert(next);
        if class == out.components.len() {
            out.components.push(FabricComponent::default());
        }
        let site = sites[i as usize];
        if anchors.is_none_or(|anchors| !anchors.sites.contains(&site)) {
            out.components[class].hubs += 1;
            out.components[class].hub_sites.push(site);
        }
        if let Some(&peer) = anchors.and_then(|anchors| anchors.single_peers.get(&site)) {
            out.components[class].direct_peer_ports += 1;
            *out.direct_switch_ports.entry(peer).or_default() += 1;
        }
        class_of.push(class);
    }
    // Additional direct pairs on one device site have their own hubless components.
    let mut direct_classes = BTreeMap::new();
    if let Ok(anchors) = &direct {
        for &key in &anchors.extra_pairs {
            direct_classes.insert(key, out.components.len());
            out.components.push(FabricComponent::default());
        }
    }
    // Members attach through the groups.
    let mut attached: BTreeMap<usize, u128> = BTreeMap::new();
    for (k, component) in skeleton.components.iter().enumerate() {
        for g in &component.groups {
            let anchor = g.anchor as usize;
            let class = direct_classes
                .get(&(component.domain, component.hubs[anchor]))
                .copied()
                .unwrap_or(class_of[dense[k][anchor] as usize]);
            let c = &mut out.components[class];
            *c.members.entry(component.domain).or_default() += u128::from(g.count);
            c.intervals
                .entry(component.domain)
                .or_default()
                .extend(g.intervals.iter().copied());
            *attached.entry(component.domain).or_default() += u128::from(g.count);
        }
    }
    for c in &mut out.components {
        for list in c.intervals.values_mut() {
            list.sort_unstable();
            let mut joined: Vec<(u64, u64)> = Vec::with_capacity(list.len());
            for (lo, hi) in list.drain(..) {
                match joined.last_mut() {
                    Some(last) if lo <= last.1.saturating_add(1) => last.1 = last.1.max(hi),
                    _ => joined.push((lo, hi)),
                }
            }
            *list = joined;
        }
    }
    if inferred {
        // The domain the tool infers: the NIC ports some cable reaches, and one more domain of one
        // member for each NIC port no cable reaches.
        let mut nics = 0u128;
        for term in cx.ids().keys() {
            if cx.kind(term)? != Some(fabric_verilog::specification::ComponentKind::Computer) {
                continue;
            }
            let Some(info) = order.device(term) else {
                continue;
            };
            if info.nvlink_ports > 0 {
                return Ok(FabricComponents::refused(
                    "the design declares no reachability domain and has computers with NVLink ports",
                ));
            }
            nics += cx.ids().block(term).placements * u128::from(info.ports);
        }
        if nics == 0 {
            return Ok(FabricComponents::refused(
                "the design has no compute NIC and declares no reachability domain: the nicless reachability rows are not composed",
            ));
        }
        let have = attached.get(&0).copied().unwrap_or(0);
        ensure!(have <= nics, "{have} attached NIC ports of {nics}");
        out.lone = nics - have;
        if have > 0 {
            out.domains.push(DomainReach {
                name: "inferred".to_owned(),
                declared: false,
                members: have,
                components: out
                    .components
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| c.members.contains_key(&0))
                    .map(|(i, _)| i)
                    .collect(),
                unattached: 0,
            });
        }
    }
    if !inferred {
        for component in &skeleton.components {
            let domain = component.domain;
            let key = &component.key;
            let (class, _) = domains
                .instance_at_key(cx, key)?
                .with_context(|| format!("domain {key} has no declared placement"))?;
            let members = domains.len(class);
            let have = attached.get(&domain).copied().unwrap_or(0);
            ensure!(
                have <= members,
                "domain {key} has {have} attached members of {members}"
            );
            let components = out
                .components
                .iter()
                .enumerate()
                .filter(|(_, c)| c.members.contains_key(&domain))
                .map(|(i, _)| i)
                .collect();
            out.domains.push(DomainReach {
                name: key.clone(),
                declared: true,
                members,
                components,
                unattached: members - have,
            });
        }
    }
    // A member no cable reaches is a component of its own only when it is a port of a computer:
    // a part joined by something other than a cable (an internal link between pads) is not.
    if let Some(why) = unattached_members_refused(cx, &domains, &out)? {
        out.unsupported = Some(why);
        return Ok(out);
    }
    // The link identity: the lanes the skeleton holds (each edge class once however many domains
    // reach it, and the terminal chains of the members) are the lanes of every closed link.
    let extra = anchors.map_or(0, |_| skeleton.stats.inferred_direct_lanes);
    let held = edge_lanes + skeleton.stats.terminal_lanes + extra;
    let (cables, lanes) = closed_lanes(cx)?;
    out.links = cables;
    if lanes > held {
        out.unsupported = Some(format!(
            "{} cabled links are outside every declared domain",
            lanes - held
        ));
    } else if lanes < held {
        out.unsupported = Some(format!(
            "the skeleton holds {held} lanes and the closed links {lanes}"
        ));
    } else if let Err(why) = direct {
        out.unsupported = Some(why);
    }
    Ok(out)
}

/// Disconnected terminal pairs can share a device site. The first pair uses the site's
/// component and each additional proven pair gets an independent, hubless component.
#[derive(Default)]
struct DirectAnchors {
    sites: BTreeSet<u32>,
    extra_pairs: Vec<(usize, u32)>,
    single_peers: BTreeMap<u32, TermKey>,
}

fn direct_anchors(
    cx: &BuildCx<'_>,
    domains: &DomainSet,
    skeleton: &super::skeleton::SkeletonOf,
    order: &VertexOrder,
) -> Result<Result<DirectAnchors, String>> {
    use super::wiring::{lane_path, Locator};

    let mut direct = DirectAnchors::default();
    if skeleton.stats.direct_links == 0 {
        return Ok(Ok(direct));
    }
    let mut pairs = Vec::new();
    let mut shared = BTreeSet::new();
    let mut peer_ports = BTreeSet::new();
    for component in &skeleton.components {
        let refused = || {
            format!(
                "domain {} does not hold a unique pair of terminals at each direct link anchor",
                component.key
            )
        };
        let mut by_anchor = BTreeMap::<u32, [Option<u64>; 2]>::new();
        for group in &component.groups {
            let Some(end) = group.direct_end() else {
                continue;
            };
            let [(lo, hi)] = group.intervals.as_slice() else {
                return Ok(Err(refused()));
            };
            let slot = &mut by_anchor.entry(group.anchor).or_default()[end];
            if group.count != 1 || lo != hi || slot.replace(*lo).is_some() {
                return Ok(Err(refused()));
            }
        }
        for (anchor, ends) in by_anchor {
            let site = component.hubs[anchor as usize];
            let new_site = direct.sites.insert(site);
            if let [Some(near), Some(far)] = ends {
                if !new_site {
                    if direct.single_peers.contains_key(&site) {
                        return Ok(Err(refused()));
                    }
                    shared.insert(site);
                }
                pairs.push((site, component.domain, [near, far]));
                continue;
            }
            if !domains.is_empty() || !new_site {
                return Ok(Err(refused()));
            }
            let (position, member_is_near) = match ends {
                [Some(member), None] => (member, true),
                [None, Some(member)] => (member, false),
                _ => return Ok(Err(refused())),
            };
            let Some((term, pin)) =
                inferred_direct_peer(cx, skeleton, order, site, position, member_is_near)?
            else {
                return Ok(Err(refused()));
            };
            if !peer_ports.insert(pin) {
                return Ok(Err(refused()));
            }
            direct.single_peers.insert(site, term);
        }
    }
    let count = pairs.len() + direct.single_peers.len();
    if count as u64 != skeleton.stats.direct_links {
        return Ok(Err(format!(
            "the skeleton holds {count} direct terminal pairs for {} closed direct links",
            skeleton.stats.direct_links
        )));
    }
    // A shared site or a site with a nonmember peer cannot also stand for a forwarding hub.
    if (!shared.is_empty() || !direct.single_peers.is_empty())
        && skeleton.components.iter().any(|c| {
            let contains = |index: u32| {
                let site = c.hubs[index as usize];
                shared.contains(&site) || direct.single_peers.contains_key(&site)
            };
            c.edges.iter().any(|e| contains(e.lo) || contains(e.hi))
                || c.groups
                    .iter()
                    .any(|g| g.direct_end().is_none() && contains(g.anchor))
        })
    {
        return Ok(Err(
            "a shared direct terminal site also carries a forwarding path".into(),
        ));
    }
    if shared.is_empty() {
        return Ok(Ok(direct));
    }
    let locator = Locator::new(cx);
    pairs.retain(|(site, _, _)| shared.contains(site));
    pairs.sort_unstable();
    for at_site in pairs.chunk_by(|a, b| a.0 == b.0) {
        let mut used = BTreeSet::new();
        for (i, &(site, domain, positions)) in at_site.iter().enumerate() {
            let key = &skeleton.components[domain].key;
            let (class, instance) = domains
                .instance_at_key(cx, key)?
                .with_context(|| format!("domain {key} has no declared placement"))?;
            let pin = |position| -> Result<_> {
                let name = domains.report_member_at(cx, class, instance, u128::from(position))?;
                let (owner, port) = name
                    .rsplit_once('/')
                    .ok_or_else(|| anyhow::anyhow!("no device for {name}"))?;
                locator.terminal(&locator.locate(owner)?, port)
            };
            let [near, far] = positions;
            let (near, far) = (pin(near)?, pin(far)?);
            if !lane_path(cx, &near)?.is_some_and(|path| path.end == far)
                || !used.insert(near)
                || !used.insert(far)
            {
                return Ok(Err(format!(
                    "domain {key} does not identify a distinct direct terminal pair"
                )));
            }
            if i > 0 {
                direct.extra_pairs.push((domain, site));
            }
        }
    }
    Ok(Ok(direct))
}

fn inferred_direct_peer(
    cx: &BuildCx<'_>,
    skeleton: &super::skeleton::SkeletonOf,
    order: &VertexOrder,
    site: u32,
    position: u64,
    member_is_near: bool,
) -> Result<Option<(TermKey, super::wiring::Pinned)>> {
    use super::{
        hop_runs::decode,
        wiring::{lane_path, terminal_from},
    };
    use fabric_verilog::specification::ComponentKind;

    let width = skeleton.inferred_pin_names.len() as u64;
    if width == 0 {
        return Ok(None);
    }
    let root = cx.ids().root();
    let member = decode(cx, root, position / width)?
        .into_iter()
        .map(|(_, cell)| cell)
        .collect::<Vec<_>>();
    let pin = terminal_from(
        cx,
        root,
        &member,
        &skeleton.inferred_pin_names[(position % width) as usize],
    )?;
    let Some(path) = lane_path(cx, &pin)? else {
        return Ok(None);
    };
    let near = if member_is_near {
        &path.start
    } else {
        &path.end
    };
    let anchor = decode(cx, root, u64::from(site))?;
    if !anchor.iter().map(|(_, cell)| cell).eq(near.chain.iter()) {
        return Ok(None);
    }
    let term = path
        .end
        .chain
        .iter()
        .fold(root, |parent, &cell| cx.ids().child(parent, cell));
    let one_port = order.device(term).is_some_and(|device| {
        device.ports == 1 && !device.nvswitch && !device.nvlink_envelope && !device.composite
    });
    Ok((one_port && cx.kind(term)? == Some(ComponentKind::Switch)).then_some((term, path.end)))
}

/// Declarations are relative to one placement. Every member box has the same
/// owner type throughout its cell runs, including boxes of an included declaration.
fn declaration_has_only_computers(
    cx: &BuildCx<'_>,
    order: &VertexOrder,
    declarations: &[super::domains::Decl],
    root: usize,
) -> Result<bool> {
    let mut visited = BTreeSet::new();
    let mut pending = vec![root];
    while let Some(index) = pending.pop() {
        if !visited.insert(index) {
            continue;
        }
        let declaration = &declarations[index];
        for (tail, levels) in declaration.own.boxes() {
            let owner = levels
                .last()
                .map_or(declaration.term, |hop| hop.parent.child);
            if owner == cx.ids().root()
                || tail.is_empty()
                || tail.contains('/')
                || !isolated_computer_ports(cx, order, owner)?
            {
                return Ok(false);
            }
        }
        pending.extend(declaration.includes.iter().map(|(_, child)| *child));
    }
    Ok(true)
}

/// Why the members of a declared domain that no cable reaches cannot be taken for lone components
/// (`None` when each is a port of a computer, which has no connection inside the device).
fn unattached_members_refused(
    cx: &BuildCx<'_>,
    domains: &DomainSet,
    fc: &FabricComponents,
) -> Result<Option<String>> {
    let total: u128 = fc.domains.iter().map(|d| d.unattached).sum();
    if total == 0 {
        return Ok(None);
    }
    let order = cx.get::<FlatVertexKey>(Whole)?;
    let mut computer_declarations = HashMap::new();
    for (d, reach) in fc.domains.iter().enumerate() {
        if reach.unattached == 0 || !reach.declared {
            continue;
        }
        let key = &reach.name;
        let (class, instance) = domains
            .instance_at_key(cx, key)?
            .with_context(|| format!("domain {key} has no declared placement"))?;
        if let ClassBody::Decl(decl) = domains.classes[class].body {
            let proved = match computer_declarations.entry(decl) {
                std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
                std::collections::hash_map::Entry::Vacant(entry) => *entry.insert(
                    declaration_has_only_computers(cx, &order, &domains.decls, decl)?,
                ),
            };
            if proved {
                continue;
            }
        }
        // The positions no component holds, in order.
        let mut held: Vec<(u64, u64)> = fc
            .components
            .iter()
            .filter_map(|c| c.intervals.get(&d))
            .flatten()
            .copied()
            .collect();
        held.sort_unstable();
        let mut next = 0u128;
        let mut gaps: Vec<(u128, u128)> = Vec::new();
        for (lo, hi) in held {
            if u128::from(lo) > next {
                gaps.push((next, u128::from(lo) - 1));
            }
            next = next.max(u128::from(hi) + 1);
        }
        if next < reach.members {
            gaps.push((next, reach.members - 1));
        }
        for (lo, hi) in gaps {
            for position in lo..=hi {
                let path = domains.report_member_at(cx, class, instance, position)?;
                if !owner_is_computer(cx, &order, &path)? {
                    return Ok(Some(format!(
                        "{path}, a member of domain {}, has no cable and is no port of a computer",
                        reach.name
                    )));
                }
            }
        }
    }
    Ok(None)
}

/// Whether the device that owns the terminal at `path` is a computer with no NVLink ports.
fn owner_is_computer(
    cx: &BuildCx<'_>,
    order: &super::flat_order::VertexOrder,
    path: &str,
) -> Result<bool> {
    let ids = cx.ids();
    let Some((mut rest, _)) = path.rsplit_once('/') else {
        return Ok(false);
    };
    let mut at = ids.root();
    while !rest.is_empty() {
        let table = ids.paths(at);
        let found = (0..ids.block(at).cells.len()).find_map(|c| {
            let name = table.render(LocalCell(c as u32));
            let inside = rest == name
                || rest
                    .strip_prefix(name.as_str())
                    .is_some_and(|r| r.starts_with('/'));
            inside.then_some((c, name))
        });
        let Some((c, name)) = found else {
            return Ok(false);
        };
        at = ids.child(at, LocalCell(c as u32));
        rest = rest[name.len()..].trim_start_matches('/');
    }
    isolated_computer_ports(cx, order, at)
}

fn isolated_computer_ports(cx: &BuildCx<'_>, order: &VertexOrder, at: TermKey) -> Result<bool> {
    Ok(
        cx.kind(at)? == Some(fabric_verilog::specification::ComponentKind::Computer)
            && order.device(at).is_some_and(|d| d.nvlink_ports == 0),
    )
}

/// The `k` least member paths of domain `d` attached in component `c`, in natural path order.
///
/// The member list of a domain is sorted, so the least members are the least positions: the
/// intervals are walked in order and only the `k` members are named.
pub fn least_members(
    cx: &BuildCx<'_>,
    fc: &FabricComponents,
    c: usize,
    d: usize,
    k: usize,
) -> Result<Vec<String>> {
    let domains = cx.get::<Domains>(Whole)?;
    ensure!(
        !domains.is_empty(),
        "the members of the inferred domain have no sorted list to name them from"
    );
    let Some(list) = fc.components.get(c).and_then(|c| c.intervals.get(&d)) else {
        return Ok(Vec::new());
    };
    if k == 0 || list.is_empty() {
        return Ok(Vec::new());
    }
    let key = &fc.domains[d].name;
    let (class, instance) = domains
        .instance_at_key(cx, key)?
        .with_context(|| format!("domain {key} has no declared placement"))?;
    let mut out = Vec::new();
    'walk: for (lo, hi) in list {
        for position in *lo..=*hi {
            if out.len() == k {
                break 'walk;
            }
            out.push(domains.report_member_at(cx, class, instance, u128::from(position))?);
        }
    }
    Ok(out)
}

/// Device labels for the physical hubs of this component, in site order.
pub(super) fn hub_paths(cx: &BuildCx<'_>, component: &FabricComponent) -> Result<Vec<String>> {
    if component.hub_sites.is_empty() {
        return Ok(Vec::new());
    }
    let renderer = cx.get::<Renderer>(Whole)?;
    Ok(component
        .hub_sites
        .iter()
        .map(|&site| renderer.path(u64::from(site), None))
        .collect())
}

/// The `k` least hub paths of component `c`, in natural path order.
pub fn least_hubs(
    cx: &BuildCx<'_>,
    fc: &FabricComponents,
    c: usize,
    k: usize,
) -> Result<Vec<String>> {
    let Some(component) = fc.components.get(c) else {
        return Ok(Vec::new());
    };
    let mut paths = hub_paths(cx, component)?;
    paths.sort_by(|a, b| fabric_model::path_order::compare_paths(a, b));
    paths.truncate(k);
    Ok(paths)
}

/// The cabled switch ports of one tier by degree.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TierDegrees {
    /// The tier's ordinal in the design's tier table.
    pub ordinal: u32,
    pub name: String,
    /// Cabled ports of the tier.
    pub ports: u128,
    /// Degree (the forwarding spoke plus one per strand) to the number of ports with it.
    pub degrees: BTreeMap<u32, u128>,
}

/// What one (switch type, pin) holds: the degree of its cabled ports and how many.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinDegree {
    pub switch_type: String,
    pub pin: String,
    pub tier: u32,
    pub degree: u32,
    pub ports: u128,
}

#[derive(Debug, Clone, Default)]
pub struct DegreeGroups {
    /// Per tier of the design's table that has a cabled port, in tier order.
    pub tiers: Vec<TierDegrees>,
    /// Per (switch type, pin, degree), in that order.
    pub pins: Vec<PinDegree>,
}

impl DegreeGroups {
    /// The tiers whose cabled ports do not all have one degree, in tier order.
    pub fn non_uniform(&self) -> Vec<&TierDegrees> {
        self.tiers.iter().filter(|t| t.degrees.len() > 1).collect()
    }
}

/// The degree of the cabled ports of every tiered switch, per (switch type, pin).
pub fn switch_port_degrees(cx: &BuildCx<'_>) -> Result<DegreeGroups> {
    use fabric_verilog::specification::{ComponentKind, SwitchTier};
    let order = cx.get::<FlatVertexKey>(Whole)?;
    // The tier of every switch type that is a fabric tier (an NVLink enclosure is not).
    let mut tier_of: BTreeMap<u32, SwitchTier> = BTreeMap::new();
    for term in cx.ids().keys() {
        let bound = cx.get::<super::parts::Bound>(term)?;
        let Some(bound) = super::parts::bound_of(&bound) else {
            continue;
        };
        let spec = &bound.specification;
        if spec.kind != ComponentKind::Switch || spec.switch_tier == Some(SwitchTier::Nvlink) {
            continue;
        }
        if let Some(tier) = spec.switch_tier {
            tier_of.insert(term.0, tier);
        }
    }
    let table = crate::verilog::switch_tier_table(tier_of.values().copied())?;
    let ordinal_of = |tier: SwitchTier| -> Result<u32> {
        let name = serde_json::to_value(tier)?;
        let name = name.as_str().unwrap_or_default();
        table
            .iter()
            .position(|t| t.name == name)
            .map(|p| p as u32)
            .ok_or_else(|| anyhow::anyhow!("tier {name} is not in the tier table"))
    };
    let mut pins: BTreeMap<(String, String, u32, u32), u128> = BTreeMap::new();
    for (flat, &n) in shared_closed_flat(cx)?.iter() {
        // A link with no cable (an internal link) puts no cable edge on its ports.
        if !flat.steps.iter().any(|s| s.cable) {
            continue;
        }
        let strands = strands_of(cx, flat)?;
        for end in [flat.a, flat.b] {
            let Some(tier) = tier_of.get(&end.0 .0) else {
                continue;
            };
            let Some(info) = order.device(end.0) else {
                continue;
            };
            let faces = cx.get::<super::routes::Faces>(end.0)?;
            let Some((terminal, face)) = faces.get(end.1 as usize) else {
                continue;
            };
            // The flat tier summary reads switch-port vertices only. Other cabled faces
            // of the same switch are internal terminal vertices and have no tier.
            if !face.fabric_port {
                continue;
            }
            let spoke = u32::from(info.ports >= 2);
            let key = (
                cx.ids().name(end.0).to_owned(),
                escape(terminal),
                ordinal_of(*tier)?,
                spoke + strands,
            );
            *pins.entry(key).or_default() += n;
        }
    }
    let mut out = DegreeGroups::default();
    let mut tiers: BTreeMap<u32, TierDegrees> = BTreeMap::new();
    for ((switch_type, pin, tier, degree), ports) in pins {
        let entry = tiers.entry(tier).or_insert_with(|| TierDegrees {
            ordinal: tier,
            name: table[tier as usize].name.clone(),
            ..Default::default()
        });
        entry.ports += ports;
        *entry.degrees.entry(degree).or_default() += ports;
        out.pins.push(PinDegree {
            switch_type,
            pin,
            tier,
            degree,
            ports,
        });
    }
    out.tiers = tiers.into_values().collect();
    Ok(out)
}
