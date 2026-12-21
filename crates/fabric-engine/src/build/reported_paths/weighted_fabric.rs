//! Exact paths of a normalized component after removing its pendant terminal groups.
//! The vertices are placed hubs, their incident lane ports, and held composite internals. An identical strand
//! batch needs one edge for path selection, regardless of the number of conductors.
use super::{owner_of, Ancestors, Builder, Lane, Mini, Reporter};
#[path = "weighted_fabric/composite.rs"]
mod composite;
use crate::{
    build::{
        constraints::{render_chain, Whole},
        flat_order::Seq,
        hop_runs::{composite_of, decode_site, HopRuns, Sites, INTERNAL_LINK, INTERNAL_LINK_HOPS},
        internal::{topology_for_owners, LocalPin},
        paths::PathSigs,
        skeleton::Component,
        wiring::WireSource,
        BuildCx, LocalCell,
    },
    verilog_latency::paths::SourcePaths,
};
use anyhow::{ensure, Context, Result};
use composite::LocalComposite;
use fabric_model::{latency::LatencyStep, normalized::TermKey};
use fabric_verilog::identity::escape;
use std::collections::{BTreeMap, BTreeSet};

type HubPair = (u32, u32);
type Pin = (TermKey, u32);
type LaneEnds = (Pin, Pin);
type HopClass = (u32, u32, u32);

struct HubSite {
    owner: String,
    chip: Option<u32>,
    vertex: String,
}

#[derive(Default)]
struct Classes {
    lanes: BTreeMap<HubPair, Vec<LaneEnds>>,
    internal: BTreeMap<HubPair, u64>,
}

pub(in crate::build) struct WeightedFabric {
    graph: Mini,
    nodes: Vec<u32>,
    by_node: BTreeMap<u32, u32>,
    peers: Vec<BTreeSet<(u32, u32)>>,
    lanes: BTreeMap<HubPair, Vec<LaneEnds>>,
    hubs: Vec<HubSite>,
    composites: BTreeMap<String, LocalComposite>,
}

pub(in crate::build) struct Middle {
    pub weight: u64,
    pub least: u64,
    pub most: u64,
    pub marked: bool,
    pub steps: Vec<LatencyStep>,
}

