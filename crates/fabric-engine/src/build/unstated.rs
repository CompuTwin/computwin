//! The unstated figures a latency domain reaches, per term (RT-ARCH-1007).
//!
//! The flat check lists, per `(component, term)` of an unstated figure, how many instances lack it
//! and the first of them. The instances are the connections (a cable, a panel or an optic with no
//! stated figure: one flat connection is one instance however many strands it has) and the
//! forwarding devices (a hub whose port has no stated forwarding latency). Here they are counted
//! from the closed links of each term, never by listing the placements of a term:
//!
//! * a hub `h` of the component is decoded to the chain of terms above it with its site number
//!   inside each ([`super::hop_runs::Sites`]); the classes of a term whose low end is that site
//!   are the lanes between `h` and a higher hub, and the groups whose anchor it is are the
//!   terminals behind it. A class counts once, at its low end, so a connection is counted once
//!   however many chains reach it (RT-ARCH-1007: never twice);
//! * the figures of a link are the link's own (counted per connection) and the forwarding figures
//!   of its two ends (counted per device, once for every hub with a port that lacks it);
//! * the first instance of a figure is the one first in design order (the natural order of the
//!   cell names, which is the site order): a device by its site, a connection by its lowest hub
//!   end, then its other end, then its name. A connection is named source first as the flat
//!   lowering wrote it ([`orient`]).
//!
//! The path spread reads the same figures restricted to the minimum-hop paths of the marked pairs
//! ([`Marking`]): the classes between the anchors of a marked pair and their common hop-tight
//! hubs, and the chains of the marked parts.
use super::domains::ClaimSet;
use super::hop_runs::{GroupKind, HopRuns, Sites};
use super::latency_fold::Marking;
use super::reported_paths::weighted_fabric::WeightedFabric;
use super::reported_paths::{LaneInfo, LinkGaps, Reporter};
use super::skeleton::{site_path, Component, Meta};
use super::BuildCx;
use crate::verilog_latency::{design_order, FoldSpread, FoldTally};
use anyhow::{Context, Result};
use fabric_model::latency::LatencyUnstated;
use fabric_model::normalized::TermKey;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

type Key = (String, String);

const FORWARDING: &str = "forwarding_latency";

/// The device at the front of a port path.
fn owner_of(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(owner, _)| owner)
}

/// The two ends of a connection in the order the flat lowering wrote them: a connection composed
/// through panels starts at the end whose path is the smaller (byte order), a single cable at its
/// first end.
pub(crate) fn orient(lane: &LaneInfo) -> (String, String) {
    let (a, b) = (lane.from.clone(), lane.to.clone());
    if lane.instances.len() > 1 {
        if b < a {
            return (b, a);
        }
        return (a, b);
    }
    if lane.from_first_end {
        (a, b)
    } else {
        (b, a)
    }
}

/// One class of a term placed under a hub: `lanes` chains between the hubs at the sites `lo < hi`.
struct ClassItem {
    lo: u64,
    hi: u64,
    link: u32,
    lanes: u64,
    /// For an internal link of a composite switch: the switch's term and the chips it joins.
    internal: Option<(TermKey, u32, u32)>,
}

/// The terminals behind an anchor under one link.
struct GroupItem {
    anchor: u64,
    kind: GroupKind,
    link: u32,
    count: u64,
    first: u64,
}

/// Where the first instance of a connection figure may be.
enum Other {
    /// The hub at a higher site (the other end of a class).
    Hub(u64),
    /// A terminal device by its path.
    Terminal(String),
}

#[derive(Default)]
struct ConnAcc {
    count: u64,
    hub: Option<u64>,
    others: Vec<Other>,
}

impl ConnAcc {
    fn add(&mut self, count: u64, hub: u64, other: Other) {
        self.count += count;
        match self.hub {
            Some(best) if best < hub => {}
            Some(best) if best == hub => self.others.push(other),
            _ => {
                self.hub = Some(hub);
                self.others.clear();
                self.others.push(other);
            }
        }
    }
}

#[derive(Default)]
struct Acc {
    connections: BTreeMap<Key, ConnAcc>,
    /// The instances by path that are no connection: a forwarding device, an internal edge.
    named: BTreeMap<Key, BTreeSet<String>>,
}

