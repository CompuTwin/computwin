//! The domains the skeleton and the bounds read, one representative island per class
//! (RT-ARCH-1043).
//!
//! `Domains` holds a class for every declaration at the placements of one context: a hundred
//! thousand pods that each declare a domain are one class with a count. A class is read
//! once per island, proved structurally: a term that lets no lane out (`HopRuns.exposed` is empty for every net class) is
//! an island, and each placement of it is alike below it. A class whose declaring term is an
//! island is represented by its first instance; a class whose lanes leave the declaring term but
//! not an ancestor term (pods that share a leaf of their mid) is represented by the instances of
//! one placement of that ancestor, each standing for the placements of the ancestor (the weight
//! of its entries). A class no placement of which sits in an island (its instances share anchors
//! with the rest of the design) keeps all its instances, listed and counted by the placement counter.
use super::constraints::Whole;
use super::domains::{ClaimSet, ClassBody, DomainSet, Domains};
use super::hop_runs::HopRuns;
use super::internal::DomainGroup;
use super::placement_runs::{CellRun, Hop};
use super::{BuildCx, Fact};
use anyhow::Result;
use std::sync::Arc;

mod shared_anchor;

/// `RepClaims`: the placed representatives of the domains each class can prove alike.
pub struct RepClaims;

/// Whether a term is an island: no lane leaves it, so each of its placements is alike below it.
pub(super) fn island(cx: &BuildCx<'_>, term: crate::build::TermKey) -> Result<bool> {
    let runs = cx.get::<HopRuns>(term)?;
    Ok(runs.unsupported.is_none() && runs.exposed.iter().all(Vec::is_empty))
}

/// A declared module with exposed ports also forms a closed latency component
/// when every instantiating cell leaves those ports disconnected. Restrict this
/// additional sharing to local inputs, so an outer selector or logical link
/// cannot distinguish two placements of the same declaration.
pub(super) fn closed_latency_owner(cx: &BuildCx<'_>, term: super::TermKey) -> Result<bool> {
    if island(cx, term)? {
        return Ok(true);
    }
    use fabric_verilog::constraints::{ConstraintProperty as P, ObjectKind};
    let Some(scoped) = cx.scoped() else {
        return Ok(false);
    };
    if !scoped.root.obligations.is_empty()
        || !scoped.scoped.iter().any(|c| {
            c.term == term.0
                && matches!(
                    c.obligation.property,
                    P::MaxLatencyPs | P::MaxLatencyPathSpreadPs | P::MaxLatencyPairSpreadPs
                )
        })
        || scoped
            .scoped
            .iter()
            .any(|c| c.obligation.kind != ObjectKind::Domain && c.term != term.0)
    {
        return Ok(false);
    }
    let parents = cx.get::<super::scoped::ScopedParents>(Whole)?;
    for (parent, cells) in &parents[term.0 as usize] {
        let nets = &cx.design().nets.types[cx.ids().name(*parent)];
        if cells.iter().any(|cell| {
            let binding = &nets.cells[cell.index()];
            binding.error.is_some() || !binding.attach.is_empty()
        }) {
            return Ok(false);
        }
    }
    for owner in cx.ids().keys() {
        if !cx
            .get::<super::internal::LogicalLinks>(cx.internal_class(owner))?
            .is_empty()
        {
            return Ok(false);
        }
    }
    Ok(true)
}

fn outside_root(cx: &BuildCx<'_>, domains: &DomainSet, index: usize) -> Option<Hop> {
    let class = &domains.classes[index];
    let (ClassBody::Decl(decl), Some(first)) = (&class.body, class.context.first()) else {
        return None;
    };
    (domains.decls[*decl].scope.is_none() && first.parent == cx.ids().root() && first.run.len() > 1)
        .then_some(*first)
}