impl WeightedFabric {
    pub(in crate::build) fn new(rep: &Reporter<'_, '_, '_>, component: &Component) -> Result<Self> {
        ensure!(
            component.port_groups.is_empty()
                && component
                    .groups
                    .iter()
                    .all(|g| g.kind == super::super::hop_runs::GroupKind::Anchored),
            "the group terminals must be pendant to their forwarding anchor"
        );
        let cx = rep.cx;
        let mut composites = BTreeMap::new();
        let mut hubs = Vec::new();
        for &site in &component.hubs {
            let (path, local) = decode_site(cx, cx.ids().root(), u64::from(site))?;
            let owner = render_chain(cx.ids(), &path);
            let term = path
                .last()
                .map(|&(term, cell)| cx.ids().child(term, cell))
                .unwrap_or(cx.ids().root());
            let (chip, vertex) = if let Some(composite) = composite_of(cx, term)? {
                if !composites.contains_key(&owner) {
                    let graph = LocalComposite::new(rep, owner.clone(), term, composite)?;
                    composites.insert(owner.clone(), graph);
                }
                (
                    Some(u32::try_from(local)?),
                    composites[&owner].chip_name(local)?,
                )
            } else {
                ensure!(
                    local == 0,
                    "a plain forwarding owner has multiple hub sites"
                );
                (None, format!("{owner}#crossbar"))
            };
            hubs.push(HubSite {
                owner,
                chip,
                vertex,
            });
        }
        ensure!(
            hubs.iter()
                .map(|hub| &hub.vertex)
                .collect::<BTreeSet<_>>()
                .len()
                == hubs.len(),
            "repeated forwarding vertex"
        );
        let mut builder = Builder::new(rep);
        for graph in composites.values() {
            graph.append(&mut builder)?;
        }
        let mut plain = BTreeSet::new();
        let mut expected = BTreeMap::new();
        let mut peers = vec![BTreeSet::new(); hubs.len()];
        for edge in &component.edges {
            ensure!(
                matches!(edge.hops, 3 | INTERNAL_LINK_HOPS) && edge.lo != edge.hi,
                "a hub class has no ordinary or composite physical path"
            );
            *expected
                .entry((edge.lo, edge.hi, edge.hops))
                .or_insert(0u64) += edge.lanes;
            peers[edge.lo as usize].insert((edge.hi, edge.hops));
            peers[edge.hi as usize].insert((edge.lo, edge.hops));
        }
        let Classes { lanes, internal } = class_lanes(cx, component)?;
        let counts = composites
            .values()
            .map(LocalComposite::counts)
            .fold((0, 0), |(chips, links), (a, b)| (chips + a, links + b));
        ensure!(
            counts.0 == hubs.iter().filter(|hub| hub.chip.is_some()).count()
                && u64::try_from(counts.1)? == internal.values().sum::<u64>(),
            "the held component omits a composite chip or link"
        );
        for ((lo, hi), links) in internal {
            let (left, right) = (&hubs[lo as usize], &hubs[hi as usize]);
            let (Some(a), Some(b)) = (left.chip, right.chip) else {
                anyhow::bail!("an internal link joins something other than two held chips");
            };
            ensure!(
                left.owner == right.owner
                    && u64::try_from(composites[&left.owner].links_between(a, b))? == links
                    && expected.remove(&(lo, hi, INTERNAL_LINK_HOPS)) == Some(links),
                "the held internal hub class differs from its physical composite link"
            );
        }
        for (&(lo, hi), pins) in &lanes {
            let (left, right) = (&hubs[lo as usize], &hubs[hi as usize]);
            let mut physical = 0;
            for &ends in pins {
                let lane = resolve_lane(rep, &left.owner, &right.owner, ends)?;
                physical += u64::from(lane.strands);
                for (point, hub, pin) in [(&lane.from, left, ends.0), (&lane.to, right, ends.1)] {
                    if let Some(chip) = hub.chip {
                        let port = point
                            .rsplit_once('/')
                            .context("a held port has no owner")?
                            .1;
                        ensure!(
                            composites[&hub.owner].port_site(port)? == chip,
                            "a lane port belongs to another forwarding chip"
                        );
                    } else {
                        check_plain(rep, pin.0, &mut plain)?;
                    }
                }
                add_lane(
                    &mut builder,
                    &lane,
                    [left.chip.is_some(), right.chip.is_some()],
                )?;
            }
            ensure!(
                expected.remove(&(lo, hi, 3)) == Some(physical),
                "the physical lane count differs from the held hub class"
            );
        }
        ensure!(expected.is_empty(), "a held hub class has no physical path");
        let graph = Ancestors {
            vertices: builder.vertices,
            wires: builder.wires,
        }
        .build();
        let nodes: Vec<_> = hubs
            .iter()
            .map(|hub| graph.vertex(&hub.vertex))
            .collect::<Result<_>>()?;
        let by_node = nodes
            .iter()
            .enumerate()
            .map(|(dense, &node)| (node, dense as u32))
            .collect();
        Ok(Self {
            graph,
            nodes,
            by_node,
            peers,
            lanes,
            hubs,
            composites,
        })
    }

    pub(in crate::build) fn paths_from(&self, source: u32) -> SourcePaths {
        self.graph.source_paths(self.nodes[source as usize])
    }

    pub(in crate::build) fn idle_export_gaps(&self) -> impl Iterator<Item = &str> {
        self.composites
            .values()
            .flat_map(LocalComposite::idle_export_gaps)
    }

    pub(in crate::build) fn middle(&self, row: &SourcePaths, target: u32) -> Option<Middle> {
        let to = self.nodes[target as usize];
        let path = row.weighted.path_to(to)?;
        let steps = self.graph.steps(&path, false);
        Some(Middle {
            weight: row.weighted.distance[to as usize],
            least: row.hops.least[to as usize],
            most: row.hops.most[to as usize],
            marked: row.hops.marked[to as usize],
            steps: steps[1..steps.len() - 1].to_vec(),
        })
    }

