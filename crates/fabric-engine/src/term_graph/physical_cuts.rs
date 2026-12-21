//! Case-based folding of named cut units. A child with the same term, boundary
//! wiring and outside counts has the same cuts at every placement in that class.
mod demands;
mod edge_connectivity;
mod route_hubs;
mod switch_pair;
use demands::{Demands, Groups};
pub use edge_connectivity::{edge_connectivity, single_attachment_cut};
pub use switch_pair::switch_pair_cut;

use super::analyze::run_names::RunNames;
use super::connectivity::{
    Counts, Cut, CutTarget, Engine, LocalGraph, RunContexts, Signature, TermId, KIND_ENDPOINT,
    KIND_SWITCH,
};
use super::local_graph::{EdgeAttrs, LocalGraphs, PortNode, Relation, TermRows};
use anyhow::Context;
use fabric_analysis::check_summary as cs;
use fabric_model::domain_words::Vocabulary;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

std::thread_local! {
    static BRIDGE_NAME_PROBES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Placed candidates inspected to construct a bounded physical bridge sample.
#[doc(hidden)]
pub fn bridge_name_probes() -> usize {
    BRIDGE_NAME_PROBES.get()
}

mod routed_optical;
pub use routed_optical::{
    compact_routed_optical_cuts, routed_optical_cut_forest, wired_optical_partition,
    WiredComponents,
};

pub const POWER_WITNESS: u8 = 6;
// An outside endpoint still counts for physical bridge classification. Once
// across the boundary of another instance it cannot lose a pair in this one.
const OTHER_INSTANCE_ENDPOINT: u8 = 7;

fn named_internal_link(edge: &EdgeAttrs) -> bool {
    edge.relation == Some(Relation::InternalLink) && edge.link_identity.is_some()
}

fn bridge_member(kind: u8, domain: u32) -> bool {
    matches!(kind, KIND_ENDPOINT | OTHER_INSTANCE_ENDPOINT) || (kind, domain) == (KIND_SWITCH, 0)
}

#[derive(Debug)]
pub struct PowerMember {
    pub domain: u32,
    pub device: String,
    pub is_source: bool,
}

/// Until a witness crosses its declaring scope, its names are relative to
/// that scope. Above it they are relative to the term holding the sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PowerNames {
    Absolute,
    Scope(TermId),
    Relative,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bridge {
    paths: Vec<String>,
    pub pairs_by_domain: Vec<(u32, u128)>,
    pub power_effect: Option<fabric_analysis::check_summary::PowerEffect>,
    power_names: PowerNames,
}

impl Bridge {
    pub fn label(&self) -> String {
        self.paths.join(" -> ")
    }

    fn label_bytes(&self) -> impl Iterator<Item = u8> + '_ {
        self.paths.iter().enumerate().flat_map(|(index, path)| {
            let separator: &[u8] = if index == 0 { b"" } else { b" -> " };
            separator.iter().copied().chain(path.bytes())
        })
    }

    pub fn pairs(&self) -> u128 {
        self.pairs_by_domain.iter().map(|&(_, pairs)| pairs).sum()
    }

    fn placed(&self, prefix: &str, child: TermId) -> Self {
        let mut placed = self.clone();
        placed.paths = self.paths.iter().map(|path| join(prefix, path)).collect();
        if self.power_names == PowerNames::Relative || self.power_names == PowerNames::Scope(child)
        {
            if let Some(power) = &mut placed.power_effect {
                for device in &mut power.single_fed {
                    *device = join(prefix, device);
                }
            }
            placed.power_names = PowerNames::Relative;
        }
        placed
    }
}

#[derive(Debug, Clone, Default)]
pub struct Cuts {
    pub fabric: u128,
    pub attachment: u128,
    pub losing: u128,
    pub shared_segments: u128,
    pub fabric_sample: Vec<Bridge>,
    pub attachment_sample: Vec<Bridge>,
}

/// Render the folded cable cuts for a scope with known domain vocabularies and
/// no plane contract. Return no proof if the sample cannot cover every required
/// display row after power judgement.
pub fn summarize_bridge_facts(
    facts: &Cuts,
    vocabulary: impl Fn(u32) -> Option<Vocabulary>,
) -> anyhow::Result<Option<cs::BridgeSummary>> {
    let sample = cs::BRIDGE_SAMPLE;
    let power = if facts.losing == 0 {
        None
    } else {
        let mut covered = 0usize;
        let mut covered_sample = Vec::new();
        let mut remaining_sample = Vec::new();
        let mut judged = false;
        for bridge in facts
            .fabric_sample
            .iter()
            .take_while(|bridge| bridge.pairs() > 0)
        {
            if bridge
                .power_effect
                .as_ref()
                .is_some_and(|effect| effect.single_fed.is_empty())
            {
                covered += 1;
                if covered_sample.len() < sample {
                    covered_sample.push(bridge.label());
                }
                continue;
            }
            judged |= bridge.power_effect.is_some();
            if remaining_sample.len() >= sample {
                continue;
            }
            let lost = bridge
                .pairs_by_domain
                .iter()
                .map(|&(domain, pairs)| {
                    let words = vocabulary(domain).with_context(|| {
                        format!("physical cut has no vocabulary for domain {domain}")
                    })?;
                    Ok(cs::LostDomain {
                        conductor: words.conductor,
                        members: words.members,
                        pairs: u64::try_from(pairs)?,
                    })
                })
                .collect::<anyhow::Result<_>>()?;
            remaining_sample.push(cs::LosingBridge {
                label: bridge.label(),
                lost,
                effect: bridge.power_effect.clone(),
                context: cs::BridgeContext::None,
            });
        }
        // Unjudged bridges beyond the power budget also enter the ordered display
        // sample if fewer than the requested number remain after coverage.
        if remaining_sample.len() < sample && facts.losing > facts.fabric_sample.len() as u128 {
            return Ok(None);
        }
        Some(cs::PowerSection {
            covered_total: covered,
            covered_sample,
            remaining_total: usize::try_from(facts.losing)? - covered,
            remaining_sample,
            judged,
        })
    };
    Ok(Some(cs::BridgeSummary::Assessed(cs::BridgeFacts {
        hints: Vec::new(),
        fabric_total: usize::try_from(facts.fabric)?,
        losing_total: usize::try_from(facts.losing)?,
        attachment_total: usize::try_from(facts.attachment)?,
        harmless_total: usize::try_from(facts.fabric - facts.losing)?,
        fabric_sample: facts
            .fabric_sample
            .iter()
            .take(sample)
            .map(|bridge| bridge.label())
            .collect(),
        fabric_sample_lost_pairs: facts
            .fabric_sample
            .iter()
            .take(sample)
            .map(|bridge| u64::try_from(bridge.pairs()))
            .collect::<std::result::Result<_, _>>()?,
        attachment_sample: facts
            .attachment_sample
            .iter()
            .take(sample)
            .map(|bridge| bridge.label())
            .collect(),
        shared_risk_segments: usize::try_from(facts.shared_segments)?,
        degraded_total: 0,
        degraded_sample: Vec::new(),
        degraded_sample_pairs: Vec::new(),
        degraded_contracts: Vec::new(),
        degraded_max_pairs: 0,
        critical_judged: 0,
        unjudged: 0,
        power,
    })))
}

fn bridge_rank(a: &Bridge, b: &Bridge) -> Ordering {
    b.pairs()
        .cmp(&a.pairs())
        .then_with(|| a.label_bytes().cmp(b.label_bytes()))
}

fn by_loss(bridges: &mut Vec<Bridge>, n: usize) {
    bridges.sort_unstable_by(bridge_rank);
    bridges.truncate(n);
}

/// Every rebased witness begins with the cell's spelling and a slash.
/// A strictly worse bound can leave the current result untouched.
/// The general merge still runs when its unstable sort has tied evidence.
fn placed_sample_can_rank(dest: &[Bridge], src: &[Bridge], prefix: &str, limit: usize) -> bool {
    let Some(last) = limit.checked_sub(1).and_then(|i| dest.get(i)) else {
        return true;
    };
    let Some(first) = src.first() else {
        return true;
    };
    let dominated = match first.pairs().cmp(&last.pairs()) {
        Ordering::Less => true,
        Ordering::Greater => false,
        Ordering::Equal => {
            !prefix.is_empty()
                && src.iter().all(|bridge| !bridge.paths.is_empty())
                && prefix.bytes().chain([b'/']).cmp(last.label_bytes()).is_gt()
        }
    };
    !dominated
        || dest
            .windows(2)
            .any(|pair| bridge_rank(&pair[0], &pair[1]).is_eq())
}