/// The complete passive-mode proof installs any chosen operating types
/// before comparing physical routes. Rack units only change placement
/// evidence, while unresolved port or placement choices can change contacts.
fn outside_controls_hold(
    cx: &BuildCx<'_>,
    allow_placement_metadata: bool,
    installed_root_modes: bool,
) -> bool {
    use fabric_verilog::constraints::ConstraintProperty as P;
    let placement_metadata = |property| matches!(property, P::RackU | P::ReferenceDesignator);
    !cx.has_selected_pools()
        && cx.placement_choices().is_empty()
        && cx.scoped().is_none_or(|constraints| {
            (constraints.root.obligations.is_empty()
                || cx.proved_scoped_passive_modes
                || installed_root_modes
                || (allow_placement_metadata
                    && constraints
                        .root
                        .obligations
                        .iter()
                        .all(|clause| placement_metadata(clause.property))))
                && constraints.scoped.iter().all(|clause| {
                    matches!(
                        clause.obligation.property,
                        P::RackU
                            | P::ReachabilityTerminals
                            | P::ProveCableFailures
                            | P::MaxHopCount
                            | P::MaxLatencyPs
                            | P::MaxLatencyPathSpreadPs
                            | P::MaxLatencyPairSpreadPs
                    ) || (installed_root_modes
                        && clause.obligation.kind == fabric_verilog::constraints::ObjectKind::Net
                        && super::passive_requirements::hard_requirement(
                            clause.obligation.property,
                        ))
                })
        })
}

/// The exact child coordinates of physically separated groups of an ordinary
/// portless root. Block figures and tier rank must be placement-invariant.
#[derive(Clone, Default)]
pub(super) struct OutsideGroups {
    physical_components: bool,
    eligible: bool,
    direct_roles: bool,
    banks: std::collections::BTreeMap<Vec<Hop>, Vec<ClosedRange>>,
}

#[derive(Clone)]
struct ClosedRange {
    runs: Vec<Hop>,
    count: u128,
    stride: u128,
    representative_start: u128,
    group: Arc<DomainGroup>,
}

impl Fact for OutsideGroups {
    type Key = Whole;
    type Value = Self;
    const NAME: &'static str = "OutsideDomainGroups";

    fn compute(cx: &BuildCx<'_>, _: Whole) -> Result<Self> {
        use super::flat_order::FlatVertexKey;
        use fabric_verilog::constraints::ConstraintProperty as P;

        let domains = cx.get::<Domains>(Whole)?;
        let mut owners = Vec::with_capacity(domains.classes.len());
        for index in 0..domains.classes.len() {
            let Some(first) = outside_root(cx, &domains, index) else {
                return Ok(Self::default());
            };
            // Historical multi-class archives could only fold local islands.
            // Their existing weights must not opt unrelated exterior banks into folding.
            if domains.classes.len() > 1 && taken(cx, &domains, index)?.is_some() {
                return Ok(Self::default());
            }
            owners.push(first.run);
        }
        if owners.is_empty() || !outside_controls_hold(cx, false, false) {
            return Ok(Self::default());
        }
        let order = cx.get::<FlatVertexKey>(Whole)?;
        for term in cx.ids().keys() {
            if order.device(term).is_some_and(|device| {
                device.tier.is_none()
                    || device.composite
                    || device.nvswitch
                    || device.nvlink_ports != 0
            }) {
                return Ok(Self {
                    eligible: true,
                    ..Self::default()
                });
            }
        }
        if super::internal::has_topology_view(cx)?
            || super::terminal_ends::terminal_end_contexts(cx)?
                .is_some_and(|ends| ends.needs_variants())
        {
            return Ok(Self {
                eligible: true,
                ..Self::default()
            });
        }
        // Previously admitted captures retain exactly their original
        // component signatures on replay. Fixed rack units were formerly
        // ineligible for outside groups and admit exact contact matching.
        let fixed_rack_units = cx.scoped().is_some_and(|constraints| {
            constraints
                .scoped
                .iter()
                .any(|clause| clause.obligation.property == P::RackU)
        });
        let build_groups = |physical_components: bool| -> Result<Self> {
            if !physical_components && domains.classes.iter().any(|class| class.context.len() != 1)
            {
                return Ok(Self::default());
            }
            let mut owners = owners.clone();
            // Classes inside the same root run share its physical proof.
            // Their independent declaration suffixes remain separate.
            if physical_components {
                owners.sort_unstable();
                owners.dedup();
            }
            let Some(banks) = super::internal::domain_group_runs(
                cx,
                &owners,
                fixed_rack_units,
                physical_components,
            )?
            else {
                return Ok(Self::default());
            };
            let banks = owners
                .into_iter()
                .zip(banks)
                .map(|(owner, groups)| (owner, groups.into_iter().map(Arc::new).collect()))
                .collect();
            Ok(Self::from_banks(
                cx,
                &domains.classes,
                &banks,
                physical_components,
            ))
        };
        let mut original = build_groups(false)?;
        original.eligible = true;
        original.direct_roles = true;
        // Keep the historical partition when the electrical layout gives
        // the same number of representatives. Only a stronger admitted
        // grouping needs a new replay receipt.
        if cx.fold_physical_outside_groups {
            let physical = build_groups(true)?;
            if !physical.banks.is_empty()
                && (original.banks.is_empty() || physical.group_count() < original.group_count())
            {
                return Ok(physical);
            }
        }
        Ok(original)
    }
}