    /// All hub pairs on minimum-hop paths to the actual marked targets, even
    /// when the low and high extremes use only two of those paths.
    pub(in crate::build) fn mark_paths(
        &self,
        row: &SourcePaths,
        targets: &mut BTreeSet<u32>,
        edges: &mut BTreeSet<HopClass>,
    ) {
        if targets.is_empty() {
            return;
        }
        let mut seen = vec![false; self.nodes.len()];
        let mut stack: Vec<_> = std::mem::take(targets).into_iter().collect();
        while let Some(hub) = stack.pop() {
            if std::mem::replace(&mut seen[hub as usize], true) {
                continue;
            }
            let hops = |hub| row.hops.hops[self.nodes[hub as usize] as usize];
            for &(peer, length) in &self.peers[hub as usize] {
                if hops(peer).checked_add(length) != Some(hops(hub)) {
                    continue;
                }
                edges.insert((hub.min(peer), hub.max(peer), length));
                stack.push(peer);
            }
        }
    }

    /// The witnesses need only the exact winning route and both hop extremes.
    /// Retaining all lanes between each of their successive hubs preserves ties.
    pub(super) fn include_witnesses(
        &self,
        rep: &Reporter<'_, '_, '_>,
        builder: &mut Builder<'_, '_, '_, '_>,
        from: &str,
        to: &str,
    ) -> Result<()> {
        let (from, to) = (self.anchor_name(from)?, self.anchor_name(to)?);
        let shortest = self.graph.fastest(&from, &to)?;
        let (least, most) = self.graph.hop_extremes(&from, &to)?;
        let mut pairs = BTreeSet::new();
        let mut composites = BTreeSet::new();
        for path in [shortest, least, most] {
            let mut prior: Option<u32> = None;
            for node in path {
                let Some(&hub) = self.by_node.get(&node) else {
                    continue;
                };
                let site = &self.hubs[hub as usize];
                if site.chip.is_some() {
                    composites.insert(site.owner.as_str());
                }
                if let Some(before) = prior {
                    let pair = (before.min(hub), before.max(hub));
                    if self.lanes.contains_key(&pair) {
                        pairs.insert(pair);
                    }
                }
                prior = Some(hub);
            }
        }
        for owner in composites {
            self.composites[owner].append(builder)?;
        }
        for (lo, hi) in pairs {
            let (left, right) = (&self.hubs[lo as usize], &self.hubs[hi as usize]);
            for &ends in &self.lanes[&(lo, hi)] {
                let lane = resolve_lane(rep, &left.owner, &right.owner, ends)?;
                add_lane(builder, &lane, [left.chip.is_some(), right.chip.is_some()])?;
            }
        }
        Ok(())
    }

    fn anchor_name(&self, terminal: &str) -> Result<String> {
        let (owner, port) = terminal
            .rsplit_once('/')
            .context("the anchor has no owner")?;
        match self.composites.get(owner) {
            Some(composite) => composite.chip_name(u64::from(composite.port_site(port)?)),
            None => Ok(format!("{owner}#crossbar")),
        }
    }
}