/// The path of the device at a site, with the chip's id below it for a composite switch.
struct Names {
    cache: HashMap<u64, String>,
    /// Per site: whether its device is a crossbar (a chip of a composite switch is not: the flat
    /// graph has no crossbar for the switch).
    crossbar: HashMap<u64, bool>,
}

impl Names {
    fn device(&mut self, cx: &BuildCx<'_>, site: u64) -> Result<String> {
        if let Some(found) = self.cache.get(&site) {
            return Ok(found.clone());
        }
        let (mut at, mut rel) = (cx.ids().root(), site);
        loop {
            let sites = cx.get::<Sites>(at)?;
            if sites.order.is_empty() {
                break;
            }
            let i = sites.order.partition_point(|(first, _)| *first <= rel);
            let (first, cell) = sites.order[i - 1];
            rel -= first;
            at = cx.ids().child(at, super::LocalCell(cell));
        }
        let mut name = site_path(cx, site)?;
        let composite = super::composite_steps::composite_steps(cx, at)?;
        if let Some(steps) = &composite {
            name = format!("{name}/{}", steps.chips[rel as usize]);
        }
        self.cache.insert(site, name.clone());
        self.crossbar.insert(site, composite.is_none());
        Ok(name)
    }

    /// Whether the device at `site` is a crossbar of the flat graph.
    fn is_crossbar(&mut self, cx: &BuildCx<'_>, site: u64) -> Result<bool> {
        if !self.crossbar.contains_key(&site) {
            self.device(cx, site)?;
        }
        Ok(self.crossbar[&site])
    }

    /// The two sites of a connection in the order the example ranks them: the crossbar first
    /// when only one end is one, else the lower site.
    fn ends(&mut self, cx: &BuildCx<'_>, a: u64, b: u64) -> Result<(u64, u64)> {
        let (ha, hb) = (self.is_crossbar(cx, a)?, self.is_crossbar(cx, b)?);
        Ok(match (ha, hb) {
            (true, false) => (a, b),
            (false, true) => (b, a),
            _ if a <= b => (a, b),
            _ => (b, a),
        })
    }

    /// The tray path of the composite switch whose chip is at `site`.
    fn tray(&mut self, cx: &BuildCx<'_>, site: u64) -> Result<String> {
        site_path(cx, site)
    }
}