impl OutsideGroups {
    fn group_count(&self) -> usize {
        self.banks.values().map(Vec::len).sum()
    }

    fn from_banks<'a>(
        cx: &BuildCx<'_>,
        classes: impl IntoIterator<Item = &'a super::domains::DomainClass>,
        banks: &std::collections::BTreeMap<CellRun, Vec<Arc<DomainGroup>>>,
        physical_components: bool,
    ) -> Self {
        let mut groups = Self {
            physical_components,
            ..Self::default()
        };
        for class in classes {
            let Some(ranges) = Self::ranges_for(cx, class, banks) else {
                return Self::default();
            };
            groups.banks.insert(class.context.clone(), ranges);
        }
        groups
    }

    fn ranges_for(
        cx: &BuildCx<'_>,
        class: &super::domains::DomainClass,
        banks: &std::collections::BTreeMap<CellRun, Vec<Arc<DomainGroup>>>,
    ) -> Option<Vec<ClosedRange>> {
        let first = class.context.first()?;
        let stride = class.context[1..].iter().try_fold(1u128, |count, hop| {
            count.checked_mul(u128::from(hop.run.len()))
        })?;
        if stride == 0 || stride.checked_mul(u128::from(first.run.len())) != Some(class.count) {
            return None;
        }
        let bank = banks.get(&first.run)?;
        let mut ranges: Vec<_> = bank
            .iter()
            .map(|group| {
                let mut runs = class.context.clone();
                runs[0].run = group.run;
                ClosedRange {
                    runs,
                    count: u128::from(group.len()) * stride,
                    stride,
                    representative_start: 0,
                    group: Arc::clone(group),
                }
            })
            .collect();
        // All suffix ordinals are retained independently. For each one
        // the first root role must be the first authored witness.
        let first_in_order = if ranges.iter().any(|range| range.group.is_sparse()) {
            let delimiter = if class.context.len() > 1 { '/' } else { ':' };
            let paths = cx.ids().paths(first.parent);
            ranges.iter().all(|range| {
                if !range.group.is_sparse() {
                    let context = &range.runs[..1];
                    return super::placement_runs::min_text_chain(cx, context, delimiter)
                        == super::placement_runs::first_chain(context);
                }
                let authored_name =
                    |cell| format!("{}{delimiter}", paths.render(super::LocalCell(cell)));
                let first = authored_name(range.group.run.start);
                (1..range.group.len()).all(|rank| {
                    range
                        .group
                        .cell_at(rank)
                        .is_some_and(|cell| authored_name(cell) >= first)
                })
            })
        } else if class.context.len() > 1 {
            ranges.iter().all(|range| {
                let root = &range.runs[..1];
                super::placement_runs::min_text_chain(cx, root, '/')
                    == super::placement_runs::first_chain(root)
            })
        } else if ranges.len() == 1 && ranges[0].runs == class.context {
            super::placement_runs::min_text_chain(cx, &class.context, ':') == class.first
        } else {
            ranges.iter().all(|range| {
                super::placement_runs::min_text_chain(cx, &range.runs, ':')
                    == super::placement_runs::first_chain(&range.runs)
            })
        };
        if !ranges.iter().any(|range| range.group.len() > 1) {
            return None;
        }
        if !first_in_order {
            if !cx.fold_ranked_routed_witnesses {
                return None;
            }
            let delimiter = if class.context.len() > 1 { '/' } else { ':' };
            let paths = cx.ids().paths(first.parent);
            for range in &mut ranges {
                let root = range.runs[0];
                let at = if range.group.is_sparse() {
                    (0..range.group.len())
                        .filter_map(|rank| range.group.cell_at(rank))
                        .map(|cell| {
                            (
                                format!("{}{delimiter}", paths.render(super::LocalCell(cell))),
                                cell,
                            )
                        })
                        .min()?
                        .1
                } else {
                    super::placement_runs::min_text_chain(cx, &range.runs[..1], delimiter)[0]
                        .1
                         .0
                };
                let offset = at.checked_sub(root.run.start)?;
                // A different actual root can supply the witness only
                // when the connected layout proved its ordered bindings.
                if offset != 0
                    && (!range.group.connected()
                        || (range.group.is_sparse() && !cx.fold_ranked_sparse_witnesses))
                {
                    return None;
                }
                range.representative_start = u128::from(offset).checked_mul(stride)?;
            }
        }
        Some(ranges)
    }

    fn refine<'a>(
        &self,
        cx: &BuildCx<'_>,
        classes: impl IntoIterator<Item = &'a super::domains::DomainClass>,
        banks: &std::collections::BTreeMap<CellRun, Vec<Arc<DomainGroup>>>,
    ) -> Option<Self> {
        let mut result = None;
        let representatives =
            |ranges: &[ClosedRange]| ranges.iter().map(|range| range.stride).sum::<u128>();
        for class in classes {
            let Some(candidate) = Self::ranges_for(cx, class, banks) else {
                continue;
            };
            let before = self
                .banks
                .get(&class.context)
                .map_or(class.count, |ranges| representatives(ranges));
            if representatives(&candidate) < before {
                let result = result.get_or_insert_with(|| self.clone());
                result.physical_components = true;
                result.banks.insert(class.context.clone(), candidate);
            }
        }
        result
    }
}

