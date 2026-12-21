//! Single cable failure, composed (RT-ARCH-814 step 7g): the facts the flat `graph.no_bridges`
//! check (`fabric_validate::graph::NoBridges`) reports, computed from the hubs of the design and
//! the terms, with no graph of the design.
//!
//! # What the flat check counts
//!
//! `fabric_analysis::CableGraph::new` contracts every internal forwarding edge (a switch and its
//! ports are one node, a device with no crossbar keeps one node per port vertex) and makes one
//! removable *unit* per cable identity (`CableId`: `cables: BTreeMap<CableId, ..>` gets one entry
//! per identity, whatever its strands) plus one per internal link. Tarjan runs over the bipartite
//! graph of nodes and units (`cable_bridges`): a unit is a bridge when its auxiliary node is an
//! articulation point, so parallel units are never bridges. A bridge counts when at least two of
//! the parts it separates hold a switch or a reachability endpoint (a member of a domain); it is a
//! *fabric* bridge when two parts hold a switch. The other counted bridges are *endpoint
//! attachments*. A fabric bridge that separates two members of one domain loses required
//! pairs. `details` counts `fabric_cable_bridges`, `..._losing_required_pairs`,
//! `endpoint_attachment_cable_bridges` and `shared_risk_segments` (public segments that more than
//! one route traverses, `routes_by_segment`).
//!
//! # What a unit is
//!
//! The identity of a connection (`graph_lowering.rs`, `graph_failure_domain_identity`, the
//! `Connections` source) is its single segment name or, for two or more segments, the sorted set
//! of them (`segment_set_failure_domain_identity`). The segments are cable cells
//! (`verilog_cable_rows::lane_connections`: every lane of one plain cable is a connection that
//! names the cable's path), so a unit is a *tuple of cable cells*: the connections that traverse
//! the same cells are one unit (and the strands of a connection are the same unit). Call such a
//! set of connections a tuple.
//!
//! What the closed classes say of tuples, and what they do not:
//!
//! 1. A connection that traverses a cell of a cable type with exactly one lane pair
//!    ([`super::wiring::CableMapOf::pairs`]) is alone in its tuple: no other connection names
//!    that cell. Such a link is *distinct*.
//! 2. Every lane of a tuple runs between the same two devices when the link begins and ends with a
//!    cable (the end faces of the first and last cell plug into one device each; a cable whose
//!    one end face meets the ports of several devices is the assumption of this rule, and the
//!    corpus law checks it). So the connections between one pair of devices, `c` of them, make
//!    at least `ceil(c / m)` and at most `c` tuples, `m` being the most lanes a tuple can have
//!    (the least lane count of the cable types of a link). With `c = 1`, or every link distinct,
//!    the count is exact. Which lanes of a multi-lane cable share one cell is an identity of
//!    cable *instances* that the closed classes do not carry.
//! 3. A pair whose count is not exact is *ambiguous*. The bridges are found twice, once with every
//!    ambiguous pair a single unit (the most bridges) and once with every ambiguous pair parallel
//!    (the fewest). Equal results are the result; different results are `unsupported` (the datum
//!    missing is the lane partition of the cable cells of that pair). In the 2GW the leaf-spine
//!    pairs are ambiguous (two connections over four-lane cables) and the hub multigraph is
//!    bridge-free either way. A composite pair that can be one tuple is refined through its
//!    exported ports. The bridge calculation uses that evidence only when every closed lane
//!    of its multi-lane cable types is accounted for, and no tuple joins several hub pairs.
//! 4. The attachment of a member is its own unit when the terminal device has one connection to
//!    its anchor hub (or the links are distinct). Two connections between one terminal device
//!    and one hub over multi-lane cables could be one unit with two member nodes: `unsupported`.
//!
//! A cable harness (several branches under one assembly identity), or a link that does not begin
//! and end with a cable, makes the facts `unsupported`.
//!
//! # Shared segments
//!
//! A cable cell is a shared segment when two or more tuples traverse it. A cell of a type with
//! `L >= 2` lanes is shared when its used lanes belong to two tuples. The type must be fully used
//! (`closed lanes = cells x L`, the cells being the cable cells of the terms times the placements
//! of each term), and then every cell has `L` used lanes: it is shared when `L` is more than the
//! lanes of any tuple that traverses it (the largest `c` of a device pair that has it, rule 2) or
//! when every link that traverses the type is distinct. If every link through a type
//! uses exactly one cable, its cell is the whole tuple and the segment is never shared.
//! Otherwise the cell may be one route: `unsupported`.
//!
//! # Hubs, members and the pairs a bridge loses
//!
//! The hub multigraph has a node per hub site and an edge per pair of hubs joined by a closed
//! class. A member of a domain is a terminal behind an anchor hub ([`super::skeleton::Group`]);
//! its cable is a unit of its own (rule 4), a bridge that separates the member alone from a part
//! with a switch: an attachment bridge, counted once per member lane (`sum(group.count)`). A fabric
//! bridge splits the hubs of one connected piece into a subtree and the rest; per domain it loses
//! `m1 x m2` required pairs, `m1` and `m2` being the members behind the hubs of each side (the flat
//! `lost_pairs`: all pairs among the piece's members less the pairs inside each remaining part).
//!
//! # What is not here
//!
//! Internal links (NVLink links inside a rack) are units of the flat graph as well. `details`
//! has no field of their own: one counts only when it separates two parts that hold a switch or a
//! domain member, and the members of the designs here are NIC terminals, not NVLink ports, so a
//! GPU port that hangs on a switch by one internal link is a pendant that holds neither and is no
//! bridge. The facts cover cabled links only; a design whose internal links touch members is for
//! step 7m (the unit graph of the internal islands).
mod attachment_sample;
use super::constraints::Whole;
use super::hop_runs::{
    independent_regions, HopRuns, HopRunsOf, PlacedRegion, Projection, Shape, Shapes, Sites,
};
use super::ids::LocalCell;
use super::paths::{flat_of, placements, shared_closed_flat, PathSigs, StepSig};
use super::skeleton::SkeletonAll;
use super::wiring::{CableMap, Segments, WireSource};
use super::BuildCx;
use anyhow::{Context, Result};
use fabric_model::normalized::TermKey;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The pairs of required members one bridge separates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LostPairs {
    /// The two hub sites the bridge joins, least first.
    pub bridge: (u64, u64),
    /// Per domain (an index into `Domains.domains`) that loses at least one pair: the pairs.
    pub by_domain: Vec<(usize, u128)>,
}

impl LostPairs {
    pub fn total(&self) -> u128 {
        self.by_domain.iter().map(|(_, pairs)| pairs).sum()
    }
}

/// How the flat check words its result from the counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// No bridge at all: the check passes.
    Pass,
    /// Some bridge, none of them losing a required pair: the check reports it as information.
    Info,
    /// A fabric bridge that separates required members: a warning.
    Warning,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BridgeFacts {
    /// Bridges between forwarding parts: (hub site, hub site), least first.
    pub fabric_bridges: Vec<(u64, u64)>,
    /// Of those, the ones whose removal separates two members of one declared domain, with the
    /// number of required pairs lost per domain.
    pub losing: Vec<LostPairs>,
    /// Member lanes that are the member's only attachment in their domain component.
    pub attachment_bridges: u128,
    /// Physical cables that carry at least two routes.
    pub shared_segments: u128,
    /// The members are those of the domain the tool infers (the design declares none): they have
    /// no member list, so the attachment bridges cannot be named.
    pub inferred: bool,
    pub unsupported: Option<String>,
}

impl BridgeFacts {
    pub fn verdict(&self) -> Verdict {
        if !self.losing.is_empty() {
            Verdict::Warning
        } else if !self.fabric_bridges.is_empty() || self.attachment_bridges > 0 {
            Verdict::Info
        } else {
            Verdict::Pass
        }
    }
}

fn refuse(why: String) -> BridgeFacts {
    BridgeFacts {
        unsupported: Some(why),
        ..Default::default()
    }
}

/// What the lanes of one link can share with other lanes.
#[derive(Clone, Copy)]
struct LinkInfo {
    /// A one-lane cable is among its steps: the connection is alone in its tuple.
    distinct: bool,
    /// The most lanes a tuple of this link can have: the least lane count of its cables.
    tuple_max: u32,
    /// The cable types of the link, as bits of the dense type numbering.
    types: u64,
}

/// The cable types of the design, numbered, with their lane counts.
struct Cables {
    bit: HashMap<TermKey, u32>,
    lanes: Vec<(TermKey, u32)>,
}

impl Cables {
    fn new(cx: &BuildCx<'_>) -> Result<std::result::Result<Self, String>> {
        let mut bit = HashMap::new();
        let mut lanes = Vec::new();
        for term in cx.ids().keys() {
            let map = cx.get::<CableMap>(term)?;
            let Some(map) = map.as_ref().as_ref() else {
                continue;
            };
            if map.harness {
                return Ok(Err(format!(
                    "{} is a cable harness: its legs are units under one assembly identity",
                    cx.ids().name(term)
                )));
            }
            if lanes.len() == 64 {
                return Ok(Err("more than 64 cable types".to_owned()));
            }
            bit.insert(term, lanes.len() as u32);
            lanes.push((term, map.pairs.len() as u32));
        }
        Ok(Ok(Self { bit, lanes }))
    }

    fn info(&self, steps: &[StepSig]) -> std::result::Result<LinkInfo, String> {
        let first = steps.first().is_some_and(|s| s.cable);
        let last = steps.last().is_some_and(|s| s.cable);
        if !(first && last) {
            return Err("a link that does not begin and end with a cable".to_owned());
        }
        let mut info = LinkInfo {
            distinct: false,
            tuple_max: u32::MAX,
            types: 0,
        };
        for step in steps.iter().filter(|s| s.cable) {
            let at = self.bit[&step.ty];
            let lanes = self.lanes[at as usize].1.max(1);
            info.distinct |= lanes == 1;
            info.tuple_max = info.tuple_max.min(lanes);
            info.types |= 1 << at;
        }
        Ok(info)
    }
}