fn placed_prefix_could_rank(dest: &[Bridge], src: &[Bridge], bare: &str, limit: usize) -> bool {
    let Some(first) = src.first() else {
        return false;
    };
    let Some(last) = dest.get(limit - 1) else {
        return true;
    };
    match first.pairs().cmp(&last.pairs()) {
        Ordering::Less => false,
        Ordering::Equal if src.iter().all(|bridge| !bridge.paths.is_empty()) => {
            // The bare cell name bounds every complete, possibly compound label.
            bare.bytes().cmp(last.label_bytes()).is_le()
        }
        _ => true,
    }
}

fn bounded_shared_samples(
    names: &RunNames<'_>,
    child: TermId,
    held: &Cuts,
    result: &mut Cuts,
    limit: usize,
) -> Option<()> {
    // Keep an extra row to detect ties on both sides of the sample boundary.
    // Only a unique rank permits discarding the native merge order.
    let keep = limit.checked_add(1)?;
    let mut fabric = result.fabric_sample.clone();
    let mut attachment = result.attachment_sample.clone();
    for cell in names.ordered() {
        BRIDGE_NAME_PROBES.set(bridge_name_probes() + 1);
        let prefix = names.name(cell);
        let fabric_could_rank =
            placed_prefix_could_rank(&fabric, &held.fabric_sample, prefix, keep);
        let attach_could_rank =
            placed_prefix_could_rank(&attachment, &held.attachment_sample, prefix, keep);
        if !fabric_could_rank && !attach_could_rank {
            break;
        }
        for (needed, dest, src) in [
            (fabric_could_rank, &mut fabric, &held.fabric_sample),
            (attach_could_rank, &mut attachment, &held.attachment_sample),
        ] {
            if needed {
                dest.extend(src.iter().map(|bridge| bridge.placed(prefix, child)));
                by_loss(dest, keep);
            }
        }
    }
    for rows in [&mut fabric, &mut attachment] {
        if rows
            .windows(2)
            .any(|pair| bridge_rank(&pair[0], &pair[1]).is_eq())
        {
            return None;
        }
        rows.truncate(limit);
    }
    result.fabric_sample = fabric;
    result.attachment_sample = attachment;
    Some(())
}

fn join(a: &str, b: &str) -> String {
    if a.is_empty() {
        b.to_owned()
    } else {
        format!("{a}/{b}")
    }
}

fn required_pair_losses(
    cut: &Cut,
    scoped: &BTreeMap<u32, TermId>,
    active: &BTreeSet<u32>,
    groups: &Groups,
) -> Vec<(u32, u128)> {
    let mut by_domain = BTreeMap::<u32, (u128, u128)>::new();
    for part in &cut.parts {
        for (&(kind, domain), &members) in &part.counts {
            if kind != KIND_ENDPOINT || (scoped.contains_key(&domain) && !active.contains(&domain))
            {
                continue;
            }
            let (seen, lost) = by_domain.entry(domain).or_default();
            *lost += *seen * members;
            *seen += members;
        }
    }
    let mut losses: BTreeMap<_, _> = by_domain
        .into_iter()
        .filter_map(|(d, (_, lost))| (lost > 0).then_some((d, lost)))
        .collect();
    groups.losses(cut, &mut losses);
    losses.into_iter().filter(|(_, lost)| *lost > 0).collect()
}

struct RouteLabels {
    names: Vec<BTreeMap<u64, Vec<String>>>,
    representatives: Vec<BTreeMap<u64, u64>>,
    shared: Vec<usize>,
}

/// One physical segment per held unit is already the complete GraphIR route identity.
pub(crate) fn direct_route_units_hold(graph: &LocalGraphs) -> bool {
    cable_labels(graph, true).is_some()
}

fn cable_labels(graph: &LocalGraphs, direct_only: bool) -> Option<RouteLabels> {
    let mut names = vec![BTreeMap::new(); graph.terms.len()];
    let mut representatives = vec![BTreeMap::new(); graph.terms.len()];
    let mut segments = vec![BTreeMap::<Vec<u32>, BTreeSet<u64>>::new(); graph.terms.len()];
    for (term, spans) in graph.spans.iter().enumerate() {
        let mut route_keys = BTreeSet::new();
        for span in spans.views() {
            let n = if span.l_step == 0 { 1 } else { span.n };
            let outer = if span.l_outer == 0 { 1 } else { span.outer };
            if n.checked_mul(outer)? > 4096 {
                // The physical witness sample must not enumerate a long affine chain.
                return None;
            }
            for j in 0..outer as i64 {
                for i in 0..n as i64 {
                    route_keys.insert(
                        u64::try_from(span.link + span.l_step * i + span.l_outer * j).ok()?,
                    );
                }
            }
        }
        for run in &graph.terms[term].ranked_edges {
            if run.count() > 4096 {
                return None;
            }
            route_keys.extend(run.unit_keys());
        }
        let mut by_segments = BTreeMap::<Vec<Vec<u32>>, u64>::new();
        let mut selected = graph.unit_segments_for(term, &route_keys);
        for route in route_keys {
            let entries = selected.remove(&route).unwrap_or_default();
            if entries.is_empty() {
                return None;
            }
            let mut paths: Vec<_> = entries.into_iter().map(|entry| entry.cells).collect();
            paths.sort();
            paths.dedup();
            if direct_only && paths.len() != 1 {
                // A named failure unit may group several overlapping routes.
                // GraphIR's bridge report keeps those routes distinct.
                return None;
            }
            // A physical cable identity is the ordered set of its authored
            // segment names, not the distinct logical paths of its lane map.
            let representative = *by_segments.entry(paths.clone()).or_insert(route);
            representatives[term].insert(route, representative);
            let mut names_of_route = Vec::new();
            for path in paths {
                let address = path.iter().map(|&cell| i64::from(cell)).collect::<Vec<_>>();
                names_of_route.push(graph.spell(term, &address));
                segments[term]
                    .entry(path)
                    .or_default()
                    .insert(representative);
            }
            names_of_route.sort();
            names[term].insert(route, names_of_route);
        }
    }
    // Distinct closures using one physical cable need a joint cross-term unit.
    // Refuse when these local graphs cannot state the whole physical cut.
    for (term, paths) in segments.iter().enumerate() {
        for path in paths.keys() {
            let mut below = term;
            for (index, &cell) in path.iter().enumerate() {
                below = *graph.cell_child[below].get(cell as usize)?;
                if segments[below].contains_key(&path[index + 1..]) {
                    return None;
                }
            }
        }
    }
    let shared = segments
        .iter()
        .map(|paths| paths.values().filter(|units| units.len() > 1).count())
        .collect();
    Some(RouteLabels {
        names,
        representatives,
        shared,
    })
}

struct Fold<'a> {
    graph: &'a LocalGraphs,
    terms: Vec<LocalGraph>,
    engine: Engine,
    labels: RouteLabels,
    hubs: Vec<BTreeMap<u32, u64>>,
    scoped: &'a BTreeMap<u32, TermId>,
    demands: Demands,
    memo: BTreeMap<(TermId, Signature, Vec<Counts>, BTreeSet<u32>, Groups), Cuts>,
    cut_bearing: Vec<Option<bool>>,
    sample: usize,
    assess_pairs: bool,
    power_members: &'a [PowerMember],
    power_scope: Option<TermId>,
}

enum ChildCells {
    Shared(Range<u64>),
    Listed(Vec<u64>),
}

impl ChildCells {
    fn copies(&self) -> u128 {
        match self {
            Self::Shared(cells) => u128::from(cells.end - cells.start),
            Self::Listed(cells) => cells.len() as u128,
        }
    }
}