/// Normalize complete routed components before constructing representative
/// claims. The same layout receipt remains valid for older builds because the
/// new physical proof is reached only when both earlier layouts decline.
pub(super) fn prepare_routed_groups(
    cx: &BuildCx<'_>,
    model: &fabric_model::normalized::Model,
    installed_root_modes: bool,
    objectives: &[String],
) {
    use fabric_verilog::constraints::ConstraintProperty as P;

    if !cx.fold_outside_domains()
        || !cx.fold_physical_outside_groups
        || cx.computed::<RepClaims>(Whole).is_some()
    {
        return;
    }
    cx.routed_outside_groups.get_or_init(|| {
        let domains = cx.get::<Domains>(Whole).ok()?;
        let mut selected = Vec::new();
        for index in 0..domains.classes.len() {
            if taken(cx, &domains, index).ok()?.is_none() {
                selected.push(index);
            }
        }
        let mixed = selected.len() != domains.classes.len();
        let previous_controls = outside_controls_hold(cx, false, false);
        // The original cohort admission excluded these declarations. A new
        // cohort must prove the effective physical rows before it can share.
        let extra_root_controls = !previous_controls
            && outside_controls_hold(cx, true, installed_root_modes)
            && selected
                .iter()
                .all(|&index| outside_root(cx, &domains, index).is_some());
        if mixed
            && (!cx.fold_connected_routed_groups
                || selected.is_empty()
                || !(previous_controls || extra_root_controls)
                || selected
                    .iter()
                    .any(|&index| outside_root(cx, &domains, index).is_none()))
        {
            return None;
        }
        let held = cx.get::<OutsideGroups>(Whole).ok()?;
        if !mixed
            && !extra_root_controls
            && ((held.banks.is_empty() && !held.eligible)
                || (!held.banks.is_empty()
                    && (!cx.fold_connected_routed_groups
                        || held.group_count() == held.banks.len())))
        {
            return None;
        }
        if !selected.iter().any(|&index| {
            domains.classes[index].bound.clauses.iter().any(|clause| {
                matches!(
                    clause.property,
                    P::MaxLatencyPs | P::MaxLatencyPathSpreadPs | P::MaxLatencyPairSpreadPs
                )
            })
        }) {
            return None;
        }
        use super::reported_paths::physical_domain::{routed_banks, RoleDepth};

        let prove = |depth| {
            routed_banks(
                cx,
                model,
                &domains,
                &selected,
                depth,
                extra_root_controls,
                objectives,
            )
            .ok()
            .flatten()
        };
        let classes = || selected.iter().map(|&index| &domains.classes[index]);
        let complete = |depth| -> Option<Arc<OutsideGroups>> {
            let proof = prove(depth)?;
            let groups = OutsideGroups::from_banks(cx, classes(), &proof.banks, true);
            (!groups.banks.is_empty()).then(|| Arc::new(groups))
        };
        // Older true receipts can already authorize a direct role proof.
        // Only when it declines may the typed descendant proof apply.
        let earlier = if !mixed && !extra_root_controls && held.banks.is_empty() {
            let direct = held
                .direct_roles
                .then(|| complete(RoleDepth::Root))
                .flatten();
            direct.or_else(|| complete(RoleDepth::Placed))
        } else {
            None
        };
        let before = earlier.as_deref().unwrap_or(&held);
        if cx.fold_connected_routed_groups
            && (before.banks.is_empty() || before.group_count() > before.banks.len())
        {
            if let Some(proof) = prove(RoleDepth::Connected) {
                if proof.complete {
                    let groups = OutsideGroups::from_banks(cx, classes(), &proof.banks, true);
                    if !groups.banks.is_empty()
                        && (before.banks.is_empty() || groups.group_count() < before.group_count())
                    {
                        return Some(Arc::new(groups));
                    }
                } else if let Some(groups) = before.refine(cx, classes(), &proof.banks) {
                    return Some(Arc::new(groups));
                }
            }
        }
        earlier
    });
}