/// The hubs joined by closed classes: connections and what bounds their tuples.
#[derive(Clone, Copy)]
struct Pair {
    lo: u32,
    hi: u32,
    /// The connections between the two hubs.
    lanes: u32,
    /// The most lanes a tuple of any of their links can have.
    tuple_max: u32,
    /// Every link has a one-lane cable.
    distinct: bool,
    types: u64,
    /// The pair is the internal link between two chips of a composite switch (RT-ARCH-1003): its
    /// two attachments are units of the flat check in series.
    internal: bool,
    /// The chip ends of a cabled chain: each is a composite switch's port, joined to its chip's hub
    /// by an internal link in series with the cable when the pair is one connection.
    series: u32,
    /// Exact tuple count from cable cells when an ambiguous composite pair needs it.
    exact_units: Option<u32>,
}

impl Pair {
    fn merge(&mut self, other: &Self) -> bool {
        if (self.lo, self.hi, self.internal) != (other.lo, other.hi, other.internal) {
            return false;
        }
        self.lanes = self.lanes.saturating_add(other.lanes);
        self.tuple_max = self.tuple_max.max(other.tuple_max);
        self.distinct &= other.distinct;
        self.types |= other.types;
        true
    }

    /// The fewest and the most units the connections can make (rule 2).
    fn units(&self) -> (u32, u32) {
        if let Some(units) = self.exact_units {
            return (units, units);
        }
        let least = if self.lanes <= 1 {
            self.lanes
        } else if self.distinct {
            self.lanes
        } else {
            self.lanes.div_ceil(self.tuple_max.max(1))
        };
        (least.max(1), self.lanes.max(1))
    }
}

/// What the terminal groups of every term say: the most connections between one terminal device
/// and one anchor, per cable type, and whether some of them are not decided.
struct Terminals {
    depth: [u32; 64],
    undecided: Option<String>,
}

fn terminal_groups(
    runs: &HopRunsOf,
    link: &mut impl FnMut(u32) -> std::result::Result<LinkInfo, String>,
    out: &mut Terminals,
    anchors: &mut Vec<u32>,
) {
    // Per anchor, the runs of sites with what bounds their tuples.
    let mut by_anchor: BTreeMap<u32, Vec<(u32, u32, LinkInfo)>> = BTreeMap::new();
    for g in runs.groups() {
        anchors.push(g.anchor);
        if g.kind == super::hop_runs::GroupKind::SelfEnd {
            continue;
        }
        let info = match link(g.link) {
            Ok(info) => info,
            Err(why) => {
                out.undecided.get_or_insert(why);
                return;
            }
        };
        if g.kind == super::hop_runs::GroupKind::Direct && !info.distinct {
            out.undecided.get_or_insert_with(|| {
                "a direct link has no single-connection segment to prove a distinct cable unit"
                    .to_owned()
            });
            return;
        }
        for (lo, hi) in &g.runs {
            by_anchor
                .entry(g.anchor)
                .or_default()
                .push((*lo, *hi, info));
        }
    }
    for list in by_anchor.values() {
        // Sweep the sites: the runs that cover a site are connections of one device pair.
        let mut events: Vec<(u32, i8, usize)> = Vec::with_capacity(list.len() * 2);
        for (i, (lo, hi, _)) in list.iter().enumerate() {
            events.push((*lo, 1, i));
            events.push((*hi + 1, -1, i));
        }
        events.sort_unstable();
        let mut active: Vec<usize> = Vec::new();
        let mut i = 0;
        while i < events.len() {
            let at = events[i].0;
            while i < events.len() && events[i].0 == at {
                let (_, kind, run) = events[i];
                if kind > 0 {
                    active.push(run);
                } else if let Some(p) = active.iter().position(|r| *r == run) {
                    active.swap_remove(p);
                }
                i += 1;
            }
            let depth = active.len() as u32;
            let mut types = 0u64;
            let mut distinct = true;
            for r in &active {
                types |= list[*r].2.types;
                distinct &= list[*r].2.distinct;
            }
            for bit in 0..64 {
                if types >> bit & 1 == 1 {
                    out.depth[bit] = out.depth[bit].max(depth);
                }
            }
            if depth >= 2 && !distinct {
                out.undecided.get_or_insert_with(|| {
                    "two connections between one terminal device and one hub over multi-lane cables"
                        .to_owned()
                });
            }
        }
    }
}

/// Cable sharing reads the maximum multiplicity of every cable type, even on
/// pairs whose removal cannot disconnect a region.
fn update_depth(depth: &mut [u32; 64], pair: &Pair) {
    let mut types = pair.types;
    while types != 0 {
        let slot = &mut depth[types.trailing_zeros() as usize];
        *slot = (*slot).max(pair.lanes);
        types &= types - 1;
    }
}

struct CableRegion {
    pairs: Vec<Pair>,
    witnesses: Vec<Pair>,
    depth: [u32; 64],
}

impl CableRegion {
    fn new(pairs: Vec<Pair>) -> Self {
        let mut depth = [0; 64];
        for pair in &pairs {
            update_depth(&mut depth, pair);
        }
        let witnesses = CutGraph::new(&pairs, &[]).edges;
        Self {
            pairs,
            witnesses,
            depth,
        }
    }
}

/// Independent regions already have complete cable counts and cut witnesses.
/// When two contributions meet, combine their original pairs at the physical
/// sites before deciding cable multiplicity or a composite port's series units.
fn append_regions(
    pairs: &mut Vec<Pair>,
    regions: &[PlacedRegion<'_, CableRegion>],
    chips: &HashSet<u32>,
    depth: &mut [u32; 64],
) {
    let occupied = chips
        .iter()
        .copied()
        .chain(pairs.iter().flat_map(|p| [p.lo, p.hi]));
    let independent = independent_regions(regions, occupied);
    for (region, alone) in regions.iter().zip(independent) {
        let rows = if alone {
            for (most, &local) in depth.iter_mut().zip(&region.shape.depth) {
                *most = (*most).max(local);
            }
            &region.shape.witnesses
        } else {
            &region.shape.pairs
        };
        pairs.extend(rows.iter().map(|p| Pair {
            lo: region.site(p.lo),
            hi: region.site(p.hi),
            ..*p
        }));
    }
}

/// The closed classes of the whole design as pairs of hub sites, merged, with the anchors of the
/// terminal groups and what the terminal groups say.
fn hub_pairs(
    cx: &BuildCx<'_>,
    cables: &Cables,
) -> Result<std::result::Result<(Vec<Pair>, Vec<u32>, Terminals, HashSet<u32>), String>> {
    let ids = cx.ids();
    let table = cx.get::<PathSigs>(Whole)?;
    let mut infos: HashMap<u32, std::result::Result<LinkInfo, String>> = HashMap::new();
    let mut link = |id: u32| -> std::result::Result<LinkInfo, String> {
        infos
            .entry(id)
            .or_insert_with(|| {
                let flat = flat_of(&table, &table.link_sig(id));
                cables.info(&flat.steps)
            })
            .clone()
    };
    let mut runs = Vec::with_capacity(ids.len());
    for term in ids.keys() {
        runs.push(cx.get::<HopRuns>(term)?);
    }
    // The block types that hold classes or groups, or a cell that does.
    let mut relevant = vec![false; ids.len()];
    for level in ids.levels() {
        for term in level {
            let r = &runs[term.0 as usize];
            let mut any = !r.class_runs.is_empty()
                || !r.terminal_runs.is_empty()
                || super::hop_runs::composite_of(cx, *term)?.is_some();
            if !any {
                for c in 0..ids.block(*term).cells.len() {
                    if relevant[ids.child(*term, super::ids::LocalCell(c as u32)).0 as usize] {
                        any = true;
                        break;
                    }
                }
            }
            relevant[term.0 as usize] = any;
        }
    }
    let mut terminals = Terminals {
        depth: [0; 64],
        undecided: None,
    };
    struct Definition<'a> {
        links: Projection<'a, Pair, CableRegion>,
        anchors: Vec<u32>,
        bases: Vec<u32>,
    }
    let mut definitions = HashMap::new();
    // The sites of the chips of composite switches: each is a hub whose ports are nodes of their own.
    let mut chips: HashSet<u32> = HashSet::new();
    let mut stack: Vec<(TermKey, u64)> = vec![(ids.root(), 0)];
    while let Some((term, base)) = stack.pop() {
        let r = &runs[term.0 as usize];
        if let Some(composite) = super::hop_runs::composite_of(cx, term)? {
            for chip in 0..composite.chips.len() as u32 {
                chips.insert(base as u32 + chip);
            }
        }
        let definition = match definitions.entry(term) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let project = |c: super::hop_runs::LocalClass, row: &mut Vec<Pair>| {
                    if c.lo == c.hi {
                        return Ok(());
                    }
                    let internal = c.link == super::hop_runs::INTERNAL_LINK;
                    let info = if internal {
                        // An internal link has no cable type: one unit for each link.
                        LinkInfo {
                            distinct: true,
                            tuple_max: 1,
                            types: 0,
                        }
                    } else {
                        link(c.link)?
                    };
                    let pair = Pair {
                        lo: c.lo,
                        hi: c.hi,
                        lanes: u32::try_from(c.lanes).unwrap_or(u32::MAX),
                        tuple_max: info.tuple_max,
                        distinct: info.distinct,
                        types: info.types,
                        internal,
                        series: 0,
                        exact_units: None,
                    };
                    if !row.last_mut().is_some_and(|last| last.merge(&pair)) {
                        row.push(pair);
                    }
                    Ok::<(), String>(())
                };
                let links = match r.project(project, CableRegion::new) {
                    Ok(links) => links,
                    Err(why) => return Ok(Err(why)),
                };
                let mut anchors = Vec::new();
                terminal_groups(r, &mut link, &mut terminals, &mut anchors);
                anchors.sort_unstable();
                anchors.dedup();
                entry.insert(Definition {
                    links,
                    anchors,
                    bases: Vec::new(),
                })
            }
        };
        definition.bases.push(base as u32);
        let sites = cx.get::<Sites>(term)?;
        for c in 0..ids.block(term).cells.len() {
            let child = ids.child(term, super::ids::LocalCell(c as u32));
            if relevant[child.0 as usize] {
                stack.push((child, base + sites.offset[c]));
            }
        }
    }
    if let Some(why) = terminals.undecided.take() {
        return Ok(Err(why));
    }
    let mut anchors = Vec::new();
    let mut raws = Vec::new();
    let mut regions = Vec::new();
    for definition in definitions.into_values() {
        for base in definition.bases {
            anchors.extend(definition.anchors.iter().map(|s| base + s));
            raws.extend(definition.links.rows.iter().map(|p| Pair {
                lo: base + p.lo,
                hi: base + p.hi,
                ..*p
            }));
            regions.extend(definition.links.regions_at(base));
        }
    }
    append_regions(&mut raws, &regions, &chips, &mut terminals.depth);
    raws.sort_unstable_by_key(|r| (r.lo, r.hi, r.internal));
    raws.dedup_by(|next, previous| previous.merge(next));
    anchors.sort_unstable();
    anchors.dedup();
    // A cabled chain that ends on a composite switch crosses the port's own link to the chip.
    for p in &mut raws {
        if !p.internal {
            p.series = u32::from(chips.contains(&p.lo)) + u32::from(chips.contains(&p.hi));
        }
    }
    Ok(Ok((raws, anchors, terminals, chips)))
}