impl Fold<'_> {
    fn label(&self, term: TermId, target: CutTarget) -> Option<Vec<String>> {
        match target {
            CutTarget::Vertex(id) => self.hubs[term]
                .get(&id)
                .and_then(|unit| self.labels.names[term].get(unit))
                .cloned(),
            CutTarget::Edge(id) => {
                if let Some(unit) = self.graph.unit_of(term, id) {
                    return self.labels.names[term].get(&unit).cloned();
                }
                let edge = self.graph.edge_attrs[term]
                    .get(&id)
                    .filter(|edge| edge.relation == Some(Relation::InternalLink))?;
                let identity = edge.link_identity.as_deref()?;
                Some(vec![join(edge.owner.as_deref().unwrap_or(""), identity)])
            }
            CutTarget::Unit(unit) => self.labels.names[term].get(&unit).cloned(),
        }
    }

    fn power_effect(
        &self,
        parts: &[super::connectivity::Part],
        lost: &[(u32, u128)],
    ) -> Option<fabric_analysis::check_summary::PowerEffect> {
        if lost.is_empty() || self.power_members.is_empty() {
            return None;
        }
        let mut sources = BTreeMap::<u32, BTreeSet<usize>>::new();
        let mut part_of = BTreeMap::new();
        for (part, held) in parts.iter().enumerate() {
            for &(kind, id) in held.counts.keys() {
                if kind != POWER_WITNESS {
                    continue;
                }
                let member = &self.power_members[id as usize];
                part_of.insert(id as usize, part);
                if member.is_source {
                    sources.entry(member.domain).or_default().insert(part);
                }
            }
        }
        // Every losing domain must be a power domain and retain at least one
        // declared member that is a source, as in the flat power-word rule.
        if lost.iter().any(|(domain, _)| !sources.contains_key(domain)) {
            return None;
        }
        let sourced_before: BTreeSet<_> = self
            .power_members
            .iter()
            .filter_map(|member| member.is_source.then_some(member.domain))
            .collect();
        let mut by_device = BTreeMap::<&str, (bool, bool)>::new();
        for (id, member) in self.power_members.iter().enumerate() {
            if member.is_source {
                continue;
            }
            let keeps = match part_of.get(&id) {
                Some(part) => sources
                    .get(&member.domain)
                    .is_some_and(|held| held.contains(part)),
                None => sourced_before.contains(&member.domain),
            };
            let found = by_device.entry(&member.device).or_default();
            if keeps {
                found.1 = true;
            } else {
                found.0 = true;
            }
        }
        Some(fabric_analysis::check_summary::PowerEffect {
            single_fed: by_device
                .iter()
                .filter_map(|(&name, &(lost, keeps))| (lost && !keeps).then_some(name.to_owned()))
                .collect(),
            dual_fed: by_device
                .values()
                .filter(|&&(lost, keeps)| lost && keeps)
                .count(),
        })
    }

    // The parent composes every child when checking its own cuts. Descending into a
    // child matters only when its subtree has named units or internal cuts of its own.
    fn cut_bearing(&mut self, term: TermId) -> bool {
        if let Some(held) = self.cut_bearing[term] {
            return held;
        }
        let own = self.labels.shared[term] != 0
            || !self.labels.names[term].is_empty()
            || self.graph.edge_attrs[term]
                .values()
                .any(named_internal_link);
        let held = own
            || (0..self.terms[term].children.len()).any(|placement| {
                let child = self.terms[term].children[placement].term;
                self.cut_bearing(child)
            });
        self.cut_bearing[term] = Some(held);
        held
    }

    fn in_term(
        &mut self,
        term: TermId,
        signature: &Signature,
        outside: &[Counts],
        active: &BTreeSet<u32>,
        outside_groups: &Groups,
    ) -> Cuts {
        if !self.cut_bearing(term) {
            return Cuts::default();
        }
        let key = (
            term,
            signature.clone(),
            outside.to_vec(),
            active.clone(),
            outside_groups.clone(),
        );
        if let Some(cached) = self.memo.get(&key) {
            return cached.clone();
        }
        let mut result = Cuts {
            shared_segments: self.labels.shared[term] as u128,
            ..Cuts::default()
        };
        let local_groups = self.demands.at_term(term, outside_groups);
        let observed = local_groups.vertices();
        let attrs = &self.graph.edge_attrs[term];
        let no_named_cut = if self.labels.names[term].is_empty() {
            attrs.values().any(named_internal_link)
                && self.engine.named_edges_have_inert_leaves(
                    &self.terms,
                    term,
                    |id| attrs.get(&id).is_some_and(named_internal_link),
                    bridge_member,
                )
        } else {
            self.hubs[term].is_empty()
                && self.labels.shared[term] == 0
                && self.engine.owned_edges_have_cycles(&self.terms, term)
        };
        let cuts = if no_named_cut {
            Vec::new()
        } else {
            self.engine
                .cuts_under_observing(&self.terms, term, signature, outside, &observed)
        };
        for cut in cuts {
            let switches = |counts: &Counts| counts.contains_key(&(KIND_SWITCH, 0));
            let Some(label) = self.label(term, cut.target) else {
                continue;
            };
            if cut
                .parts
                .iter()
                .filter(|part| {
                    part.counts
                        .keys()
                        .any(|&(kind, domain)| bridge_member(kind, domain))
                })
                .count()
                < 2
            {
                continue;
            }
            let losses = if self.assess_pairs {
                required_pair_losses(&cut, self.scoped, active, &local_groups)
            } else {
                Vec::new()
            };
            let bridge = Bridge {
                paths: label,
                power_effect: self.power_effect(&cut.parts, &losses),
                power_names: self
                    .power_scope
                    .map_or(PowerNames::Absolute, PowerNames::Scope),
                pairs_by_domain: losses,
            };
            if cut
                .parts
                .iter()
                .filter(|part| switches(&part.counts))
                .count()
                >= 2
            {
                result.fabric += 1;
                if !bridge.pairs_by_domain.is_empty() {
                    result.losing += 1;
                }
                result.fabric_sample.push(bridge);
            } else {
                result.attachment += 1;
                result.attachment_sample.push(bridge);
            }
        }
        by_loss(&mut result.fabric_sample, self.sample);
        by_loss(&mut result.attachment_sample, self.sample);
        let parent: Vec<_> = signature
            .classes
            .iter()
            .zip(outside)
            .filter(|(class, _)| class.wired)
            .map(|(class, counts)| (class.ports.clone(), counts.clone()))
            .collect();
        for pi in 0..self.terms[term].children.len() {
            let child = self.terms[term].children[pi].term;
            if !self.cut_bearing(child) {
                continue;
            }
            for ri in 0..self.terms[term].children[pi].runs.len() {
                let contexts = {
                    let _timing = fabric_model::stage_timing::span("physical_bridge_context");
                    self.engine
                        .run_contexts(&self.terms, term, pi, ri, &parent, &observed)
                };
                let clean = |signature: &mut Signature| {
                    for class in &mut signature.classes {
                        class
                            .has_members
                            .retain(|&(kind, _)| kind != super::connectivity::KIND_LOCAL_VERTEX);
                    }
                };
                match contexts {
                    RunContexts::Shared {
                        cells,
                        mut signature,
                        mut counts,
                    } => {
                        clean(&mut signature);
                        let outside = self.demands.outside_child(
                            &local_groups,
                            child,
                            &self.terms[child].ports,
                            &self.terms[term].children[pi].runs[ri],
                            cells.start,
                            &signature,
                            &mut counts,
                        );
                        self.include_child(
                            term,
                            pi,
                            &signature,
                            counts,
                            active,
                            outside,
                            ChildCells::Shared(cells),
                            &mut result,
                        );
                    }
                    RunContexts::Listed(contexts) => {
                        for mut group in contexts.groups {
                            clean(&mut group.signature);
                            let mut same_counts =
                                BTreeMap::<(Vec<Counts>, Groups), Vec<u64>>::new();
                            for cell in group.cells {
                                let mut counts = contexts.counts[&cell].clone();
                                let outside = self.demands.outside_child(
                                    &local_groups,
                                    child,
                                    &self.terms[child].ports,
                                    &self.terms[term].children[pi].runs[ri],
                                    cell,
                                    &group.signature,
                                    &mut counts,
                                );
                                same_counts.entry((counts, outside)).or_default().push(cell);
                            }
                            for ((counts, outside), cells) in same_counts {
                                self.include_child(
                                    term,
                                    pi,
                                    &group.signature,
                                    counts,
                                    active,
                                    outside,
                                    ChildCells::Listed(cells),
                                    &mut result,
                                );
                            }
                        }
                    }
                }
            }
        }
        self.memo.insert(key, result.clone());
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn include_child(
        &mut self,
        term: TermId,
        placement: usize,
        signature: &Signature,
        mut counts: Vec<Counts>,
        active: &BTreeSet<u32>,
        outside: Groups,
        cells: ChildCells,
        result: &mut Cuts,
    ) {
        let child = self.terms[term].children[placement].term;
        let mut nested = active.clone();
        for (&domain, &owner) in self.scoped {
            if owner != child || self.demands.is_mixed(domain) {
                continue;
            }
            nested.insert(domain);
            for side in &mut counts {
                if let Some(other) = side.remove(&(KIND_ENDPOINT, domain)) {
                    *side.entry((OTHER_INSTANCE_ENDPOINT, 0)).or_default() += other;
                }
            }
        }
        let held = self.in_term(child, signature, &counts, &nested, &outside);
        let copies = cells.copies();
        result.fabric += copies * held.fabric;
        result.attachment += copies * held.attachment;
        result.losing += copies * held.losing;
        result.shared_segments += copies * held.shared_segments;
        if held.fabric_sample.is_empty() && held.attachment_sample.is_empty() {
            return;
        }
        let sample = self.sample;
        let merge = |cell, result: &mut Cuts| {
            BRIDGE_NAME_PROBES.set(bridge_name_probes() + 1);
            let at = self.graph.cell_of(term, placement, cell) as usize;
            let prefix = &self.graph.cell_names[term][at];
            for (dest, src) in [
                (&mut result.fabric_sample, &held.fabric_sample),
                (&mut result.attachment_sample, &held.attachment_sample),
            ] {
                if !placed_sample_can_rank(dest, src, prefix, sample) {
                    continue;
                }
                dest.extend(src.iter().map(|bridge| bridge.placed(prefix, child)));
                by_loss(dest, sample);
            }
        };
        match cells {
            ChildCells::Shared(cells) => {
                if cells.end - cells.start > 1 {
                    let names = RunNames::new(self.graph, term, placement, cells.clone());
                    if bounded_shared_samples(&names, child, &held, result, sample).is_some() {
                        return;
                    }
                }
                cells.for_each(|cell| merge(cell, result));
            }
            ChildCells::Listed(cells) => cells.into_iter().for_each(|cell| merge(cell, result)),
        }
    }
}