fn outside_groups(cx: &BuildCx<'_>) -> Option<Arc<OutsideGroups>> {
    if !cx.fold_outside_domains() {
        return None;
    }
    if let Some(Some(groups)) = cx.routed_outside_groups.get() {
        return Some(Arc::clone(groups));
    }
    cx.get::<OutsideGroups>(Whole).ok()
}

/// Every placement is the sole declared root role in its physical group,
/// even when more than one parent wiring is needed to cover the declaration.
pub(super) fn outside_groups_cover(cx: &BuildCx<'_>, context: &[Hop]) -> bool {
    outside_groups(cx).is_some_and(|groups| groups.banks.contains_key(context))
}

/// How many instances of the class stand for it, and the weight of each: the instances inside one
/// placement of the topmost island the class sits in. A class whose declaring term is an island
/// is folded once (one instance stands for the count); a class whose lanes leave the declaring
/// term but not an ancestor term is folded for the instances of one placement of that ancestor
/// (`mids` x `pods`: the pods of one mid), which stands for all of them. `None` when no placement
/// is an island (its instances share anchors with the rest of the design): every instance is read.
fn taken(cx: &BuildCx<'_>, set: &super::domains::DomainSet, class: usize) -> Result<Option<u128>> {
    let c = &set.classes[class];
    if c.count <= 1 {
        return Ok(Some(1));
    }
    if let ClassBody::Listed(_) = &c.body {
        return Ok(Some(1));
    }
    if let ClassBody::Decl(d) = &c.body {
        if closed_latency_owner(cx, set.decls[*d].term)? {
            return Ok(Some(1));
        }
    }
    // The topmost level whose placed term is an island; the instances below it are listed.
    for (level, hop) in c.context.iter().enumerate() {
        let child = cx
            .ids()
            .child(hop.parent, crate::build::LocalCell(hop.run.start));
        if island(cx, child)? {
            let below: u128 = c.context[level + 1..]
                .iter()
                .map(|h| u128::from(h.run.len()))
                .product();
            return Ok(Some(below));
        }
    }
    Ok(None)
}