/// Uses proved for one physical cable cell by its endpoint routes.
#[derive(Default)]
struct CellUses {
    lanes: u128,
    tuples: u128,
}

/// Refine an ambiguous composite pair by matching the terminals at its two chip sites and
/// grouping the corresponding lanes by their cable-cell sets. A terminal link stays
/// in series with a sole tuple only when every lane of the tuple uses that same port.
fn refine_composite_pairs(
    cx: &BuildCx<'_>,
    pairs: &mut [Pair],
) -> Result<std::result::Result<HashMap<Vec<LocalCell>, CellUses>, String>> {
    use super::wiring::{LanePath, Locator};

    let locator = Locator::new(cx);
    let mut cells = HashMap::<Vec<LocalCell>, CellUses>::new();
    let mut tuple_sites = HashMap::new();
    for pair in pairs
        .iter_mut()
        .filter(|p| p.series > 0 && p.lanes > 1 && p.units().0 == 1)
    {
        let mut tuples = BTreeMap::<Vec<Vec<LocalCell>>, Vec<LanePath>>::new();
        let mut lanes = 0;
        for path in paths_from_site(cx, &locator, pair.lo)? {
            if pin_site(cx, &path.end)? != Some(pair.hi) {
                continue;
            }
            lanes += 1;
            let mut cable_set: Vec<_> = path.cables().cloned().collect();
            cable_set.sort_unstable();
            tuples.entry(cable_set).or_default().push(path);
        }
        if lanes != pair.lanes {
            continue;
        }
        pair.exact_units = Some(u32::try_from(tuples.len())?);
        if let Some((_, paths)) = tuples.first_key_value().filter(|_| tuples.len() == 1) {
            let same_start = paths.iter().all(|path| path.start == paths[0].start);
            let same_end = paths.iter().all(|path| path.end == paths[0].end);
            pair.series =
                u32::from(same_start && port_bridge_label(cx, &paths[0].start)?.is_some())
                    + u32::from(same_end && port_bridge_label(cx, &paths[0].end)?.is_some());
        }
        for (cables, paths) in tuples {
            for cable in &cables {
                let used = cells.entry(cable.clone()).or_default();
                used.tuples += 1;
                used.lanes += paths.len() as u128;
            }
            if let Some((lo, hi)) = tuple_sites.insert(cables, (pair.lo, pair.hi)) {
                return Ok(Err(format!(
                    "one cable route joins chip site pairs {lo}/{hi} and {}/{} (RT-ARCH-1003)",
                    pair.lo, pair.hi
                )));
            }
        }
    }
    Ok(Ok(cells))
}

/// The cells shared by several routes, by type (rule above), or why not.
fn shared_cells(
    cx: &BuildCx<'_>,
    cables: &Cables,
    pairs: &[Pair],
    terminals: &Terminals,
    known: &HashMap<Vec<LocalCell>, CellUses>,
) -> Result<std::result::Result<u128, String>> {
    let ids = cx.ids();
    let mut uses = vec![0u128; cables.lanes.len()];
    let mut all_distinct = vec![true; cables.lanes.len()];
    let mut all_direct = vec![true; cables.lanes.len()];
    for (link, &n) in shared_closed_flat(cx)?.iter() {
        let info = match cables.info(&link.steps) {
            Ok(info) => info,
            Err(why) => return Ok(Err(why)),
        };
        for step in link.steps.iter().filter(|s| s.cable) {
            let at = cables.bit[&step.ty] as usize;
            uses[at] += n;
            all_distinct[at] &= info.distinct;
            all_direct[at] &= link.steps.len() == 1;
        }
    }
    // The most connections between one device pair that have the type.
    let mut pair_max = terminals.depth;
    for p in pairs {
        update_depth(&mut pair_max, p);
    }
    let counts = placements(cx);
    let mut cells = vec![0u128; cables.lanes.len()];
    for term in ids.keys() {
        let here = counts[term.0 as usize];
        if here == 0 {
            continue;
        }
        for segment in &cx.get::<Segments>(term)?.cables {
            cells[cables.bit[&segment.cable] as usize] += here;
        }
    }
    let mut known_lanes = vec![0u128; cables.lanes.len()];
    let mut known_shared = vec![0u128; cables.lanes.len()];
    for (chain, uses) in known {
        let terms = super::wiring::terms_along(cx, ids.root(), chain);
        let cable = terms.last().expect("a cable cell belongs to a term");
        let at = cables.bit[cable] as usize;
        known_lanes[at] += uses.lanes;
        known_shared[at] += u128::from(uses.tuples > 1);
    }
    let mut shared = 0u128;
    for (at, (ty, lanes)) in cables.lanes.iter().enumerate() {
        if *lanes < 2 || uses[at] == 0 {
            continue;
        }
        if known_lanes[at] != 0 {
            if known_lanes[at] != uses[at] {
                return Ok(Err(format!(
                    "only {} of {} closed lanes of {} have a resolved composite cable tuple (RT-ARCH-1003)",
                    known_lanes[at], uses[at], ids.name(*ty)
                )));
            }
            shared += known_shared[at];
            continue;
        }
        let lanes = u128::from(*lanes);
        if uses[at] != cells[at] * lanes {
            return Ok(Err(format!(
                "the {lanes}-lane cable {} has {} cells and {} closed lanes: which cells carry several routes is not in the classes",
                ids.name(*ty),
                cells[at],
                uses[at]
            )));
        }
        if all_direct[at] {
            // Every used lane of one cell is in the same single-segment tuple.
            continue;
        }
        if !(all_distinct[at] || lanes > u128::from(pair_max[at])) {
            return Ok(Err(format!(
                "the cells of {} may carry one route: up to {} connections join one pair of devices over {lanes} lanes",
                ids.name(*ty),
                pair_max[at]
            )));
        }
        shared += cells[at];
    }
    Ok(Ok(shared))
}

type BridgeList = (Vec<(u64, u64)>, Vec<LostPairs>);

struct CutGraph {
    sites: Vec<u32>,
    site_ids: HashMap<u32, u32>,
    piece: Vec<u32>,
    edges: Vec<Pair>,
    ambiguous_port: Option<Pair>,
}

/// Two distinct sources joined to the same peers put those peers on cycles.
/// A further source with that neighborhood needs only two real incidences to
/// survive any single cut. The complete rows still decide physical cable facts.
fn certificate_rows(pairs: &[Pair]) -> impl Iterator<Item = &[Pair]> {
    #[derive(Clone, Copy)]
    struct Peers<'a>(&'a [Pair]);
    impl PartialEq for Peers<'_> {
        fn eq(&self, other: &Self) -> bool {
            self.0.len() == other.0.len() && self.0.iter().zip(other.0).all(|(a, b)| a.hi == b.hi)
        }
    }
    impl Eq for Peers<'_> {}
    impl std::hash::Hash for Peers<'_> {
        fn hash<H: std::hash::Hasher>(&self, hash: &mut H) {
            hash.write_usize(self.0.len());
            for pair in self.0 {
                hash.write_u32(pair.hi);
            }
        }
    }

    let mut witnesses = HashMap::new();
    pairs.chunk_by(|a, b| a.lo == b.lo).map(move |row| {
        let source = row[0].lo;
        if row.len() <= 2 || row.iter().any(|p| p.hi == source) {
            return row;
        }
        let (first, two) = witnesses.entry(Peers(row)).or_insert((source, false));
        if *two {
            &row[..2]
        } else {
            *two = source != *first;
            row
        }
    })
}

impl CutGraph {
    fn new(pairs: &[Pair], anchors: &[u32]) -> Self {
        // Each omitted edge already has two edge-disjoint paths, one in each
        // spanning forest. Removing any one edge therefore leaves exactly the
        // same connected components and member counts as in the complete graph.
        let rows: Vec<_> = certificate_rows(pairs).collect();
        let mut site_ids = HashMap::new();
        let mut sites = Vec::new();
        for site in rows
            .iter()
            .flat_map(|row| row.iter().flat_map(|p| [p.lo, p.hi]))
            .chain(anchors.iter().copied())
        {
            site_ids.entry(site).or_insert_with(|| {
                let rank = sites.len() as u32;
                sites.push(site);
                rank
            });
        }
        let n = sites.len();
        let dense = |site| site_ids[&site];
        let mut forests = [
            super::graph_fabric::Union::new(n),
            super::graph_fabric::Union::new(n),
        ];
        let mut edges = Vec::new();
        let ambiguous_port = pairs.iter().copied().find(|pair| {
            pair.exact_units.is_none() && pair.series > 0 && pair.lanes > 1 && pair.units().0 == 1
        });
        for pair in rows.into_iter().flatten() {
            let (a, b) = (dense(pair.lo), dense(pair.hi));
            if forests.iter_mut().any(|forest| forest.unite(a, b)) {
                edges.push(*pair);
            }
        }
        let piece = (0..n as u32).map(|site| forests[0].find(site)).collect();
        Self {
            sites,
            site_ids,
            edges,
            piece,
            ambiguous_port,
        }
    }

    fn piece_of(&self, site: u32) -> Option<u32> {
        self.site_ids.get(&site).map(|&at| self.piece[at as usize])
    }
}