/// Fill the unstated figures of a domain's tally and of its path spread.
pub(in crate::build) fn fill(
    cx: &BuildCx<'_>,
    rep: &Reporter<'_, '_, '_>,
    set: &ClaimSet,
    component: &Component,
    chains: &[Meta],
    marking: &Marking,
    fabric: Option<&WeightedFabric>,
    tally: &mut FoldTally,
) -> Result<()> {
    let mut idle_exports = fabric
        .into_iter()
        .flat_map(WeightedFabric::idle_export_gaps)
        .peekable();
    if component.gaps.is_empty() && idle_exports.peek().is_none() {
        return Ok(());
    }
    let (classes, groups) = collect(cx, component)?;
    let mut links: HashMap<u32, Arc<LinkGaps>> = HashMap::new();
    let mut gaps_of = |link: u32| -> Result<Arc<LinkGaps>> {
        if let Some(found) = links.get(&link) {
            return Ok(Arc::clone(found));
        }
        let found = Arc::new(rep.link_gaps(link)?);
        links.insert(link, Arc::clone(&found));
        Ok(found)
    };

    // The whole domain: every class and every group the component reaches.
    let mut names = Names {
        cache: HashMap::new(),
        crossbar: HashMap::new(),
    };
    let mut all = Acc::default();
    for class in &classes {
        add_class(cx, &mut names, &mut gaps_of, class, &mut all)?;
    }
    for group in &groups {
        add_group(cx, &mut names, &mut gaps_of, group, &mut all)?;
    }
    let (part, term) = super::composite_steps::INTERNAL_GAP;
    for path in idle_exports {
        all.named
            .entry((part.to_owned(), term.to_owned()))
            .or_default()
            .insert(path.to_owned());
    }
    tally.unstated = report(cx, rep, all)?;

    // The minimum-hop paths of the marked pairs.
    if let FoldSpread::Unknown { unstated, .. } = &mut tally.path_spread {
        let selected = select(component, marking);
        let mut marked = Acc::default();
        for class in &classes {
            let (x, y) = (dense(component, class.lo), dense(component, class.hi));
            let length = if class.internal.is_some() {
                super::hop_runs::INTERNAL_LINK_HOPS
            } else {
                3
            };
            if !marking.hub_edges.contains(&(x.min(y), x.max(y), length))
                && !selected.contains(x, y)
            {
                continue;
            }
            add_class(cx, &mut names, &mut gaps_of, class, &mut marked)?;
        }
        for (at, part) in component.parts.iter().enumerate() {
            if !marking.parts[at] {
                continue;
            }
            let anchor =
                u64::from(component.hubs[component.groups[part.group as usize].anchor as usize]);
            let chain = &chains[part.chain as usize];
            let first = part.intervals.first().map_or(0, |i| i.0);
            let owner = owner_of(&set.member_at(component.domain, u128::from(first))?).to_owned();
            for (component_name, term) in &chain.gaps {
                let key = (component_name.clone(), term.clone());
                if term == FORWARDING {
                    let name = names.device(cx, anchor)?;
                    marked.named.entry(key).or_default().insert(name);
                } else if (key.0.as_str(), key.1.as_str()) == super::composite_steps::INTERNAL_GAP {
                    // The internal edge of a composite switch's port: named by the port (the
                    // groups at this anchor say which).
                    for group in groups
                        .iter()
                        .filter(|g| g.anchor == anchor && g.kind == GroupKind::Anchored)
                    {
                        let gaps = gaps_of(group.link)?;
                        if let Some(port) = &gaps.first_port {
                            let tray = names.tray(cx, anchor)?;
                            marked
                                .named
                                .entry(key.clone())
                                .or_default()
                                .insert(format!("{tray}/{port}"));
                        }
                    }
                } else {
                    // A port of a composite switch is no crossbar end: the lower of the two
                    // devices leads (the terminal's site is the least of the groups' at this anchor).
                    let mut lead = (anchor, owner.clone());
                    if !names.is_crossbar(cx, anchor)? {
                        let terminal = groups
                            .iter()
                            .filter(|g| g.anchor == anchor && g.kind == GroupKind::Anchored)
                            .map(|g| g.first)
                            .min();
                        if let Some(terminal) = terminal.filter(|t| *t < anchor) {
                            lead = (terminal, site_path(cx, anchor)?);
                        }
                    }
                    marked.connections.entry(key).or_default().add(
                        part.count,
                        lead.0,
                        Other::Terminal(lead.1),
                    );
                }
            }
        }
        *unstated = report(cx, rep, marked)?;
    }
    Ok(())
}

/// Add a class: the connections it carries, the figures of its two ends, or the edges of an
/// internal link of a composite switch.
fn add_class(
    cx: &BuildCx<'_>,
    names: &mut Names,
    gaps_of: &mut dyn FnMut(u32) -> Result<Arc<LinkGaps>>,
    class: &ClassItem,
    acc: &mut Acc,
) -> Result<()> {
    if let Some((tray, lo, hi)) = class.internal {
        let steps = super::composite_steps::composite_steps(cx, tray)?
            .context("an internal link closes in a composite switch")?;
        let links = steps.links_between(lo, hi);
        anyhow::ensure!(
            links.len() as u64 == class.lanes,
            "the internal class has different physical links"
        );
        let device = site_path(cx, class.lo)?;
        let internal_key = (
            super::composite_steps::INTERNAL_GAP.0.to_owned(),
            super::composite_steps::INTERNAL_GAP.1.to_owned(),
        );
        for link in links {
            for port in &link.ports {
                acc.named
                    .entry(internal_key.clone())
                    .or_default()
                    .insert(format!("{device}/{}/{port}", link.link));
            }
            for (end, chip) in [(0usize, class.lo), (1, class.hi)] {
                let name = names.device(cx, chip)?;
                for key in &link.chip_gaps[end] {
                    acc.named
                        .entry(key.clone())
                        .or_default()
                        .insert(name.clone());
                }
            }
            for key in &link.link_gaps {
                acc.named
                    .entry(key.clone())
                    .or_default()
                    .insert(format!("{device}/{}", link.link));
            }
        }
        return Ok(());
    }
    let gaps = gaps_of(class.link)?;
    let (first, second) = names.ends(cx, class.lo, class.hi)?;
    for key in &gaps.connection {
        acc.connections
            .entry(key.clone())
            .or_default()
            .add(class.lanes, first, Other::Hub(second));
    }
    for (end, chip, port) in [
        (&gaps.first_end, class.lo, &gaps.first_port),
        (&gaps.second_end, class.hi, &gaps.second_port),
    ] {
        for key in end {
            let name = names.device(cx, chip)?;
            acc.named.entry(key.clone()).or_default().insert(name);
        }
        if let Some(port) = port {
            let tray = names.tray(cx, chip)?;
            acc.named
                .entry((
                    super::composite_steps::INTERNAL_GAP.0.to_owned(),
                    super::composite_steps::INTERNAL_GAP.1.to_owned(),
                ))
                .or_default()
                .insert(format!("{tray}/{port}"));
        }
    }
    Ok(())
}