pub fn bridge_facts(
    graph: &LocalGraphs,
    sample: usize,
    power_members: &[PowerMember],
) -> Option<Cuts> {
    bridge_facts_in_power_scope(graph, sample, power_members, None)
}

fn local_route_lanes_fit(term: &TermRows) -> bool {
    const LOCAL_LANE_LIMIT: u128 = 4096;
    term.total_chain_lanes()
        .is_some_and(|count| count <= LOCAL_LANE_LIMIT)
}

/// Restore the same physical route identities from individual lanes or from their
/// affine families. Select the representation before modifying any term.
pub fn restore_route_units(
    stored: &crate::model_store::StoredModel,
    rows: &mut [TermRows],
) -> anyhow::Result<bool> {
    if rows.iter().all(local_route_lanes_fit) {
        restore_saved_route_units(&stored.model, rows)
    } else {
        restore_family_route_units(stored, rows)
    }
}

/// Recover the GraphIR route identities from saved local terminal lanes.
/// The packed failure unit can combine routes that share one physical segment.
/// The route walk is confined to its declaring term and repeated placements
/// reuse the same result. Larger local tables keep the existing refusal.
pub fn restore_saved_route_units(
    model: &fabric_model::normalized::Model,
    rows: &mut [TermRows],
) -> anyhow::Result<bool> {
    use super::local_graph::{End, NameRun};
    use crate::build::{
        internal::LocalPin,
        routes::ModelSource,
        wiring::{lane_path_from, Pinned},
        LocalCell,
    };
    use fabric_model::normalized::TermKey;

    if !rows.iter().all(local_route_lanes_fit) {
        return Ok(false);
    }
    let source = ModelSource::new(model, model);
    let pinned = |end: &End| Pinned {
        chain: end.path.iter().copied().map(LocalCell).collect(),
        pin: LocalPin(end.pin),
    };
    for term in rows {
        if !term.has_any_chains() {
            continue;
        }
        let key = TermKey(u32::try_from(term.id)?);
        let mut units = BTreeMap::new();
        let mut names = Vec::new();
        let Some(mut chains) = term.expand_all_chains() else {
            return Ok(false);
        };
        term.clear_all_chains();
        for chain in &mut chains {
            let Some(path) = lane_path_from(&source, key, &pinned(&chain.a))? else {
                return Ok(false);
            };
            if path.end != pinned(&chain.b) {
                return Ok(false);
            }
            let mut segments: Vec<_> = path.cables().cloned().collect();
            segments.sort_unstable();
            segments.dedup();
            if segments.is_empty() {
                return Ok(false);
            }
            let next = units.len() as u64;
            let unit = *units.entry(segments.clone()).or_insert(next);
            if unit == next {
                names.extend(segments.into_iter().map(|path| NameRun {
                    target: unit as i64,
                    n: 1,
                    outer: 1,
                    path: path.into_iter().map(|cell| i64::from(cell.0)).collect(),
                    ..Default::default()
                }));
            }
            chain.link = unit;
        }
        term.chains = chains;
        term.link_name_runs = names;
    }
    Ok(true)
}