/// Treat all lanes joining the same two devices as one removable edge. If
/// every edge still has a way around it, losing any subset of one pair's
/// lanes also preserves the connected components.
pub(super) fn bridgeless_components(
    pairs: impl Iterator<Item = (u32, u32)>,
) -> Option<Vec<(u32, u32)>> {
    let mut pairs: Vec<_> = pairs
        .map(|(lo, hi)| Pair {
            lo,
            hi,
            lanes: 1,
            tuple_max: 1,
            distinct: true,
            types: 0,
            internal: false,
            series: 0,
            exact_units: Some(1),
        })
        .collect();
    pairs.sort_unstable_by_key(|p| (p.lo, p.hi));
    let graph = CutGraph::new(&pairs, &[]);
    let (cuts, _) = bridges(&graph, &[], &HashSet::new()).ok()?;
    cuts.is_empty().then(|| {
        graph
            .sites
            .iter()
            .zip(&graph.piece)
            .map(|(&site, &piece)| (site, graph.sites[piece as usize]))
            .collect()
    })
}

/// The lowpoint pass treats each pair as its fewest possible units. Increasing
/// a pair's multiplicity can only remove that pair from the cuts. Count those
/// removals at the discovered edges to obtain both bounds in one traversal.
fn bridges(
    graph: &CutGraph,
    members: &[(usize, u32, u64)],
    chips: &HashSet<u32>,
) -> std::result::Result<BridgeList, (usize, usize)> {
    let sites = &graph.sites;
    let n = sites.len();
    let dense = |site| graph.site_ids[&site];
    let pairs = &graph.edges;
    let mut start = vec![0u32; n + 1];
    for p in pairs {
        start[dense(p.lo) as usize + 1] += 1;
        start[dense(p.hi) as usize + 1] += 1;
    }
    for i in 0..n {
        start[i + 1] += start[i];
    }
    let mut cursor = start.clone();
    let mut adj = vec![(0u32, 0u32); start[n] as usize];
    for (id, p) in pairs.iter().enumerate() {
        let (a, b, id) = (dense(p.lo), dense(p.hi), id as u32);
        adj[cursor[a as usize] as usize] = (b, id);
        cursor[a as usize] += 1;
        adj[cursor[b as usize] as usize] = (a, id);
        cursor[b as usize] += 1;
    }
    drop(cursor);
    let mut disc = vec![u32::MAX; n];
    let mut low = vec![0u32; n];
    let mut last = vec![0u32; n];
    let mut parent_edge = vec![u32::MAX; n];
    let mut root_of = vec![0u32; n];
    let mut next = start[..n].to_vec();
    let mut timer = 0u32;
    // The tree edges that are bridges: (parent, child).
    let mut found: Vec<(u32, u32)> = Vec::new();
    let mut stack: Vec<u32> = Vec::new();
    for root in 0..n as u32 {
        if disc[root as usize] != u32::MAX {
            continue;
        }
        disc[root as usize] = timer;
        low[root as usize] = timer;
        timer += 1;
        root_of[root as usize] = root;
        stack.push(root);
        while let Some(&v) = stack.last() {
            let vi = v as usize;
            if next[vi] < start[vi + 1] {
                let (w, e) = adj[next[vi] as usize];
                next[vi] += 1;
                if e == parent_edge[vi] {
                    continue;
                }
                let wi = w as usize;
                if disc[wi] == u32::MAX {
                    disc[wi] = timer;
                    low[wi] = timer;
                    timer += 1;
                    parent_edge[wi] = e;
                    root_of[wi] = root;
                    stack.push(w);
                } else {
                    low[vi] = low[vi].min(disc[wi]);
                }
            } else {
                stack.pop();
                last[vi] = timer - 1;
                if let Some(&p) = stack.last() {
                    let pi = p as usize;
                    let e = parent_edge[vi] as usize;
                    if pairs[e].units().0 != 1 {
                        // Parallel units: the other one is a way around.
                        low[vi] = low[vi].min(disc[pi]);
                    }
                    low[pi] = low[pi].min(low[vi]);
                    if low[vi] > disc[pi] {
                        found.push((p, v));
                    }
                }
            }
        }
    }
    if found.is_empty() && chips.is_empty() {
        return Ok(BridgeList::default());
    }
    // The members by discovery time, per domain: a subtree is an interval of discovery times.
    let mut by_domain: BTreeMap<usize, Vec<(u32, u64)>> = BTreeMap::new();
    for (domain, site, count) in members {
        by_domain
            .entry(*domain)
            .or_default()
            .push((disc[dense(*site) as usize], *count));
    }
    let mut prefix: BTreeMap<usize, (Vec<u32>, Vec<u128>)> = BTreeMap::new();
    for (domain, mut at) in by_domain {
        at.sort_unstable();
        let mut sums = Vec::with_capacity(at.len() + 1);
        let mut sum = 0u128;
        sums.push(0);
        for (_, c) in &at {
            sum += u128::from(*c);
            sums.push(sum);
        }
        prefix.insert(domain, (at.iter().map(|(t, _)| *t).collect(), sums));
    }
    let within = |domain: &(Vec<u32>, Vec<u128>), from: u32, to: u32| -> u128 {
        let lo = domain.0.partition_point(|t| *t < from);
        let hi = domain.0.partition_point(|t| *t <= to);
        domain.1[hi] - domain.1[lo]
    };
    let mut fabric: Vec<(u64, u64)> = Vec::with_capacity(found.len());
    let mut losing: Vec<LostPairs> = Vec::new();
    let mut uncertain = 0;
    for (p, v) in found {
        let (a, b) = (u64::from(sites[p as usize]), u64::from(sites[v as usize]));
        let bridge = (a.min(b), a.max(b));
        let root = root_of[v as usize] as usize;
        let mut lost = Vec::new();
        for (domain, at) in &prefix {
            let total = within(at, disc[root], last[root]);
            let below = within(at, disc[v as usize], last[v as usize]);
            let pairs = below * (total - below);
            if pairs > 0 {
                lost.push((*domain, pairs));
            }
        }
        // The units in series on the edge, each a bridge that separates the same parts: the two
        // attachments of an internal link between chips, a cable and the links of the composite
        // ports it ends on (a pair that is one connection).
        let edge = &pairs[parent_edge[v as usize] as usize];
        let units = if edge.internal { 2 } else { 1 + edge.series };
        if edge.units().1 > 1 {
            uncertain += units as usize;
        }
        for _ in 0..units {
            fabric.push(bridge);
            if !lost.is_empty() {
                losing.push(LostPairs {
                    bridge,
                    by_domain: lost.clone(),
                });
            }
        }
    }
    // A member cabled to a composite switch hangs on its chip by the port's own link, a unit of the
    // flat check of its own: a bridge (the port holds the switch) that loses the member's pairs.
    for (domain, site, count) in members {
        if !chips.contains(site) || *count == 0 {
            continue;
        }
        let at = prefix.get(domain).expect("the domain of a member");
        let root = root_of[dense(*site) as usize] as usize;
        let total = within(at, disc[root], last[root]);
        for _ in 0..*count {
            let bridge = (u64::from(*site), u64::from(*site));
            fabric.push(bridge);
            if total > 1 {
                losing.push(LostPairs {
                    bridge,
                    by_domain: vec![(*domain, total - 1)],
                });
            }
        }
    }
    if uncertain > 0 {
        return Err((fabric.len() - uncertain, fabric.len()));
    }
    fabric.sort_unstable();
    losing.sort_by_key(|l| l.bridge);
    Ok((fabric, losing))
}

/// What the facts are made of: the hub multigraph, the members behind its hubs and the shared
/// cables.
pub(super) struct Analysis {
    graph: CutGraph,
    /// `(domain, hub site, members)` per terminal group.
    members: Vec<(usize, u32, u64)>,
    /// The near member of each direct link. The far member names the attachment bridge.
    direct_near: HashMap<usize, HashSet<u64>>,
    #[cfg(test)]
    attachment_walks: std::sync::atomic::AtomicUsize,
    /// The sites of the chips of composite switches (RT-ARCH-1003).
    chips: HashSet<u32>,
    attachment: u128,
    shared: u128,
    inferred: bool,
}

pub(super) fn analyse(cx: &BuildCx<'_>) -> Result<std::result::Result<Analysis, String>> {
    let skeleton = cx.get::<SkeletonAll>(Whole)?;
    if let Some(why) = &skeleton.unsupported {
        return Ok(Err(format!("the skeleton is unsupported: {why}")));
    }
    for component in &skeleton.components {
        if let Some(why) = &component.unsupported {
            return Ok(Err(format!(
                "the skeleton of domain {} is unsupported: {why}",
                component.key
            )));
        }
    }
    let domains = cx.get::<super::domains::Domains>(Whole)?;
    // With no declared domains the skeleton may hold one inferred component.
    let declared = usize::try_from(
        domains
            .classes
            .iter()
            .map(|class| class.count)
            .sum::<u128>(),
    )?;
    let inferred = declared == 0;
    if skeleton.components.len()
        != declared + usize::from(inferred && !skeleton.components.is_empty())
    {
        return Ok(Err(format!(
            "{} of {declared} reachability domains have no skeleton component",
            declared.saturating_sub(skeleton.components.len())
        )));
    }
    // Members no cable holds (a pad joined by an internal link, a NIC no cable reaches) are
    // decided by the fabric's own guards: a lone computer port is no bridge, anything else is
    // not composed. A computer with NVLink ports and no declared domain is refused there too.
    let mut held_all = true;
    for component in &skeleton.components {
        if component.domain >= declared {
            continue;
        }
        let (class, _) = domains
            .instance_at_key(cx, &component.key)?
            .with_context(|| format!("domain {} has no declared placement", component.key))?;
        let attached = component
            .groups
            .iter()
            .map(|group| u128::from(group.count))
            .sum::<u128>();
        if attached != domains.len(class) {
            held_all = false;
            break;
        }
    }
    if inferred || !held_all || skeleton.stats.direct_links > 0 {
        let fc = super::graph_fabric::fabric_components(cx)?;
        if let Some(why) = fc.unsupported {
            return Ok(Err(format!("the fabric is unsupported: {why}")));
        }
    }
    // A switch with one port is a leaf with a switch: the contraction here knows hubs only.
    let shapes = cx.get::<Shapes>(Whole)?;
    let counts = placements(cx);
    let order = cx.get::<super::flat_order::FlatVertexKey>(Whole)?;
    for term in cx.ids().keys() {
        // An NVLink switch is an envelope (a terminal of the skeleton by shape), not a switch of
        // one port.
        if matches!(shapes[term.0 as usize], Shape::Terminal)
            && counts[term.0 as usize] > 0
            && !order.device(term).is_some_and(|info| info.nvswitch)
            && cx
                .kind(term)?
                .is_some_and(|k| k == fabric_verilog::specification::ComponentKind::Switch)
        {
            return Ok(Err(format!(
                "{} is a switch with a single port",
                cx.ids().name(term)
            )));
        }
    }
    let cables = match Cables::new(cx)? {
        Ok(cables) => cables,
        Err(why) => return Ok(Err(why)),
    };
    let (mut pairs, anchors, terminals, chips) = match hub_pairs(cx, &cables)? {
        Ok(found) => found,
        Err(why) => return Ok(Err(why)),
    };
    let known = match refine_composite_pairs(cx, &mut pairs)? {
        Ok(known) => known,
        Err(why) => return Ok(Err(why)),
    };
    let shared = match shared_cells(cx, &cables, &pairs, &terminals, &known)? {
        Ok(shared) => shared,
        Err(why) => return Ok(Err(why)),
    };
    let mut members: Vec<(usize, u32, u64)> = Vec::new();
    let mut direct_near: HashMap<_, HashSet<_>> = HashMap::new();
    let mut attachment = 0u128;
    for component in &skeleton.components {
        for g in &component.groups {
            members.push((component.domain, component.hubs[g.anchor as usize], g.count));
            if g.direct_end() == Some(0) {
                direct_near
                    .entry(component.domain)
                    .or_default()
                    .insert(g.intervals[0].0);
            } else {
                attachment += u128::from(g.count);
            }
        }
    }
    Ok(Ok(Analysis {
        graph: CutGraph::new(&pairs, &anchors),
        members,
        direct_near,
        #[cfg(test)]
        attachment_walks: Default::default(),
        chips,
        attachment,
        shared,
        inferred,
    }))
}