/// Add a group of terminals behind an anchor.
fn add_group(
    cx: &BuildCx<'_>,
    names: &mut Names,
    gaps_of: &mut dyn FnMut(u32) -> Result<Arc<LinkGaps>>,
    group: &GroupItem,
    acc: &mut Acc,
) -> Result<()> {
    // The near device of a cable between two devices with no crossbar is no instance: the
    // cable is counted once, by its far end.
    if group.kind == GroupKind::SelfEnd {
        return Ok(());
    }
    let gaps = gaps_of(group.link)?;
    let terminal = if gaps.connection.is_empty() {
        None
    } else {
        Some(site_path(cx, group.first)?)
    };
    // With no crossbar at either end the first of the two ends in design order leads.
    let flipped = if group.kind == GroupKind::Direct {
        group.first < group.anchor
    } else {
        // A port of a composite switch is no crossbar end: the lower of the two devices leads.
        !names.is_crossbar(cx, group.anchor)? && group.first < group.anchor
    };
    let (hub, other) = if flipped {
        (group.first, site_path(cx, group.anchor)?)
    } else {
        (group.anchor, terminal.clone().unwrap_or_default())
    };
    for key in &gaps.connection {
        acc.connections.entry(key.clone()).or_default().add(
            group.count,
            hub,
            Other::Terminal(other.clone()),
        );
    }
    if group.kind == GroupKind::Direct {
        return Ok(());
    }
    for key in &gaps.first_end {
        let name = names.device(cx, group.anchor)?;
        acc.named.entry(key.clone()).or_default().insert(name);
    }
    if let Some(port) = &gaps.first_port {
        let tray = names.tray(cx, group.anchor)?;
        acc.named
            .entry((
                super::composite_steps::INTERNAL_GAP.0.to_owned(),
                super::composite_steps::INTERNAL_GAP.1.to_owned(),
            ))
            .or_default()
            .insert(format!("{tray}/{port}"));
    }
    Ok(())
}

/// The anchors of the marked pairs and the hubs their minimum-hop paths pass: the classes
/// between an anchor and one of those hubs are on the paths.
struct Selected {
    /// Per anchor, by the anchor's dense hub index, the dense hubs its paths pass.
    passes: HashMap<u32, BTreeSet<u32>>,
}

impl Selected {
    fn contains(&self, x: u32, y: u32) -> bool {
        self.passes.get(&x).is_some_and(|s| s.contains(&y))
            || self.passes.get(&y).is_some_and(|s| s.contains(&x))
    }
}