/// Reconstruct route units from authored wiring families. Iterate only the axes changing a
/// physical segment path, and keep the lanes sharing that path as a run.
pub fn restore_family_route_units(
    stored: &crate::model_store::StoredModel,
    rows: &mut [TermRows],
) -> anyhow::Result<bool> {
    use super::local_graph::{ChainRun, NameRun, RunEnd};
    use fabric_model::{affine::AffN, normalized::TermKey};

    let mut families = super::derive::ordered_closed_families_of(stored)?;
    for term in rows {
        let Some(held) = term.total_chain_lanes() else {
            return Ok(false);
        };
        let Some(closed) = families.remove(&TermKey(u32::try_from(term.id)?)) else {
            if held != 0 {
                return Ok(false);
            }
            continue;
        };
        if closed.iter().map(|family| family.uses()).sum::<u128>() != held {
            return Ok(false);
        }
        let mut units = BTreeMap::new();
        let mut names = Vec::new();
        let mut runs = Vec::new();
        let native = super::chains::native_families::NativeFamilies::from_declared_cells(
            stored.model.cells_of(TermKey(u32::try_from(term.id)?)),
            &closed,
        );
        for (ordinal, family) in closed.iter().enumerate() {
            let assigned_lane = native.ordered_lane(ordinal)?;
            let cables: Vec<_> = family.hops.iter().filter(|hop| hop.cable).collect();
            if cables.is_empty() {
                return Ok(false);
            }
            let (routed, lanes): (Vec<_>, Vec<_>) = (0..family.dim.len())
                .filter(|&axis| family.dim[axis] > 1)
                .partition(|&axis| {
                    cables
                        .iter()
                        .any(|hop| hop.cell_path.iter().any(|part| part.coef[axis] != 0))
                });
            if lanes.len() > 2 {
                return Ok(false);
            }
            let lane_step =
                |column: &AffN, index| lanes.get(index).map_or(0, |&axis| column.coef[axis]);
            let lane_dim =
                |index| i64::try_from(lanes.get(index).map_or(1, |&axis| family.dim[axis]));
            let end = |point: &[u64], end: &super::chains::ChainEnd| -> anyhow::Result<RunEnd> {
                Ok(RunEnd {
                    path: end
                        .comps
                        .iter()
                        .map(|part| part.at(point))
                        .collect::<Result<_, _>>()?,
                    pstep: end.comps.iter().map(|part| lane_step(part, 0)).collect(),
                    pouter: end.comps.iter().map(|part| lane_step(part, 1)).collect(),
                    pin: end.pin.at(point)?,
                    vstep: lane_step(&end.pin, 0),
                    vouter: lane_step(&end.pin, 1),
                })
            };
            let n = lane_dim(0)?;
            let outer = lane_dim(1)?;
            let mut point = vec![0; family.dim.len()];
            loop {
                let mut segments = cables
                    .iter()
                    .map(|hop| {
                        hop.cell_path
                            .iter()
                            .map(|part| part.at(&point))
                            .collect::<Result<Vec<_>, _>>()
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                segments.sort_unstable();
                segments.dedup();
                let next = i64::try_from(units.len())?;
                let link = *units.entry(segments.clone()).or_insert(next);
                if link == next {
                    names.extend(segments.into_iter().map(|path| NameRun {
                        n: 1,
                        outer: 1,
                        path,
                        target: link,
                        ..Default::default()
                    }));
                }
                runs.push(ChainRun {
                    n,
                    outer,
                    link,
                    lane: assigned_lane.at(&point)?,
                    ln_step: lane_step(&assigned_lane, 0),
                    ln_outer: lane_step(&assigned_lane, 1),
                    a: end(&point, &family.a)?,
                    b: end(&point, &family.b)?,
                    ..Default::default()
                });
                if !routed.iter().copied().any(|axis| {
                    point[axis] += 1;
                    if point[axis] < family.dim[axis] {
                        return true;
                    }
                    point[axis] = 0;
                    false
                }) {
                    break;
                }
            }
        }
        term.clear_all_chains();
        term.chain_runs = runs;
        term.link_name_runs = names;
    }
    Ok(families.is_empty())
}

/// GraphIR cable-unit cuts when each stored unit names just one physical segment.
pub fn direct_bridge_facts(graph: &LocalGraphs, sample: usize) -> Option<Cuts> {
    scoped_bridge_facts(graph, sample, true, &BTreeMap::new())
}

/// Keep singleton endpoints as cut subjects, with no required pairs between them.
pub(crate) fn inferred_singleton_bridge_facts(graph: &LocalGraphs, sample: usize) -> Option<Cuts> {
    let labels = cable_labels(graph, true)?;
    fold_bridges(graph, sample, &[], None, labels, &BTreeMap::new(), false)
}

/// External wiring can join previously separate members inside a placement
/// only when two of its member-bearing components reach the boundary.
pub fn domain_is_internally_connected_at_boundary(
    summary: &super::connectivity::Summary,
    domain: u32,
) -> bool {
    summary
        .classes
        .iter()
        .filter(|class| {
            class
                .counts
                .get(&(KIND_ENDPOINT, domain))
                .is_some_and(|&n| n != 0)
        })
        .nth(1)
        .is_none()
}

fn closed_effective_placements(
    model: &fabric_model::normalized::Model,
    graph: &LocalGraphs,
    rows: &[TermRows],
    class: &crate::build::domains::DomainSummary,
    engine: &mut Engine,
) -> anyhow::Result<bool> {
    use fabric_model::normalized::TermKey;

    fn members(
        row: &TermRows,
        domain: u32,
    ) -> impl Iterator<Item = &super::local_graph::DomainRow> {
        row.domains
            .iter()
            .filter(move |row| row.domain == domain && row.kind == KIND_ENDPOINT)
    }

    let domain = u32::try_from(class.class)?;
    let owner = i64::from(class.term.0);
    let Some(base) = rows.iter().find(|row| row.id == owner) else {
        return Ok(false);
    };
    if members(base, domain).next().is_none() || class.members == 0 {
        return Ok(false);
    }
    let mut copies = 0u128;
    for row in rows {
        if members(row, domain).next().is_none() {
            continue;
        }
        let key = TermKey(u32::try_from(row.id)?);
        if (key != class.term
            && model.terms.get(&key).and_then(|term| term.variant_of) != Some(class.term))
            || !members(row, domain).eq(members(base, domain))
        {
            return Ok(false);
        }
        let count = model.variant_count(key);
        if count == 0 {
            continue;
        }
        let Some(&term) = graph.ids.get(&row.id) else {
            return Ok(false);
        };
        // A separate CableGraph failure unit may join several lanes. An owner
        // with no graph boundary is still isolated after that projection.
        if !graph.terms[term].ports.is_empty() {
            return Ok(false);
        }
        let local = engine.summarize(&graph.terms, term, &[]);
        if local.closed_counts.get(&(KIND_ENDPOINT, domain)) != Some(&class.members)
            || local
                .closed_components
                .get(&(KIND_ENDPOINT, domain, class.members))
                != Some(&1)
        {
            return Ok(false);
        }
        copies = copies
            .checked_add(count)
            .context("domain population overflow")?;
    }
    let Some(expected) = class.members.checked_mul(class.count) else {
        return Ok(false);
    };
    Ok(
        copies == class.count
            && graph.closed_weight_total(KIND_ENDPOINT, domain)? == Some(expected),
    )
}

/// Prove that each repeated declaration has its full membership connected
/// within every effective declaring owner. This applies independently of
/// how many placements an individual wiring variant represents.
pub fn closed_repeated_domain_placements(
    model: &fabric_model::normalized::Model,
    graph: &LocalGraphs,
    rows: &[TermRows],
) -> anyhow::Result<bool> {
    let classes = crate::build::domains::domain_summaries(model, model)?;
    let mut engine = Engine::default();
    for class in classes.iter().filter(|class| class.count > 1) {
        if !closed_effective_placements(model, graph, rows, class, &mut engine)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn uniform_declaring_owner(
    model: &fabric_model::normalized::Model,
    graph: &LocalGraphs,
    rows: &[TermRows],
    class: &crate::build::domains::DomainSummary,
    domain: u32,
) -> Option<TermId> {
    let owner = i64::from(class.term.0);
    if model.placement_counts.get(&class.term) != Some(&class.count)
        || rows.iter().any(|row| {
            row.id != owner
                && row
                    .domains
                    .iter()
                    .any(|weight| weight.domain == domain && weight.kind == KIND_ENDPOINT)
        })
    {
        return None;
    }
    graph.ids.get(&owner).copied()
}

fn local_members(summary: &super::connectivity::Summary, domain: u32) -> u128 {
    let key = (KIND_ENDPOINT, domain);
    summary.closed_counts.get(&key).copied().unwrap_or(0)
        + summary
            .classes
            .iter()
            .filter_map(|boundary| boundary.counts.get(&key))
            .sum::<u128>()
}

/// Prove that a repeated domain's members cannot share a physical component
/// with members of a different instance of that same declaration. Open
/// owners use one probe per copy, composed from their boundary classes.
pub fn separated_repeated_domain_scopes(
    model: &fabric_model::normalized::Model,
    graph: &LocalGraphs,
    rows: &[TermRows],
) -> anyhow::Result<Option<BTreeMap<u32, TermId>>> {
    let classes = crate::build::domains::domain_summaries(model, model)?;
    let mut scopes = BTreeMap::new();
    let mut engine = Engine::default();
    for class in classes.iter().filter(|class| class.count > 1) {
        if closed_effective_placements(model, graph, rows, class, &mut engine)? {
            continue;
        }
        let domain = u32::try_from(class.class)?;
        let Some(owner) = uniform_declaring_owner(model, graph, rows, class, domain) else {
            return Ok(None);
        };
        let summary = engine.summarize(&graph.terms, owner, &[]);
        if class.members == 0
            || local_members(&summary, domain) != class.members
            || !super::connectivity::domain_placements_are_disjoint(
                &graph.terms,
                graph.root,
                owner,
                &summary,
                domain,
                class.count,
            )
        {
            return Ok(None);
        }
        // CableGraph can join multiple lanes into a cable failure unit.
        // Keep the declaring scope for its cut fold even when the actual
        // physical components are disjoint.
        scopes.insert(domain, owner);
    }
    Ok(Some(scopes))
}

/// A repeated declaration can be counted per placement when its rows are
/// owned by the declaring term and every occurrence has its complete weight.
pub fn bridge_domain_scopes(
    model: &fabric_model::normalized::Model,
    graph: &LocalGraphs,
    rows: &[TermRows],
) -> anyhow::Result<Option<BTreeMap<u32, usize>>> {
    let classes = crate::build::domains::domain_summaries(model, model)?;
    let mut scopes = BTreeMap::new();
    let mut engine = Engine::default();
    for class in classes.iter().filter(|class| class.count != 1) {
        let domain = u32::try_from(class.class)?;
        let Some(term) = uniform_declaring_owner(model, graph, rows, class, domain) else {
            if closed_effective_placements(model, graph, rows, class, &mut engine)? {
                // Neither the real graph nor the route-unit cut see members
                // of another owner, so component-local pairs already suffice.
                continue;
            }
            return Ok(None);
        };
        let summary = engine.summarize(&graph.terms, term, &[]);
        if local_members(&summary, domain) != class.members {
            return Ok(None);
        }
        if domain_is_internally_connected_at_boundary(&summary, domain)
            || !super::connectivity::domain_placements_are_disjoint(
                &graph.terms,
                graph.root,
                term,
                &summary,
                domain,
                class.count,
            )
        {
            scopes.insert(domain, term);
        }
    }
    Ok(Some(scopes))
}

/// Count each declaring placement's required pairs across a physical cut.
pub fn scoped_bridge_facts(
    graph: &LocalGraphs,
    sample: usize,
    direct_only: bool,
    scoped: &BTreeMap<u32, TermId>,
) -> Option<Cuts> {
    let labels = cable_labels(graph, direct_only)?;
    fold_bridges(graph, sample, &[], None, labels, scoped, true)
}

/// A complete set of endpoint attachments needs no judgement of a fabric
/// bridge against a plane contract. Include named logical links in the cut
/// graph, and count pairs within each declaring placement. Keep the normal
/// contract and power proofs for anything beyond attachments.
pub(crate) fn logical_attachment_bridges(
    model: &fabric_model::normalized::Model,
    rows: &[TermRows],
) -> anyhow::Result<Option<cs::BridgeSummary>> {
    if model
        .present
        .contains(&fabric_model::normalized::Table::PowerParts)
    {
        return Ok(None);
    }
    let graph = LocalGraphs::from_rows(rows, i64::from(model.root.0))?;
    if !super::local_graph::separated_nvlink(model, &graph)? {
        return Ok(None);
    }
    let Some(scopes) = bridge_domain_scopes(model, &graph, rows)? else {
        return Ok(None);
    };
    let Some(cuts) = scoped_bridge_facts(&graph, cs::BRIDGE_SAMPLE, false, &scopes) else {
        return Ok(None);
    };
    if cuts.fabric != 0
        || cuts.attachment_sample.len() as u128 != cuts.attachment.min(cs::BRIDGE_SAMPLE as u128)
    {
        return Ok(None);
    }
    summarize_bridge_facts(&cuts, |_| None)
}

/// Place one cut proof at all copies of a closed owner. The prefix only
/// changes names: counts and losses belong to the exact local component.
pub(crate) fn merge_closed_island_cuts(
    result: &mut Cuts,
    local: &Cuts,
    copies: u128,
    prefixes: impl IntoIterator<Item = String>,
    sample: usize,
) {
    result.fabric += copies * local.fabric;
    result.attachment += copies * local.attachment;
    result.losing += copies * local.losing;
    result.shared_segments += copies * local.shared_segments;
    for prefix in prefixes {
        for (dest, src) in [
            (&mut result.fabric_sample, &local.fabric_sample),
            (&mut result.attachment_sample, &local.attachment_sample),
        ] {
            if placed_sample_can_rank(dest, src, &prefix, sample) {
                dest.extend(src.iter().map(|bridge| bridge.placed(&prefix, 0)));
                by_loss(dest, sample);
            }
        }
    }
}

/// Infer the global domain when the stored incidences prove that every
/// uncabled compute NIC is isolated. Such NICs cannot change a cable cut's
/// membership or loss, whether marked globally or as individual singletons.
pub fn inferred_direct_bridge_facts(
    rows: Vec<TermRows>,
    root: i64,
    sample: usize,
) -> anyhow::Result<Option<Cuts>> {
    Ok(inferred_direct_bridge_analysis(rows, root, sample)?.map(|(_, cuts)| cuts))
}

/// Retain the local graph behind the inferred bridge analysis for other requested cuts.
pub fn inferred_direct_bridge_analysis(
    rows: Vec<TermRows>,
    root: i64,
    sample: usize,
) -> anyhow::Result<Option<(LocalGraphs, Cuts)>> {
    inferred_bridge_analysis(rows, root, sample, true)
}

/// Replay GraphIR route units for a saved fabric with inferred global NIC membership.
pub fn inferred_routed_bridge_analysis(
    stored: &crate::model_store::StoredModel,
    mut rows: Vec<TermRows>,
    sample: usize,
) -> anyhow::Result<Option<(LocalGraphs, Cuts)>> {
    if !restore_family_route_units(stored, &mut rows)? {
        return Ok(None);
    }
    inferred_bridge_analysis(rows, i64::from(stored.model.root.0), sample, false)
}

fn inferred_bridge_analysis(
    mut rows: Vec<TermRows>,
    root: i64,
    sample: usize,
    direct_only: bool,
) -> anyhow::Result<Option<(LocalGraphs, Cuts)>> {
    super::network::mark_inferred_nics(&mut rows);
    let graph = LocalGraphs::from_owned_rows(rows, root)?;
    let Some(labels) = cable_labels(&graph, direct_only) else {
        return Ok(None);
    };
    if !inferred_nics_are_isolated(&graph) {
        return Ok(None);
    }
    let cuts = fold_bridges(&graph, sample, &[], None, labels, &BTreeMap::new(), true);
    Ok(cuts.map(|cuts| (graph, cuts)))
}

/// Every NIC with no attached cable must be isolated except for terminal aliases.
pub(crate) fn inferred_nics_are_isolated(graph: &LocalGraphs) -> bool {
    !graph.inferred_nic_incidence().unattached_with_other_edges
}

#[cfg(test)]
mod tests {
    use super::{inferred_direct_bridge_facts, TermRows};
    use crate::term_graph::local_graph::{VClass, VertexRow};

    #[test]
    fn shared_bridge_samples_skip_dominated_placements_in_native_order() {
        use super::{bridge_name_probes, fold_bridges, LocalGraphs, RouteLabels, KIND_ENDPOINT};
        use crate::term_graph::local_graph::{ChainRow, End};
        use std::collections::BTreeMap;

        let mut names: Vec<_> = ["rack", "rack-aux", "rack[2]", "rack[10]"]
            .into_iter()
            .map(str::to_owned)
            .chain((0..128).map(|index| format!("spare[{index}]")))
            .collect();
        // A native-order scan with a moving cutoff would see a new best
        // competing name at every step in this order.
        names.sort_unstable_by(|a, b| b.cmp(a));
        let mut graph = LocalGraphs::from_owned_rows(
            vec![
                TermRows {
                    id: 0,
                    cells: vec![1; names.len()],
                    cell_names: names.clone(),
                    ..Default::default()
                },
                TermRows {
                    id: 1,
                    vertices: (0..3)
                        .map(|idx| VertexRow {
                            idx,
                            pin: Some(idx),
                            ..Default::default()
                        })
                        .collect(),
                    chains: vec![
                        ChainRow {
                            link: 0,
                            a: End {
                                pin: 0,
                                ..Default::default()
                            },
                            b: End {
                                pin: 1,
                                ..Default::default()
                            },
                            ..Default::default()
                        },
                        ChainRow {
                            link: 1,
                            a: End {
                                pin: 1,
                                ..Default::default()
                            },
                            b: End {
                                pin: 2,
                                ..Default::default()
                            },
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                },
            ],
            0,
        )
        .unwrap();
        let child = graph.ids[&1];
        graph.terms[child].weights.extend([
            (0, KIND_ENDPOINT, 7, 1),
            (1, KIND_ENDPOINT, 7, 2),
            (2, KIND_ENDPOINT, 7, 3),
        ]);
        let mut labels = RouteLabels {
            names: vec![BTreeMap::new(); 2],
            representatives: vec![BTreeMap::new(); 2],
            shared: vec![0; 2],
        };
        labels.names[child] = BTreeMap::from([
            (0, vec!["cable".into()]),
            (1, vec!["path".into(), "handover".into()]),
        ]);
        labels.representatives[child] = BTreeMap::from([(0, 0), (1, 1)]);
        // Two independent cuts in each three-vertex line, splitting 1/(2+3)
        // and (1+2)/3 endpoints. Every placement of a child is disjoint.
        let mut expected: Vec<_> = names
            .iter()
            .flat_map(|name| {
                [
                    (std::cmp::Reverse(5u128), format!("{name}/cable")),
                    (
                        std::cmp::Reverse(9u128),
                        format!("{name}/path -> {name}/handover"),
                    ),
                ]
            })
            .collect();
        expected.sort();
        assert_eq!(expected[0].1, "rack-aux/path -> rack-aux/handover");
        let before = bridge_name_probes();
        let indexed = super::super::analyze::run_names::indexed_local_name_rows();
        let actual = fold_bridges(&graph, 3, &[], None, labels, &BTreeMap::new(), true).unwrap();
        let probes = bridge_name_probes() - before;
        let setups = super::super::analyze::run_names::indexed_local_name_rows() - indexed;
        assert_eq!(
            (actual.fabric, actual.attachment),
            (0, expected.len() as u128)
        );
        assert_eq!(
            actual
                .attachment_sample
                .iter()
                .map(|row| (std::cmp::Reverse(row.pairs()), row.label()))
                .collect::<Vec<_>>(),
            expected[..3]
        );
        assert!(
            probes <= 6,
            "retaining three witnesses inspected {probes} placed bridge names"
        );
        assert_eq!(setups, 132);
        eprintln!("SHARED_BRIDGES limit=3 own_index_rows={setups} placed_candidates={probes}");
    }

    #[test]
    fn bounded_placed_bridge_samples_keep_exact_names_losses_and_ties() {
        use super::{by_loss, placed_sample_can_rank, Bridge, PowerNames};
        use std::cmp::Reverse;

        let bridge = |paths: &[&str], domain, pairs| Bridge {
            paths: paths.iter().map(|name| (*name).to_owned()).collect(),
            pairs_by_domain: vec![(domain, pairs)],
            power_effect: None,
            power_names: PowerNames::Absolute,
        };
        let compare = |src: &[Bridge], prefixes: &[&str], size: usize, expected_allocations| {
            let mut prior = Vec::new();
            let mut bounded = Vec::new();
            let mut allocations = 0;
            for prefix in prefixes {
                prior.extend(src.iter().map(|witness| witness.placed(prefix, 0)));
                prior.sort_unstable_by_key(|witness| (Reverse(witness.pairs()), witness.label()));
                prior.truncate(size);
                if placed_sample_can_rank(&bounded, src, prefix, size) {
                    allocations += src.len();
                    bounded.extend(src.iter().map(|witness| witness.placed(prefix, 0)));
                    by_loss(&mut bounded, size);
                }
                assert_eq!(bounded, prior, "{prefix}");
            }
            assert_eq!(allocations, expected_allocations);
        };

        let hall: Vec<_> = (0..10)
            .map(|i| bridge(&[&format!("trunks/cable[{i}]"), "downlinks/cable"], 1, 1407))
            .collect();
        let row_names: Vec<_> = (0..8).map(|i| format!("rows[{i}]/row")).collect();
        let prefixes: Vec<_> = row_names.iter().map(String::as_str).collect();
        compare(&hall, &prefixes, 10, 10);

        // The slash after a shorter prefix participates in the printed rank.
        // Reverse the source order as well so no monotonic name assumption
        // can stand in for a complete lower bound.
        let label = bridge(&["path", "other"], 1, 3);
        compare(&[label.clone()], &["a-", "a", "a/sub"], 1, 1);
        compare(&[label.clone()], &["z", "a-", "a"], 1, 2);
        let strongest = bridge(&["path", "other"], 3, 7);
        assert!(placed_sample_can_rank(
            &[label.placed("a", 0)],
            &[strongest],
            "z",
            1
        ));

        // Distinct path boundaries and domain evidence can print one rank.
        // The existing tied sort still sees all original input rows.
        let ties = vec![bridge(&["a -> b"], 4, 2), bridge(&["a", "b"], 5, 2)];
        let dominated = bridge(&["z"], 7, 1);
        assert!(placed_sample_can_rank(&ties, &[dominated], "z", 2));
        assert!(placed_sample_can_rank(&ties, &[], "z", 2));

        // Both compound path spellings print the same full rank after rebasing
        // below `rack`. They carry different domain evidence.
        let mut held = super::Cuts {
            fabric_sample: vec![bridge(&["a -> rack/b"], 4, 2), bridge(&["a", "b"], 5, 2)],
            ..Default::default()
        };
        by_loss(&mut held.fabric_sample, 2);
        let g = super::LocalGraphs::from_owned_rows(
            vec![
                TermRows {
                    id: 0,
                    cells: vec![1, 1],
                    cell_names: vec!["rack".into(), "z".into()],
                    ..Default::default()
                },
                TermRows {
                    id: 1,
                    ..Default::default()
                },
            ],
            0,
        )
        .unwrap();
        let names = super::RunNames::new(&g, g.root, 0, 0..2);
        let mut actual = super::Cuts::default();
        assert!(super::bounded_shared_samples(&names, g.ids[&1], &held, &mut actual, 1).is_none());
        assert!(actual.fabric_sample.is_empty());
    }

    #[test]
    fn named_cable_cuts_through_interleaved_child_boundaries_keep_the_witness() {
        use super::{
            route_hubs, Demands, Engine, Fold, Groups, LocalGraph, LocalGraphs, RouteLabels,
            Signature, KIND_ENDPOINT, KIND_SWITCH,
        };
        use crate::term_graph::{
            connectivity::{Placement, Wire, WireRun},
            local_graph::{ChainRow, End},
        };
        use std::collections::{BTreeMap, BTreeSet};

        for mode in ["redundant", "missing", "joint"] {
            let chains: Vec<_> = (0..4)
                .flat_map(|cell| [(2 * cell, 2 * cell + 1), (9 + 2 * cell, 8 + 2 * cell)])
                .enumerate()
                .filter(|&(edge, _)| mode != "missing" || edge != 1)
                .map(|(edge, (a, b))| ChainRow {
                    link: if mode == "joint" && edge == 1 {
                        0
                    } else {
                        edge as u64
                    },
                    lane: u32::from(mode == "joint" && edge == 1),
                    a: End {
                        pin: a,
                        ..Default::default()
                    },
                    b: End {
                        pin: b,
                        ..Default::default()
                    },
                    ..Default::default()
                })
                .collect();
            let names: BTreeMap<_, _> = chains
                .iter()
                .map(|edge| (edge.link, vec![format!("hall/cable[{}]", edge.link)]))
                .collect();
            let representatives = names.keys().map(|&key| (key, key)).collect();
            let mut graph = LocalGraphs::from_rows(
                &[TermRows {
                    vertices: (0..16)
                        .map(|pin| VertexRow {
                            idx: pin,
                            pin: Some(pin),
                            ..Default::default()
                        })
                        .collect(),
                    chains,
                    ..Default::default()
                }],
                0,
            )
            .unwrap();
            // In each child, the real local paths join columns 0/3 and 1/2.
            // The parent maps those pairs across two disjoint physical bands.
            graph.terms[0].children = vec![Placement {
                term: 1,
                cells: 4,
                runs: vec![WireRun {
                    start: 0,
                    len: 4,
                    wires: [0, 1, 8, 9]
                        .map(|base| Some(Wire { base, step: 2 }))
                        .to_vec(),
                }],
            }];
            graph.terms.push(LocalGraph {
                vertices: 4,
                ports: vec![2, 3, 1, 0],
                edges: vec![(0, 2, 0), (1, 3, 1)],
                weights: vec![
                    (0, KIND_ENDPOINT, 9, 1),
                    (1, KIND_ENDPOINT, 9, 1),
                    (1, KIND_SWITCH, 0, 1),
                ],
                ..Default::default()
            });
            graph.edge_attrs.push(BTreeMap::new());
            let mut terms = graph.terms.clone();
            let hubs = route_hubs::connect(&mut terms[0], &representatives).unwrap();
            let mut fold = Fold {
                graph: &graph,
                demands: Demands::new(&terms, 0, BTreeMap::new()),
                terms,
                engine: Engine::default(),
                labels: RouteLabels {
                    names: vec![names, BTreeMap::new()],
                    representatives: vec![representatives, BTreeMap::new()],
                    shared: vec![0; 2],
                },
                hubs: vec![hubs, BTreeMap::new()],
                scoped: &BTreeMap::new(),
                memo: BTreeMap::new(),
                cut_bearing: vec![None; 2],
                sample: 4,
                assess_pairs: true,
                power_members: &[],
                power_scope: None,
            };
            let actual = fold.in_term(
                0,
                &Signature {
                    classes: Vec::new(),
                },
                &[],
                &BTreeSet::new(),
                &Groups::default(),
            );
            // Only the first pair has become singly wired, either by
            // removing its backup edge or by assigning both edges one unit.
            let expected = if mode == "redundant" {
                vec![]
            } else {
                vec![("hall/cable[0]".to_owned(), 1)]
            };
            assert_eq!(actual.fabric, 0, "{mode}");
            assert_eq!(actual.attachment, expected.len() as u128, "{mode}");
            assert_eq!(
                actual
                    .attachment_sample
                    .iter()
                    .map(|b| (b.label(), b.pairs()))
                    .collect::<Vec<_>>(),
                expected,
                "{mode}"
            );
            assert_eq!(
                fold.engine.walked,
                if mode == "redundant" { 0 } else { 4 },
                "{mode}"
            );
        }
    }

    #[test]
    fn named_internal_bridges_keep_real_members_and_crossing_attachments() {
        use super::{
            Counts, Demands, Engine, Fold, Groups, LocalGraph, LocalGraphs, Relation, RouteLabels,
            Signature, KIND_ENDPOINT, KIND_SWITCH,
        };
        use crate::term_graph::{
            connectivity::{OutsideClass, Placement, Wire, WireRun},
            local_graph::EdgeAttrs,
        };
        use std::collections::{BTreeMap, BTreeSet};

        let placed = |term, len, wires: &[(i64, i64)]| Placement {
            term,
            cells: len,
            runs: vec![WireRun {
                start: 0,
                len,
                wires: wires
                    .iter()
                    .map(|&(base, step)| Some(Wire { base, step }))
                    .collect(),
            }],
        };
        for mode in ["none", "weighted", "overlap", "exported", "own"] {
            let overlapping = mode == "overlap";
            let exported = mode == "exported";
            let mut children = vec![placed(1, 4, &[(0, 1)]), placed(2, 4, &[(4, 2), (5, 2)])];
            if overlapping {
                children.push(placed(3, 1, &[(0, 0)]));
            }
            let terms = vec![
                LocalGraph {
                    vertices: 12,
                    edges: (0..4).map(|i| (i, 4 + 2 * i, i)).collect(),
                    weights: if mode == "own" {
                        vec![(0, KIND_ENDPOINT, 9, 1)]
                    } else {
                        Vec::new()
                    },
                    ports: if exported { vec![0] } else { Vec::new() },
                    children,
                    ..Default::default()
                },
                LocalGraph {
                    vertices: 1,
                    ports: vec![0],
                    weights: if mode == "weighted" {
                        vec![(0, KIND_ENDPOINT, 9, 1)]
                    } else {
                        Vec::new()
                    },
                    ..Default::default()
                },
                LocalGraph {
                    vertices: 2,
                    ports: vec![0, 1],
                    edges: vec![(0, 1, 0)],
                    weights: vec![(0, KIND_SWITCH, 0, 1)],
                    ..Default::default()
                },
                LocalGraph {
                    vertices: 1,
                    ports: vec![0],
                    weights: vec![(0, KIND_ENDPOINT, 9, 1)],
                    ..Default::default()
                },
            ];
            let mut graph = LocalGraphs::default();
            graph.terms = terms.clone();
            graph.spans = vec![Default::default(); terms.len()];
            graph.edge_attrs = vec![BTreeMap::new(); terms.len()];
            graph.edge_attrs[0] = (0..4)
                .map(|id| {
                    (
                        id,
                        EdgeAttrs {
                            relation: Some(Relation::InternalLink),
                            link_identity: Some(format!("tray/nvlink[{id}]")),
                            ..Default::default()
                        },
                    )
                })
                .collect();
            let scoped = BTreeMap::new();
            let mut fold = Fold {
                graph: &graph,
                demands: Demands::new(&terms, 0, BTreeMap::new()),
                terms,
                engine: Engine::default(),
                labels: RouteLabels {
                    names: vec![BTreeMap::new(); 4],
                    representatives: vec![BTreeMap::new(); 4],
                    shared: vec![0; 4],
                },
                hubs: vec![BTreeMap::new(); 4],
                scoped: &scoped,
                memo: BTreeMap::new(),
                cut_bearing: vec![None; 4],
                sample: 4,
                assess_pairs: true,
                power_members: &[],
                power_scope: None,
            };
            let classes = if exported {
                vec![OutsideClass {
                    ports: vec![0],
                    wired: true,
                    has_members: vec![(KIND_ENDPOINT, 9)],
                }]
            } else {
                Vec::new()
            };
            let outside = if exported {
                vec![Counts::from([((KIND_ENDPOINT, 9), 1)])]
            } else {
                Vec::new()
            };
            let actual = fold.in_term(
                0,
                &Signature { classes },
                &outside,
                &BTreeSet::new(),
                &Groups::default(),
            );
            // Removing one edge between the two private child components
            // leaves a switch on its right and only the explicitly supplied
            // physical endpoint, if any, on its left.
            let expected: Vec<_> = (0..4)
                .filter(|&cell| mode == "weighted" || (mode != "none" && cell == 0))
                .map(|id| format!("tray/nvlink[{id}]"))
                .collect();
            assert_eq!(actual.fabric, 0, "{mode}");
            assert_eq!(actual.attachment, expected.len() as u128, "{mode}");
            assert_eq!(
                actual
                    .attachment_sample
                    .iter()
                    .map(|bridge| bridge.label())
                    .collect::<Vec<_>>(),
                expected,
                "{mode}"
            );
            assert!(actual
                .attachment_sample
                .iter()
                .all(|bridge| bridge.pairs() == 0));
            assert_eq!(
                fold.engine.walked,
                if mode == "none" { 0 } else { 4 },
                "{mode}"
            );
        }
    }

    #[test]
    fn inferred_bridge_scope_checks_non_cable_nic_incidence() {
        let mut rows = TermRows {
            id: 1,
            vertices: vec![
                VertexRow {
                    pin: Some(0),
                    class: VClass::Endpoint,
                    ..Default::default()
                },
                VertexRow {
                    idx: 1,
                    pin: Some(1),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert!(inferred_direct_bridge_facts(vec![rows.clone()], 1, 10)
            .unwrap()
            .is_some());
        rows.forwarding.push((0, 1));
        assert!(inferred_direct_bridge_facts(vec![rows], 1, 10)
            .unwrap()
            .is_none());
    }
}

pub(crate) fn bridge_facts_in_power_scope(
    graph: &LocalGraphs,
    sample: usize,
    power_members: &[PowerMember],
    power_scope: Option<TermId>,
) -> Option<Cuts> {
    let labels = cable_labels(graph, false)?;
    fold_bridges(
        graph,
        sample,
        power_members,
        power_scope,
        labels,
        &BTreeMap::new(),
        true,
    )
}

fn fold_bridges(
    graph: &LocalGraphs,
    sample: usize,
    power_members: &[PowerMember],
    power_scope: Option<TermId>,
    labels: RouteLabels,
    scoped: &BTreeMap<u32, TermId>,
    assess_pairs: bool,
) -> Option<Cuts> {
    fabric_model::stage_timing::mark("physical_bridge_names");
    let mut terms = graph.terms.clone();
    let mut hubs = Vec::with_capacity(terms.len());
    for (row, aliases) in terms.iter_mut().zip(&labels.representatives) {
        hubs.push(route_hubs::connect(row, aliases)?);
    }
    let mut engine = Engine::default();
    let mut mixed = BTreeMap::new();
    for (&domain, &owner) in scoped {
        if terms.get(owner)?.ports.len() > 1
            && !domain_is_internally_connected_at_boundary(
                &engine.summarize(&terms, owner, &[]),
                domain,
            )
        {
            mixed.insert(domain, owner);
        }
    }
    let demands = Demands::new(&terms, graph.root, mixed);
    for (t, row) in terms.iter_mut().enumerate() {
        for (vertex, info) in graph.info[t].iter().enumerate() {
            // A switch's AC inlet has the same hierarchy owner as its data
            // ports, even though it does not join their crossbar.
            if info.tier.is_some() || info.node == PortNode::NvSwitchPort {
                row.weights.push((vertex as u32, KIND_SWITCH, 0, 1));
            }
        }
    }
    let result = Fold {
        graph,
        terms,
        labels,
        hubs,
        scoped,
        demands,
        engine: Engine::default(),
        memo: BTreeMap::new(),
        cut_bearing: vec![None; graph.terms.len()],
        sample,
        assess_pairs,
        power_members,
        power_scope,
    }
    .in_term(
        graph.root,
        &Signature {
            classes: Vec::new(),
        },
        &[],
        &BTreeSet::new(),
        &Groups::default(),
    );
    fabric_model::stage_timing::mark("physical_bridge_cuts");
    if result.fabric_sample.iter().any(|bridge| {
        bridge.power_effect.is_some() && matches!(bridge.power_names, PowerNames::Scope(_))
    }) {
        return None;
    }
    Some(result)
}