/// The facts of `graph.no_bridges` over the unexpanded design.
pub fn bridge_facts(cx: &BuildCx<'_>) -> Result<BridgeFacts> {
    Ok(match analyse(cx)? {
        Ok(analysis) => analysis.facts(),
        Err(why) => refuse(why),
    })
}

impl Analysis {
    pub(super) fn facts(&self) -> BridgeFacts {
        let Self {
            graph,
            members,
            chips,
            ..
        } = self;
        // A cable of several connections that can be one unit and ends on a composite switch: which of
        // the port links in series are parallel depends on the ports the connections land on, which
        // the closed classes do not carry.
        if let Some(p) = graph.ambiguous_port {
            return refuse(format!(
                "{} connections between hubs {} and {} can be one cable that ends on a composite switch: the ports they land on are not in the closed classes (RT-ARCH-1003)",
                p.lanes, p.lo, p.hi
            ));
        }
        // The most bridges: every pair that can be one unit is. The fewest: only the pairs that
        // surely are.
        let (fabric_bridges, losing) = match bridges(graph, members, chips) {
            Ok(exact) => exact,
            Err((fewest, most)) => return refuse(format!(
                "{fewest} to {most} fabric bridges, by how many cable instances the lanes of the ambiguous hub pairs share"
            )),
        };
        BridgeFacts {
            fabric_bridges,
            losing,
            attachment_bridges: self.attachment,
            shared_segments: self.shared,
            inferred: self.inferred,
            unsupported: None,
        }
    }
}

/// The first `k` attachment bridges in the order of the flat sample (most required pairs lost
/// first, then the label), each as the flat label: the segments of the member's cable route,
/// sorted as strings, joined by " -> ". An attachment bridge loses the pairs of its member
/// against the members of its domain that share its connected piece. The members of each domain
/// are walked in parallel, each task keeping its `k` least, and the lists are merged: the cost
/// is the member count, never a list of the lanes.
pub fn sample_attachment_bridges(cx: &BuildCx<'_>, k: usize) -> Result<Vec<String>> {
    match analyse(cx)? {
        Ok(analysis) => sample_attachment_bridges_of(cx, &analysis, k),
        Err(why) => anyhow::bail!("the attachment bridges are not composed: {why}"),
    }
}

pub(super) fn sample_attachment_bridges_with_model(
    cx: &BuildCx<'_>,
    model: &fabric_model::normalized::Model,
    analysis: &Analysis,
    sample: usize,
) -> Result<Vec<String>> {
    if let Ok(Some(names)) =
        super::design_rows::direct_attachment_sample(cx, model, analysis.attachment, sample)
    {
        return Ok(names);
    }
    ranked_attachment_sample(
        cx,
        analysis,
        sample,
        super::wiring::closed_lanes::placement_invariant_wiring(model),
    )
}

pub(super) fn sample_attachment_bridges_of(
    cx: &BuildCx<'_>,
    a: &Analysis,
    k: usize,
) -> Result<Vec<String>> {
    ranked_attachment_sample(cx, a, k, false)
}

fn ranked_attachment_sample(
    cx: &BuildCx<'_>,
    a: &Analysis,
    k: usize,
    group_closed_routes: bool,
) -> Result<Vec<String>> {
    use super::wiring::{lane_path, render_chain, Locator};
    use rayon::prelude::*;
    type Found = Vec<(std::cmp::Reverse<u128>, String)>;
    fn trim(found: &mut Found, k: usize) {
        found.sort();
        found.truncate(k);
    }
    fn merge(mut left: Found, right: Found, k: usize) -> Found {
        left.extend(right);
        trim(&mut left, k);
        left
    }
    anyhow::ensure!(
        !(a.inferred && a.attachment > 0),
        "the attachment bridges of the inferred domain are not named: it has no member list"
    );
    if a.inferred || k == 0 {
        return Ok(Vec::new());
    }
    // The connected pieces of the hub multigraph, and the members of each domain in each.
    let mut total: BTreeMap<(u32, usize), u128> = BTreeMap::new();
    for (domain, site, count) in &a.members {
        let piece = a.graph.piece_of(*site).expect("a member anchor");
        *total.entry((piece, *domain)).or_default() += u128::from(*count);
    }
    let domains = cx.get::<super::domains::Domains>(Whole)?;
    let skeleton = cx.get::<SkeletonAll>(Whole)?;
    let locator = Locator::new(cx);
    let mut found: Found = Vec::new();
    for component in &skeleton.components {
        let domain = component.domain;
        let key = &component.key;
        let (class, instance) = domains
            .instance_at_key(cx, key)?
            .with_context(|| format!("domain {key} has no declared placement"))?;
        let direct = a.direct_near.get(&domain);
        // In a fully accounted, single connected piece, every attachment
        // loses the same number of pairs. The text of its route breaks ties.
        if group_closed_routes
            && component
                .groups
                .iter()
                .all(|group| group.direct_end().is_none())
        {
            let mut sizes = total
                .iter()
                .filter(|((_, d), _)| *d == domain)
                .map(|(_, &count)| count);
            let members = domains.len(class);
            if sizes.next() == Some(members) && sizes.next().is_none() {
                if let Ok(Some(labels)) =
                    attachment_sample::closed_labels(cx, &domains, class, instance, k, a)
                {
                    let rank = std::cmp::Reverse(members.saturating_sub(1));
                    found.extend(labels.into_iter().map(|label| (rank, label)));
                    trim(&mut found, k);
                    continue;
                }
            }
        }
        let part = domains
            .member_paths_at(cx, class, instance)
            .par_bridge()
            .try_fold(Vec::new, |mut found: Found, member| -> Result<Found> {
                if let Some(direct) = direct {
                    let position = domains
                        .report_member_position(cx, class, instance, &member)?
                        .context("a bridge terminal has no position in its domain")?;
                    if direct.contains(&u64::try_from(position)?) {
                        return Ok(found);
                    }
                }
                let Some((device, tail)) = member.rsplit_once('/') else {
                    return Ok(found);
                };
                let part = locator.locate(device)?;
                let start = locator.terminal(&part, tail)?;
                #[cfg(test)]
                a.attachment_walks
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(path) = lane_path(cx, &start)? else {
                    return Ok(found);
                };
                let Some(hub) = pin_site(cx, &path.end)? else {
                    return Ok(found);
                };
                let Some(piece) = a.graph.piece_of(hub) else {
                    return Ok(found);
                };
                let pairs = total
                    .get(&(piece, domain))
                    .copied()
                    .unwrap_or(0)
                    .saturating_sub(1);
                let mut segments: Vec<String> = path
                    .cables()
                    .map(|cable| render_chain(cx, cx.ids().root(), cable))
                    .collect();
                segments.sort_unstable();
                found.push((std::cmp::Reverse(pairs), segments.join(" -> ")));
                if found.len() >= 4 * k.max(16) {
                    trim(&mut found, k);
                }
                Ok(found)
            })
            .try_reduce(Vec::new, |l, r| Ok(merge(l, r, k)))?;
        found = merge(found, part, k);
    }
    trim(&mut found, k);
    Ok(found.into_iter().map(|(_, label)| label).collect())
}

/// The global site of the device at the end of a chain.
pub(super) fn site_of(cx: &BuildCx<'_>, chain: &[super::ids::LocalCell]) -> Result<u32> {
    let ids = cx.ids();
    let (mut term, mut site) = (ids.root(), 0u64);
    for cell in chain {
        site += cx.get::<Sites>(term)?.offset[cell.index()];
        term = ids.child(term, *cell);
    }
    Ok(u32::try_from(site)?)
}

/// The site of a terminal, which can belong to a chip within the device at the end of the chain.
pub(super) fn pin_site(cx: &BuildCx<'_>, end: &super::wiring::Pinned) -> Result<Option<u32>> {
    let base = site_of(cx, &end.chain)?;
    let root = cx.ids().root();
    let terms = super::wiring::terms_along(cx, root, &end.chain);
    let term = *terms.last().expect("a terminal belongs to a part");
    let Some(composite) = super::hop_runs::composite_of(cx, term)? else {
        return Ok(Some(base));
    };
    let pin = cx.terminal_id(term, end.pin)?;
    Ok(composite.port_site.get(&pin).map(|chip| base + chip))
}