/// The repeated classes without an independent physical group. An open class
/// can still share its bounds when its members reach a common switch.
pub fn open_classes(cx: &BuildCx<'_>) -> Result<usize> {
    let set = cx.get::<Domains>(super::constraints::Whole)?;
    let mut n = 0;
    for class in 0..set.classes.len() {
        if taken(cx, &set, class)?.is_none()
            && !outside_groups_cover(cx, &set.classes[class].context)
        {
            n += 1;
        }
    }
    Ok(n)
}

impl Fact for RepClaims {
    type Key = Whole;
    type Value = ClaimSet;
    const NAME: &'static str = "RepClaims";

    fn compute(cx: &BuildCx<'_>, _: Whole) -> Result<ClaimSet> {
        let set = cx.get::<Domains>(Whole)?;
        let groups = std::cell::OnceCell::new();
        let takes = (0..set.classes.len())
            .map(|class| taken(cx, &set, class))
            .collect::<Result<Vec<_>>>()?;
        // In an old archive, a unit-weight open class could coexist with
        // independently weighted islands. The recorded outside-group layout
        // flag alone cannot authorize new weights in that mixed population.
        if cx.fold_outside_domains()
            && !set.is_empty()
            && takes.iter().all(Option::is_none)
            && groups
                .get_or_init(|| outside_groups(cx))
                .as_ref()
                .is_none_or(|groups| groups.banks.is_empty())
        {
            if let Some(ranges) = shared_anchor::covering_switches(cx, &set).ok().flatten() {
                let selected = ranges.iter().enumerate().flat_map(|(class, ranges)| {
                    ranges.keys().map(move |hop| {
                        (
                            class,
                            std::slice::from_ref(hop),
                            u128::from(hop.run.len()),
                            1,
                        )
                    })
                });
                let mut claims = set.claims_from_runs(cx, selected)?;
                for ctx in &mut claims.bound_contexts {
                    if let [hop] = ctx.runs.as_ref() {
                        ctx.shared_anchor = ranges[ctx.class].get(hop).cloned();
                    }
                }
                return Ok(claims);
            }
        }
        let mut selected = Vec::new();
        let mut listed = false;
        for (index, (class, take)) in set.classes.iter().zip(takes).enumerate() {
            let take = match take {
                Some(take) => take,
                None => {
                    if let Some(ranges) = groups
                        .get_or_init(|| outside_groups(cx))
                        .as_ref()
                        .and_then(|g| g.banks.get(class.context.as_slice()))
                    {
                        selected.extend(ranges.iter().map(|range| {
                            (
                                index,
                                range.runs.as_slice(),
                                range.count,
                                range.stride,
                                range.representative_start,
                            )
                        }));
                        continue;
                    }
                    listed = true;
                    class.count
                }
            };
            selected.push((index, class.context.as_slice(), class.count, take, 0));
        }
        // A class no placement of which is an island is read instance by instance: counted.
        if listed {
            cx.note_claim_placement_listing();
        }
        let mut claims = set.claims_from_representatives(cx, selected.into_iter())?;
        if let Some(Some(groups)) = groups.get() {
            let group_by_hop: std::collections::BTreeMap<_, _> = groups
                .banks
                .values()
                .flatten()
                .map(|range| (range.runs.as_slice(), &range.group))
                .collect();
            for context in &mut claims.bound_contexts {
                context.closed_group = group_by_hop
                    .get(context.runs.as_ref())
                    .map(|&group| Arc::clone(group));
            }
        }
        Ok(claims)
    }
}