/// Walk only the held inter-hub class runs of each term. A term's classes
/// are read once; the index filters concrete placements by their low site.
/// This does not inspect the attached terminal groups or any unused port.
fn class_lanes(cx: &BuildCx<'_>, component: &Component) -> Result<Classes> {
    let mut scopes = BTreeMap::<TermKey, BTreeMap<u64, Vec<u64>>>::new();
    for &site in &component.hubs {
        let (mut term, mut relative, mut base) = (cx.ids().root(), u64::from(site), 0);
        loop {
            scopes
                .entry(term)
                .or_default()
                .entry(relative)
                .or_default()
                .push(base);
            let sites = cx.get::<Sites>(term)?;
            if sites.order.is_empty() {
                break;
            }
            let i = sites
                .order
                .partition_point(|(offset, _)| *offset <= relative);
            let (offset, cell) = sites.order[i - 1];
            relative -= offset;
            base += offset;
            term = cx.ids().child(term, LocalCell(cell));
        }
    }
    let table = cx.get::<PathSigs>(Whole)?;
    let dense = |site| {
        component
            .hubs
            .binary_search(&(site as u32))
            .ok()
            .map(|i| i as u32)
    };
    let mut held = Classes::default();
    let mut used = BTreeSet::new();
    for (term, sites) in scopes {
        let runs = cx.get::<HopRuns>(term)?;
        for class in runs.class_rows() {
            let Some(bases) = sites.get(&u64::from(class.lo)) else {
                continue;
            };
            let ends = if class.link == INTERNAL_LINK {
                None
            } else {
                ensure!(class.lanes == 1, "a held class has no single physical lane");
                let link = table.link_sig(class.link);
                Some((table.half_sig(link.a).end, table.half_sig(link.b).end))
            };
            for &base in bases {
                let lo = dense(base + u64::from(class.lo)).expect("the queried low hub");
                let hi = dense(base + u64::from(class.hi))
                    .context("a hub class leaves the held component")?;
                if let Some(ends) = ends {
                    ensure!(
                        used.insert((lo, ends.0)) && used.insert((hi, ends.1)),
                        "a hub port appears in more than one physical lane"
                    );
                    held.lanes.entry((lo, hi)).or_default().push(ends);
                } else {
                    *held.internal.entry((lo, hi)).or_default() += class.lanes;
                }
            }
        }
    }
    Ok(held)
}

fn resolve_lane(
    rep: &Reporter<'_, '_, '_>,
    here: &str,
    there: &str,
    ends: LaneEnds,
) -> Result<Lane> {
    let ((term, pin), _) = ends;
    let name = format!(
        "{here}/{}",
        escape(&rep.cx.terminal_id(term, LocalPin(pin))?)
    );
    let lane = rep
        .lane_from(&rep.pinned(&name)?, &name)?
        .context("a held class has no physical lane")?;
    ensure!(
        lane.from_end == ends.0 && lane.to_end == ends.1 && lane.to_owner == there,
        "the physical lane differs from the held hub class"
    );
    Ok(lane)
}

fn check_plain(
    rep: &Reporter<'_, '_, '_>,
    term: TermKey,
    plain: &mut BTreeSet<TermKey>,
) -> Result<()> {
    if plain.insert(term) {
        ensure!(
            rep.order.device(term).is_some_and(|device| {
                device.seq == Seq::Switch
                    && device.ports >= 2
                    && !device.composite
                    && !device.nvswitch
                    && !device.owns_forwarding
            }) && topology_for_owners(rep.cx, rep.cx.internal_class(term))?
                .is_none_or(|topology| topology.owned.is_empty()),
            "a hub has no supported forwarding graph"
        );
    }
    Ok(())
}

pub(super) fn check_lane(
    rep: &Reporter<'_, '_, '_>,
    lane: &Lane,
    plain: &mut BTreeSet<TermKey>,
) -> Result<()> {
    for pin in [lane.from_end, lane.to_end] {
        check_plain(rep, pin.0, plain)?;
    }
    Ok(())
}

pub(super) fn add_lane(
    builder: &mut Builder<'_, '_, '_, '_>,
    lane: &Lane,
    composite: [bool; 2],
) -> Result<()> {
    let here = builder.vertex(&lane.from, lane.from_end.0)?;
    let there = builder.vertex(&lane.to, lane.to_end.0)?;
    builder.cable(lane, here, there);
    if !composite[0] {
        let this = builder.crossbar(owner_of(&lane.from), lane.from_end.0)?;
        builder.forward(here, this, lane.from_end, &lane.end_modes.0)?;
    }
    if !composite[1] {
        let that = builder.crossbar(&lane.to_owner, lane.to_end.0)?;
        builder.forward(there, that, lane.to_end, &lane.end_modes.1)?;
    }
    Ok(())
}