/// The cable paths leaving one switching site. For a composite switch the tray's pins are
/// partitioned by their bound chips; a path from another chip does not leave this site.
pub(super) fn paths_from_site(
    cx: &BuildCx<'_>,
    locator: &super::wiring::Locator<'_, '_>,
    site: u32,
) -> Result<Vec<super::wiring::LanePath>> {
    use super::wiring::{lane_path, terms_along, Pinned};

    let root = cx.ids().root();
    let device = super::skeleton::site_path(cx, u64::from(site))?;
    let part = locator.locate(&device)?;
    let terms = terms_along(cx, root, &part);
    let term = *terms.last().expect("a switching site belongs to a part");
    let bound = cx.get::<super::parts::Bound>(term)?;
    let ports = super::parts::bound_of(&bound)
        .with_context(|| format!("{device} has no specification"))?
        .specification
        .terminals
        .len();
    let mut paths = Vec::new();
    for pin in 0..ports {
        let start = Pinned {
            chain: part.clone(),
            pin: super::internal::LocalPin(pin as u32),
        };
        if pin_site(cx, &start)? == Some(site) {
            paths.extend(lane_path(cx, &start)?);
        }
    }
    Ok(paths)
}

pub(super) struct NamedBridge {
    pub(super) label: String,
    pub(super) by_domain: Vec<(usize, u128)>,
}

fn port_bridge_label(cx: &BuildCx<'_>, port: &super::wiring::Pinned) -> Result<Option<String>> {
    use super::wiring::{render_chain, terms_along};
    let root = cx.ids().root();
    let terms = terms_along(cx, root, &port.chain);
    let term = *terms.last().expect("a terminal belongs to a part");
    let Some(composite) = super::hop_runs::composite_of(cx, term)? else {
        return Ok(None);
    };
    let id = cx.terminal_id(term, port.pin)?;
    let label = composite.port_links.get(&id).with_context(|| {
        format!(
            "port {id} of the composite switch {} has no chip link",
            cx.ids().name(term)
        )
    })?;
    Ok(Some(fabric_model::internal_graph::component_path(
        &render_chain(cx, root, &port.chain),
        label,
    )))
}