fn select(component: &Component, marking: &Marking) -> Selected {
    let mut passes: HashMap<u32, BTreeSet<u32>> = HashMap::new();
    for &(a, b) in &marking.anchors {
        let (x, y) = (&component.anchors[a], &component.anchors[b]);
        // Two anchors joined by classes: the path is one of them.
        if x.hop_tight[y.hub as usize / 64] >> (y.hub % 64) & 1 == 1 {
            passes.entry(x.hub).or_default().insert(y.hub);
            passes.entry(y.hub).or_default().insert(x.hub);
            continue;
        }
        let common: Vec<u32> = (0..component.hubs.len() as u32)
            .filter(|hub| {
                let (word, bit) = (*hub as usize / 64, hub % 64);
                x.hop_tight[word] >> bit & 1 == 1 && y.hop_tight[word] >> bit & 1 == 1
            })
            .collect();
        passes
            .entry(x.hub)
            .or_default()
            .extend(common.iter().copied());
        passes.entry(y.hub).or_default().extend(common);
    }
    Selected { passes }
}

/// The dense index of the hub at the global site `site`.
fn dense(component: &Component, site: u64) -> u32 {
    component
        .hubs
        .binary_search(&(site as u32))
        .expect("a hub of the component") as u32
}

/// Every class and group of the terms above the hubs of the component.
fn collect(cx: &BuildCx<'_>, component: &Component) -> Result<(Vec<ClassItem>, Vec<GroupItem>)> {
    let mut classes = Vec::new();
    let mut groups = Vec::new();
    for &hub in &component.hubs {
        let site = u64::from(hub);
        let (mut at, mut rel, mut base) = (cx.ids().root(), site, 0u64);
        loop {
            let runs = cx.get::<HopRuns>(at)?;
            for class in runs.classes().filter(|c| u64::from(c.lo) == rel) {
                classes.push(ClassItem {
                    lo: site,
                    hi: base + u64::from(class.hi),
                    link: class.link,
                    lanes: class.lanes,
                    internal: (class.link == super::hop_runs::INTERNAL_LINK)
                        .then_some((at, class.lo, class.hi)),
                });
            }
            for group in runs.groups().filter(|g| u64::from(g.anchor) == rel) {
                let first = group.runs.iter().map(|r| r.0).min().map_or(0, u64::from);
                groups.push(GroupItem {
                    anchor: site,
                    kind: group.kind,
                    link: group.link,
                    count: group.count,
                    first: base + first,
                });
            }
            let sites = cx.get::<Sites>(at)?;
            if sites.order.is_empty() {
                break;
            }
            let i = sites.order.partition_point(|(first, _)| *first <= rel);
            let (first, cell) = sites.order[i - 1];
            rel -= first;
            base += first;
            at = cx.ids().child(at, super::LocalCell(cell));
        }
    }
    Ok((classes, groups))
}

/// The list the flat check writes: by `(component, term)`, the instances and the first.
fn report(cx: &BuildCx<'_>, rep: &Reporter<'_, '_, '_>, acc: Acc) -> Result<Vec<LatencyUnstated>> {
    let mut out: BTreeMap<Key, LatencyUnstated> = BTreeMap::new();
    for (key, names) in acc.named {
        let example = names
            .iter()
            .min_by(|a, b| design_order(a, b))
            .cloned()
            .unwrap_or_default();
        out.insert(
            key.clone(),
            LatencyUnstated {
                component: key.0,
                term: key.1,
                instances: names.len() as u64,
                example,
            },
        );
    }
    for (key, conn) in acc.connections {
        let hub = conn.hub.unwrap_or(0);
        let hub_path = site_path(cx, hub)?;
        let mut others: Vec<String> = Vec::new();
        for other in &conn.others {
            others.push(match other {
                Other::Hub(site) => site_path(cx, *site)?,
                Other::Terminal(path) => path.clone(),
            });
        }
        others.sort_by(|a, b| design_order(a, b));
        let other = others.first().cloned().unwrap_or_default();
        let mut names: Vec<String> = Vec::new();
        for lane in rep.lanes_at(&hub_path)? {
            if lane.to_owner == other && lane.gaps.contains(&key) {
                let (src, dst) = orient(&lane);
                names.push(format!("{src} -> {dst}"));
            }
        }
        names.sort();
        out.insert(
            key.clone(),
            LatencyUnstated {
                component: key.0,
                term: key.1,
                instances: conn.count,
                example: names.into_iter().next().unwrap_or_default(),
            },
        );
    }
    Ok(out.into_values().collect())
}