/// Name each fact through its term and its port. Several removable units can share a site pair,
/// and ports on the same chip can lose pairs in different domains.
pub(super) fn named_fabric_bridges(
    cx: &BuildCx<'_>,
    model: &fabric_model::normalized::Model,
    facts: &BridgeFacts,
) -> Result<Vec<NamedBridge>> {
    use super::{
        domains::{DomainListing, Domains},
        wiring::{render_chain, render_terminal, terms_along, Locator},
    };
    use fabric_model::internal_graph::component_path;

    let root = cx.ids().root();
    let locator = Locator::new(cx);
    let member_domains = facts
        .fabric_bridges
        .iter()
        .any(|(lo, hi)| lo == hi)
        .then(|| -> Result<_> {
            Ok((cx.get::<Domains>(Whole)?, DomainListing::for_report(model)?))
        })
        .transpose()?;
    let mut counts = BTreeMap::new();
    for &pair in &facts.fabric_bridges {
        *counts.entry(pair).or_insert(0usize) += 1;
    }
    let mut named = Vec::with_capacity(facts.fabric_bridges.len());
    for ((lo, hi), count) in counts {
        let device = super::skeleton::site_path(cx, lo)?;
        let part = locator.locate(&device)?;
        let terms = terms_along(cx, root, &part);
        let term = *terms.last().expect("a bridge site belongs to a device");
        let lo_base = u64::from(site_of(cx, &part)?);
        let hi_device = super::skeleton::site_path(cx, hi)?;
        let losses = |domain: Option<usize>| -> Vec<(usize, u128)> {
            facts
                .losing
                .iter()
                .find(|loss| {
                    loss.bridge == (lo, hi)
                        && domain.is_none_or(|d| loss.by_domain.iter().any(|(at, _)| *at == d))
                })
                .map_or_else(Vec::new, |loss| loss.by_domain.clone())
        };
        let begin = named.len();

        if lo != hi && device == hi_device {
            let composite = super::hop_runs::composite_of(cx, term)?
                .context("two distinct sites on the same device must belong to its chips")?;
            let pair = (u32::try_from(lo - lo_base)?, u32::try_from(hi - lo_base)?);
            let labels = composite
                .link_attachments
                .get(&pair)
                .with_context(|| format!("the chips of {device} at {lo} and {hi} have no link"))?;
            for label in labels {
                named.push(NamedBridge {
                    label: component_path(&device, label),
                    by_domain: losses(None),
                });
            }
        } else {
            let mut cables = BTreeSet::new();
            let mut a_ports = BTreeSet::new();
            let mut b_ports = BTreeSet::new();
            for path in paths_from_site(cx, &locator, u32::try_from(lo)?)? {
                if lo == hi {
                    let endpoint = render_terminal(cx, root, &path.end)?;
                    let (domains, order) = member_domains.as_ref().expect("a same-site bridge");
                    let mut ranks = Vec::new();
                    for member in domains.locate(cx, &endpoint)? {
                        let key = domains.instance_key(cx, member.class, member.instance);
                        ranks.push(order.rank_of(model, &key)?.with_context(|| {
                            format!("bridge terminal {endpoint} names unknown domain {key}")
                        })?);
                    }
                    ranks.sort_unstable();
                    for domain in ranks {
                        let label = port_bridge_label(cx, &path.start)?
                            .context("a member port bridge needs a chip link")?;
                        named.push(NamedBridge {
                            label,
                            by_domain: losses(Some(domain)),
                        });
                    }
                } else if pin_site(cx, &path.end)?.map(u64::from) == Some(hi) {
                    cables.extend(path.cables().map(|cable| render_chain(cx, root, cable)));
                    a_ports.extend(port_bridge_label(cx, &path.start)?);
                    b_ports.extend(port_bridge_label(cx, &path.end)?);
                }
            }
            if lo != hi {
                anyhow::ensure!(
                    !cables.is_empty(),
                    "no lane of {device} reaches the hub at site {hi}"
                );
                named.push(NamedBridge {
                    label: cables.into_iter().collect::<Vec<_>>().join(" -> "),
                    by_domain: losses(None),
                });
                for ports in [a_ports, b_ports] {
                    if ports.len() == 1 {
                        named.push(NamedBridge {
                            label: ports.into_iter().next().expect("one port"),
                            by_domain: losses(None),
                        });
                    }
                }
            }
        }
        anyhow::ensure!(
            named.len() - begin == count,
            "sites {lo} and {hi} of {device}: named {} fabric bridges, expected {count}",
            named.len() - begin,
        );
    }
    Ok(named)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(lo: u32, hi: u32, lanes: u32) -> Pair {
        Pair {
            lo,
            hi,
            lanes,
            tuple_max: 4,
            distinct: true,
            types: 0,
            internal: false,
            series: 0,
            exact_units: None,
        }
    }

    fn found(pairs: &[Pair], members: &[(usize, u32, u64)]) -> (Vec<(u64, u64)>, Vec<LostPairs>) {
        let anchors: Vec<u32> = members.iter().map(|m| m.1).collect();
        bridges(&CutGraph::new(pairs, &anchors), members, &HashSet::new()).unwrap()
    }

    #[test]
    fn every_edge_of_a_path_is_a_bridge_and_a_parallel_pair_is_not() {
        // 1 - 2 - 3 - 4, the middle edge doubled: the outer two are bridges.
        let (fabric, _) = found(&[pair(1, 2, 1), pair(2, 3, 2), pair(3, 4, 1)], &[]);
        assert_eq!(fabric, vec![(1, 2), (3, 4)]);
        let (fabric, _) = found(&[pair(1, 2, 1), pair(2, 3, 1), pair(3, 4, 1)], &[]);
        assert_eq!(fabric, vec![(1, 2), (2, 3), (3, 4)]);
    }

    #[test]
    fn a_cycle_has_no_bridge_and_a_tail_on_it_has_one() {
        let cycle = [pair(1, 2, 1), pair(2, 3, 1), pair(1, 3, 1)];
        assert_eq!(found(&cycle, &[]).0, vec![]);
        let mut tail = cycle.to_vec();
        tail.push(pair(3, 9, 1));
        assert_eq!(found(&tail, &[]).0, vec![(3, 9)]);
    }

    #[test]
    fn a_bridge_loses_the_product_of_the_members_of_its_sides_per_domain() {
        // 1 - 2 - 3 with two members behind hub 1, three behind hub 2 and one behind hub 3, in
        // two domains: the bridge 1-2 splits 2 from 4 members of domain 0 and none of domain 1.
        let pairs = [pair(1, 2, 1), pair(2, 3, 1)];
        let members = [(0, 1, 2), (0, 2, 3), (0, 3, 1), (1, 3, 5)];
        let (fabric, losing) = found(&pairs, &members);
        assert_eq!(fabric, vec![(1, 2), (2, 3)]);
        let at = |bridge| losing.iter().find(|l| l.bridge == bridge).unwrap();
        assert_eq!(at((1, 2)).by_domain, vec![(0, 2 * 4)]);
        assert_eq!(at((2, 3)).by_domain, vec![(0, 5 * 1)]);
    }

    #[test]
    fn repeated_neighborhoods_keep_real_cuts_and_their_member_counts() {
        let mut pairs = Vec::new();
        for source in 0..16 {
            for target in 20..28 {
                pairs.push(pair(
                    source,
                    target,
                    1 + u32::from(source == 7 && target == 25),
                ));
            }
        }
        // The last source has one extra physical link to a leaf, so its row differs.
        pairs.push(pair(15, 99, 1));
        let ambiguous = &mut pairs[8 * 8 + 5];
        ambiguous.series = 1;
        ambiguous.distinct = false;
        ambiguous.lanes = 2;
        let graph = CutGraph::new(&pairs, &[]);
        let unresolved = graph
            .ambiguous_port
            .expect("an omitted pair still has a composite port");
        assert_eq!((unresolved.lo, unresolved.hi), (8, 25));
        pairs[8 * 8 + 5].exact_units = Some(2);
        let (cuts, losses) = found(&pairs, &[(0, 0, 2), (0, 14, 3), (0, 99, 7)]);
        assert_eq!(cuts, [(15, 99)]);
        assert_eq!(losses[0].by_domain, [(0, 35)]);
        assert_eq!(
            certificate_rows(&pairs).map(<[Pair]>::len).sum::<usize>(),
            2 * 8 + 13 * 2 + 9
        );
    }

    #[test]
    fn placed_cut_witnesses_preserve_shared_cable_depth_and_external_connections() {
        let mut pairs: Vec<_> = (0..8)
            .flat_map(|lo| (8..16).map(move |hi| pair(lo, hi, 1)))
            .collect();
        pairs.push(pair(7, 16, 1));
        let omitted = pairs.iter_mut().find(|p| (p.lo, p.hi) == (6, 14)).unwrap();
        omitted.lanes = 9;
        omitted.types = 1 << 5;
        let body = std::sync::Arc::new(CableRegion::new(pairs));
        assert!(!body.witnesses.iter().any(|p| p.types == 1 << 5));
        let sites: Vec<_> = (0..17).map(|s| 2 * s).collect();
        let placed = |base| PlacedRegion {
            base,
            sites: &sites,
            shape: std::sync::Arc::clone(&body),
        };
        let regions = [placed(0), placed(1), placed(100)];
        let members = [(0, 0, 2), (0, 32, 3), (1, 1, 5), (1, 33, 7)];
        for (extra, chips) in [
            (vec![], HashSet::new()),
            (vec![pair(12, 28, 1), pair(0, 1, 1)], HashSet::new()),
            (vec![], HashSet::from([28])),
        ] {
            let mut full = extra.clone();
            for region in &regions {
                full.extend(body.pairs.iter().map(|p| Pair {
                    lo: region.base + sites[p.lo as usize],
                    hi: region.base + sites[p.hi as usize],
                    ..*p
                }));
            }
            let mut compact = extra;
            let mut compact_depth = [0; 64];
            append_regions(&mut compact, &regions, &chips, &mut compact_depth);
            for rows in [&mut full, &mut compact] {
                rows.sort_unstable_by_key(|p| (p.lo, p.hi, p.internal));
                rows.dedup_by(|second, first| first.merge(second));
            }
            assert!(compact.len() < full.len());
            assert_eq!(found(&compact, &members), found(&full, &members));
            let mut full_depth = [0; 64];
            for pair in &full {
                update_depth(&mut full_depth, pair);
            }
            for pair in &compact {
                update_depth(&mut compact_depth, pair);
            }
            assert_eq!(compact_depth, full_depth);
            if chips.contains(&28) {
                assert!(compact
                    .iter()
                    .any(|p| (p.lo, p.hi) == (12, 28) && p.lanes == 9));
            }
        }
    }

    #[test]
    fn bridge_witnesses_equal_individual_edge_removals_on_five_sites() {
        let all: Vec<_> = (0..5)
            .flat_map(|a| (a + 1..5).map(move |b| (a, b)))
            .collect();
        let members: Vec<_> = (0..5).map(|site| (0, site, u64::from(1 + site))).collect();
        for mask in 0..1 << all.len() {
            let pairs: Vec<_> = all
                .iter()
                .enumerate()
                .filter(|(i, _)| mask & (1 << i) != 0)
                .map(|(i, &(a, b))| pair(a, b, if i % 4 == 0 { 2 } else { 1 }))
                .collect();
            let mut expected = Vec::new();
            let mut simple_bridge = false;
            for (failed, edge) in pairs.iter().enumerate() {
                let side = |start| {
                    let mut seen = 1u32 << start;
                    loop {
                        let before = seen;
                        for (i, p) in pairs.iter().enumerate() {
                            let ends = (1 << p.lo) | (1 << p.hi);
                            if i != failed && seen & ends != 0 {
                                seen |= ends;
                            }
                        }
                        if seen == before {
                            return seen;
                        }
                    }
                };
                let (a, b) = (side(edge.lo), side(edge.hi));
                simple_bridge |= a != b;
                if a != b && edge.lanes == 1 {
                    let count = |mask: u32| {
                        members
                            .iter()
                            .filter(|m| mask & (1 << m.1) != 0)
                            .map(|m| u128::from(m.2))
                            .sum::<u128>()
                    };
                    expected.push((
                        (u64::from(edge.lo), u64::from(edge.hi)),
                        count(a) * count(b),
                    ));
                }
            }
            assert_eq!(
                bridgeless_components(pairs.iter().map(|p| (p.lo, p.hi))).is_some(),
                !simple_bridge,
                "five-site adjacency mask {mask}"
            );
            let (cuts, lost) = found(&pairs, &members);
            assert_eq!(cuts, expected.iter().map(|&(e, _)| e).collect::<Vec<_>>());
            assert_eq!(
                lost.into_iter()
                    .map(|l| (l.bridge, l.total()))
                    .collect::<Vec<_>>(),
                expected
            );
        }
    }

    #[test]
    fn only_uncertain_units_on_a_cut_change_the_bridge_bounds() {
        let mut shared = pair(1, 2, 2);
        shared.distinct = false;
        let facts = |pairs: Vec<Pair>| {
            Analysis {
                graph: CutGraph::new(&pairs, &[]),
                members: vec![],
                chips: HashSet::new(),
                direct_near: HashMap::new(),
                attachment: 0,
                shared: 0,
                inferred: false,
                attachment_walks: Default::default(),
            }
            .facts()
        };
        let tail = pair(3, 4, 1);
        let cycle = facts(vec![shared, pair(2, 3, 1), pair(1, 3, 1), tail]);
        assert_eq!(cycle.unsupported, None);
        assert_eq!(cycle.fabric_bridges, [(3, 4)]);
        let path = facts(vec![shared, pair(2, 3, 1), tail]);
        assert!(
            path.unsupported
                .is_some_and(|why| why.starts_with("2 to 3 fabric bridges")),
            "expected a 2 to 3 fabric bridge range"
        );
    }

    #[test]
    fn a_pair_of_several_lanes_over_multi_lane_cables_is_ambiguous() {
        let mut p = pair(1, 2, 2);
        p.distinct = false;
        assert_eq!(p.units(), (1, 2));
        p.tuple_max = 1;
        assert_eq!(p.units(), (2, 2));
        p.lanes = 1;
        assert_eq!(p.units(), (1, 1));
    }

    #[test]
    fn naming_held_fabric_cuts_does_not_unfold_the_domain_classes() {
        use std::{fs, path::Path};

        let stage = tempfile::tempdir().unwrap();
        let source = stage.path();
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for (name, input) in [
            ("devices", "libraries/devices"),
            ("parts.json", "specifications/illustrative.json"),
        ] {
            std::os::unix::fs::symlink(repo.join(input), source.join(name)).unwrap();
        }
        fs::write(
            source.join("design.json"),
            r#"{"format":"computwin.design.v1","top":"design","sources":["design.v"],"library_dirs":["devices"],"specifications":["parts.json"],"constraints":["constraints.tcl"]}"#,
        )
        .unwrap();
        fs::write(
            source.join("design.v"),
            r#"module pod;
    wire [15:0] l, r;
    wire a, b;
    rt_leaf16 left(.p(l)), right(.p(r));
    rt_server host_a(.uplink(a)), host_b(.uplink(b));
    rt_fiber #(.LENGTH_MM(1000)) ca(.a(a),.b(l[0])), cb(.a(b),.b(r[0])),
        transit(.a(l[1]),.b(r[1]));
endmodule
module design;
    genvar i;
    for (i=0; i<12; i=i+1) begin: copies
        pod p();
    end
endmodule"#,
        )
        .unwrap();
        fs::write(
            source.join("constraints.tcl"),
            r#"current_block pod {
    create_network_domain fabric
    set_property RT_REACHABILITY_TERMINALS [concat [get_pins host_a/uplink] [get_pins host_b/uplink]] [get_domains fabric]
}"#,
        )
        .unwrap();
        assert_held_cut_names(&source.join("design.json"), 12, 24, false);
    }

    #[test]
    fn same_chip_fabric_cuts_use_the_exact_rank_of_the_selected_member() {
        use std::{fs, path::Path};
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/verilog/composite-switch");
        let dir = tempfile::tempdir().unwrap();
        fs::copy(
            fixture.join("devices.json"),
            dir.path().join("devices.json"),
        )
        .unwrap();
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(fixture.join("design.json")).unwrap()).unwrap();
        manifest["constraints"] = serde_json::json!(["constraints.tcl"]);
        fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();

        let text = fs::read_to_string(fixture.join("design.v")).unwrap();
        let (modules, original) = text.split_once("module design;").unwrap();
        let body = original
            .strip_suffix(
                "endmodule
",
            )
            .unwrap();
        let backup = body
            .replace("a_end", "c_end")
            .replace("b_end", "d_end")
            .replace("tray_port", "backup_port")
            .replace("host a(", "host c(")
            .replace("host b(", "host d(")
            .replace("tray t(", "tray backup(")
            .replace("lead lead_a(", "lead lead_c(")
            .replace("lead lead_b(", "lead lead_d(");
        fs::write(
            dir.path().join("design.v"),
            format!(
                "{modules}module pod;{body}{backup}endmodule
module design;
    genvar i;
    for (i=0; i<12; i=i+1) begin: copies
        pod p();
    end
endmodule
"
            ),
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            r#"current_block pod {
    create_network_domain fabric
    set_property RT_REACHABILITY_TERMINALS [concat [get_pins a/nic] [get_pins b/nic]] [get_domains fabric]
    create_network_domain backup
    set_property RT_REACHABILITY_TERMINALS [concat [get_pins c/nic] [get_pins d/nic]] [get_domains backup]
}"#,
        )
        .unwrap();

        assert_held_cut_names(&dir.path().join("design.json"), 96, 48, true);
    }

    fn assert_held_cut_names(
        input: &std::path::Path,
        cuts: usize,
        attachments: u128,
        has_same_site: bool,
    ) {
        use crate::{build::scoped, verilog};
        use fabric_verilog::{elaborate::Elaborator, project::Project};

        let project = Project::load(input).unwrap();
        let (registry, _) = verilog::read_specifications(&project).unwrap();
        let mut elaborator = Elaborator::default();
        elaborator.omit_index_copies = true;
        let blocks = elaborator
            .elaborate_blocks(&project, &Default::default())
            .unwrap();
        let constraints = scoped::evaluate(&project, &blocks).unwrap();
        let context = || {
            BuildCx::new(&blocks, &registry)
                .unwrap()
                .with_scoped(&constraints)
        };
        let physical = context();
        let model = crate::build::term_lower(&physical).unwrap();
        let expanded = crate::build::expand::expand_derived(&model, &physical).unwrap();
        let independent_keys: Vec<_> = expanded
            .required_reachability_domains
            .keys()
            .cloned()
            .collect();
        let scope = crate::native_reachability_scope_contract(&expanded).unwrap();
        let (graph, _directory) =
            fabric_verify::generators::build_graph_from_def_with_scope(&expanded, scope).unwrap();
        use fabric_validate::{GraphCheck, GraphContext};
        let flat = fabric_validate::graph::NoBridges.check(&GraphContext { graph: &graph });
        let details = flat.details.unwrap();
        assert_eq!(details["fabric_cable_bridges"], cuts);
        let facts = bridge_facts(&physical).unwrap();
        assert_eq!(facts.fabric_bridges.len(), cuts);
        assert_eq!(facts.attachment_bridges, attachments);
        assert_eq!(
            facts.fabric_bridges.iter().any(|(lo, hi)| lo == hi),
            has_same_site
        );

        let printer = context();
        let mut named = named_fabric_bridges(&printer, &model, &facts)
            .unwrap()
            .into_iter()
            .map(|bridge| {
                (
                    bridge.label,
                    bridge
                        .by_domain
                        .iter()
                        .map(|(_, pairs)| pairs)
                        .sum::<u128>(),
                )
            })
            .collect::<Vec<_>>();
        named.sort_unstable();
        assert_eq!(named.len(), cuts);
        assert!(named.iter().all(|(_, pairs)| *pairs == 1));
        assert_eq!(
            serde_json::to_value(
                named
                    .iter()
                    .take(10)
                    .map(|(label, _)| label)
                    .collect::<Vec<_>>()
            )
            .unwrap(),
            details["sample_fabric_bridges"]
        );
        assert_eq!(
            serde_json::to_value(
                named
                    .iter()
                    .take(10)
                    .map(|(_, pairs)| pairs)
                    .collect::<Vec<_>>()
            )
            .unwrap(),
            details["sample_fabric_bridge_lost_required_pairs"]
        );
        assert_eq!(printer.claim_placement_listings(), 0);
        assert!(!printer.counters().contains_key("SkeletonAll"));
        let order = super::super::domains::DomainListing::for_report(&model).unwrap();
        for (rank, key) in independent_keys.iter().enumerate() {
            assert_eq!(order.rank_of(&model, key).unwrap(), Some(rank), "{key}");
        }
        assert_eq!(order.rank_of(&model, "domain:missing").unwrap(), None);
        let rank = |part: &str| {
            independent_keys
                .iter()
                .position(|key| key.contains(part))
                .unwrap()
        };
        assert!(rank("%5B10%5D") < rank("%5B2%5D"), "{independent_keys:?}");
    }

    #[test]
    fn repeated_halls_reuse_bridge_groups_and_match_the_exhaustive_sample() {
        use fabric_verilog::{elaborate::Elaborator, project::Project};
        use std::fs;
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/verilog/hyperscale-2gw");
        let stage = tempfile::tempdir().unwrap();
        for name in [
            "design.v",
            "components.v",
            "constraints.tcl",
            "specifications.json",
        ] {
            fs::copy(fixture.join(name), stage.path().join(name)).unwrap();
        }
        let work = |halls| {
            let mut manifest: serde_json::Value =
                serde_json::from_slice(&fs::read(fixture.join("design.json")).unwrap()).unwrap();
            manifest["parameters"] = serde_json::json!({
                "HALLS": halls, "FLOORS": 2, "SPINE_HALLS": 2, "ROWS_PER_HALL": 2, "RACKS_PER_ROW": 2
            });
            let entry = stage.path().join("design.json");
            fs::write(&entry, manifest.to_string()).unwrap();
            let project = Project::load(&entry).unwrap();
            let (registry, _) = crate::verilog::read_specifications(&project).unwrap();
            let design = Elaborator::default()
                .elaborate_blocks(&project, &Default::default())
                .unwrap();
            let scoped = crate::build::scoped::evaluate(&project, &design).unwrap();
            let cx = BuildCx::new(&design, &registry)
                .unwrap()
                .with_scoped(&scoped);
            let model = crate::build::term_lower(&cx).unwrap();
            let skeleton = cx.get::<SkeletonAll>(Whole).unwrap();
            assert!(
                skeleton.stats.domain_candidate_checks < skeleton.stats.terminals,
                "{} domain probes for {} member terminals in {halls} halls",
                skeleton.stats.domain_candidate_checks,
                skeleton.stats.terminals
            );
            let before = super::super::hop_runs::shim_calls();
            let analysis = analyse(&cx).unwrap().unwrap();
            let expansions = super::super::hop_runs::shim_calls() - before;
            let expected = sample_attachment_bridges_of(&cx, &analysis, 1).unwrap();
            assert_eq!(expected.len(), 1);
            analysis
                .attachment_walks
                .store(0, std::sync::atomic::Ordering::Relaxed);
            assert_eq!(
                sample_attachment_bridges_with_model(&cx, &model, &analysis, 1).unwrap(),
                expected
            );
            let walks = analysis
                .attachment_walks
                .load(std::sync::atomic::Ordering::Relaxed) as u128;
            assert!(
                walks < analysis.attachment,
                "{walks} walks for {} members",
                analysis.attachment
            );
            (cx.ids().len(), expansions)
        };
        let small = work(4);
        let large = work(16);
        assert_eq!(
            small.0, large.0,
            "fixture should have the same number of definitions"
        );
        assert_eq!(
            small.1, large.1,
            "class/group expansions grew with hall count"
        );
    }

    #[test]
    fn mixed_open_domains_keep_attachment_rank_without_walking_each_member_lane() {
        use crate::{build::scoped, verilog};
        use fabric_verilog::{elaborate::Elaborator, project::Project};
        use std::{fs, path::Path};

        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for copies in [2, 12] {
            let stage = tempfile::tempdir().unwrap();
            let source = stage.path();
            for (name, input) in [
                ("devices", "libraries/devices"),
                ("parts.json", "specifications/illustrative.json"),
            ] {
                std::os::unix::fs::symlink(repo.join(input), source.join(name)).unwrap();
            }
            fs::write(
                source.join("design.json"),
                r#"{"format":"computwin.design.v1","top":"design","sources":["design.v"],"library_dirs":["devices"],"specifications":["parts.json"],"constraints":["constraints.tcl"]}"#,
            )
            .unwrap();
            fs::write(
                source.join("design.v"),
                r#"module solo(inout wire uplink);
    wire a;
    rt_server a_host(.uplink(a));
    rt_fiber #(.LENGTH_MM(1000)) a_link(.a(a),.b(uplink));
endmodule
module duo(inout wire [1:0] uplink);
    wire a, b;
    rt_server a_host(.uplink(a)), b_host(.uplink(b));
    rt_fiber #(.LENGTH_MM(1000)) a_link(.a(a),.b(uplink[0])), b_link(.a(b),.b(uplink[1]));
endmodule
module bank;
    wire [15:0] p;
    solo lone(.uplink(p[0]));
    duo paired(.uplink(p[2:1]));
    rt_leaf16 leaf(.p(p));
endmodule
module design;
    genvar i;
    for (i=0; i<COPIES; i=i+1) begin: banks bank unit(); end
endmodule"#
                    .replace("COPIES", &copies.to_string()),
            )
            .unwrap();
            fs::write(
                source.join("constraints.tcl"),
                r#"current_block solo {
    create_network_domain only
    set_property RT_REACHABILITY_TERMINALS [get_pins a_host/uplink] [get_domains only]
}
current_block duo {
    create_network_domain pair
    set_property RT_REACHABILITY_TERMINALS [concat [get_pins a_host/uplink] [get_pins b_host/uplink]] [get_domains pair]
}"#,
            )
            .unwrap();

            let input = source.join("design.json");
            let project = Project::load(&input).unwrap();
            let (registry, _) = verilog::read_specifications(&project).unwrap();
            let mut elaborator = Elaborator::default();
            elaborator.omit_index_copies = true;
            let blocks = elaborator
                .elaborate_blocks(&project, &Default::default())
                .unwrap();
            let constraints = scoped::evaluate(&project, &blocks).unwrap();
            let cx = BuildCx::new(&blocks, &registry)
                .unwrap()
                .with_scoped(&constraints);
            let model = crate::build::term_lower(&cx).unwrap();
            let expanded = crate::build::expand::expand_derived(&model, &cx).unwrap();
            let scope = crate::native_reachability_scope_contract(&expanded).unwrap();
            let (graph, _directory) =
                fabric_verify::generators::build_graph_from_def_with_scope(&expanded, scope)
                    .unwrap();
            use fabric_validate::{GraphCheck, GraphContext};
            let details = fabric_validate::graph::NoBridges
                .check(&GraphContext { graph: &graph })
                .details
                .unwrap();
            assert_eq!(details["endpoint_attachment_cable_bridges"], 3 * copies);
            let analysis = analyse(&cx).unwrap().unwrap();
            assert_eq!(analysis.attachment, (3 * copies) as u128);
            let actual = sample_attachment_bridges_with_model(&cx, &model, &analysis, 10).unwrap();
            assert_eq!(
                serde_json::to_value(actual).unwrap(),
                details["sample_attachment_bridges"]
            );
            assert_eq!(model.root, cx.ids().root());
            let walked = analysis
                .attachment_walks
                .load(std::sync::atomic::Ordering::Relaxed);
            eprintln!("ATTACHMENT-ROUTES copies={copies} walked={walked}");
            assert_eq!(
                walked, 0,
                "the physical cut summary already holds the support for the named sample"
            );
            assert!(crate::build::design_rows::direct_attachment_sample(
                &cx,
                &model,
                analysis.attachment - 1,
                10,
            )
            .unwrap()
            .is_none());
            let expected_all = sample_attachment_bridges_of(&cx, &analysis, 100).unwrap();
            assert_eq!(
                analysis
                    .attachment_walks
                    .load(std::sync::atomic::Ordering::Relaxed),
                3 * copies as usize,
            );
            assert_eq!(
                sample_attachment_bridges_with_model(&cx, &model, &analysis, 100).unwrap(),
                expected_all,
            );
        }
    }
}
