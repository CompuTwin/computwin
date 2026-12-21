//! Reuse the owners of a bare wrapper when its joins touch no child topology operation.

use super::{
    bound_of, disjoint_child_paths, has_direct_service_link, has_plain_terminal_contexts, merged,
    overlap, own_terminal_bits, role, Bound, BoundaryJoins, BuildCx, ClassTopologyView, DenseKey,
    Enclosure, End, Fact, HasRackLinks, HasUniverseServices, InternalClass, LocalNet, PartTable,
    Pins, PinsOf, TermKey, TopologyOf, UpRun,
};
use anyhow::Result;
use fabric_verilog::specification::ComponentKind;
use std::{collections::BTreeMap, sync::Arc};

type NetRanges = BTreeMap<LocalNet, Vec<(u64, u64)>>;

/// The local coordinates on which the child topology calls the peer reader.
/// Joining any such coordinate can change the matched physical endpoint.
struct PeerSupport;

impl Fact for PeerSupport {
    type Key = TermKey;
    type Value = NetRanges;
    const NAME: &'static str = "UniversePeerSupport";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<NetRanges> {
        let mut support = NetRanges::new();
        let bound = cx.get::<Bound>(term)?;
        if bound_of(&bound)
            .is_some_and(|part| part.specification.kind == ComponentKind::InternalLink)
        {
            for (class, offset, _) in own_terminal_bits(cx, term)? {
                support
                    .entry(LocalNet(class))
                    .or_default()
                    .push((offset, offset + 1));
            }
        }
        let pins = cx.get::<Pins>(term)?;
        let mut children = BTreeMap::new();
        for run in &pins.up_runs {
            let child = cx.ids().child(term, run.cell);
            let nets = child_support(cx, &mut children, child)?;
            for (lo, hi) in covered(nets, run) {
                support
                    .entry(run.net)
                    .or_default()
                    .push((run.offset + (lo - run.lo), run.offset + (hi - run.lo)));
            }
        }
        for ranges in support.values_mut() {
            *ranges = merged(std::mem::take(ranges));
        }
        Ok(support)
    }
}

fn child_support<'a>(
    cx: &BuildCx<'_>,
    facts: &'a mut BTreeMap<TermKey, Arc<NetRanges>>,
    child: TermKey,
) -> Result<&'a NetRanges> {
    Ok(match facts.entry(child) {
        std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
        std::collections::btree_map::Entry::Vacant(entry) => {
            entry.insert(cx.get::<PeerSupport>(child)?)
        }
    })
}

fn covered<'a>(support: &'a NetRanges, run: &UpRun) -> impl Iterator<Item = (u64, u64)> + 'a {
    let first = run.lo;
    let last = first + run.len;
    let ranges = support.get(&run.class).map_or(&[][..], Vec::as_slice);
    let start = ranges.partition_point(|&(_, hi)| hi <= first);
    ranges[start..]
        .iter()
        .take_while(move |&&(lo, _)| lo < last)
        .map(move |&(lo, hi)| (lo.max(first), hi.min(last)))
}

/// A child keeps its own boundary partition when distinct terminal
/// coordinates are sent to distinct parent coordinates. Siblings can share
/// those parent coordinates. An inherited short inside a child needs the
/// context's full boundary judgement.
pub(super) fn preserves_child_partition(runs: &[UpRun]) -> bool {
    let mut ranges: Vec<_> = runs
        .iter()
        .map(|run| (run.cell, run.net, run.offset, run.offset + run.len))
        .collect();
    ranges.sort_unstable();
    ranges.windows(2).all(|pair| {
        let [(left, left_class, _, stop), (right, right_class, start, _)] = pair else {
            unreachable!()
        };
        left != right || left_class != right_class || stop <= start
    })
}

pub(super) fn observes_parent_net(
    cx: &BuildCx<'_>,
    term: TermKey,
    runs: impl Iterator<Item = UpRun>,
) -> Result<bool> {
    let mut children = BTreeMap::new();
    for run in runs {
        let child = cx.ids().child(term, run.cell);
        if covered(child_support(cx, &mut children, child)?, &run)
            .next()
            .is_some()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) fn observes_coupled_parent_net(
    cx: &BuildCx<'_>,
    term: TermKey,
    pins: &PinsOf,
) -> Result<bool> {
    let ids = cx.ids();
    let mut coupled_nets: NetRanges = NetRanges::new();
    for (net_idx, net) in pins.nets.iter().enumerate() {
        let mut stubs = Vec::new();
        let mut parts = Vec::new();
        for end in &net.ends {
            if end.len == 0 {
                continue;
            }
            let lo = end.offset;
            let hi = end.offset.saturating_add(end.len);
            match end.end {
                End::Stub { .. } => stubs.push((lo, hi)),
                End::Part { cell, .. } => {
                    if role(cx, ids.child(term, cell))?.0 {
                        parts.push((lo, hi));
                    }
                }
            }
        }
        if stubs.is_empty() {
            continue;
        }
        stubs.sort_unstable();
        let mut coupled = Vec::new();
        let mut max_hi = 0u64;
        for &(lo, hi) in &stubs {
            if lo < max_hi {
                coupled.push((lo, hi.min(max_hi)));
            }
            max_hi = max_hi.max(hi);
        }
        if !parts.is_empty() {
            let merged_stubs = merged(stubs);
            let merged_parts = merged(parts);
            coupled.extend(overlap(&merged_stubs, &merged_parts));
        }
        if !coupled.is_empty() {
            coupled_nets.insert(LocalNet(net_idx as u32), merged(coupled));
        }
    }
    if coupled_nets.is_empty() {
        return Ok(false);
    }
    let mut children = BTreeMap::new();
    for run in &pins.up_runs {
        let Some(coupled) = coupled_nets.get(&run.net) else {
            continue;
        };
        let child = ids.child(term, run.cell);
        for (lo, hi) in covered(child_support(cx, &mut children, child)?, run) {
            let parent_lo = run.offset + (lo - run.lo);
            let parent_hi = run.offset + (hi - run.lo);
            if !overlap(coupled, &[(parent_lo, parent_hi)]).is_empty() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

pub(super) fn owner_projection(
    cx: &BuildCx<'_>,
    class: InternalClass,
    enclosures: &[Enclosure],
    ends: Option<&crate::build::terminal_ends::Ends>,
) -> Result<Option<TopologyOf>> {
    let ids = cx.ids();
    let &[term] = cx.class_terms(class) else {
        return Ok(None);
    };
    let enclosure = enclosures[term.index()];
    let block = ids.block(term);
    if !enclosure.below_none
        || enclosure.below_a_part
        || (!block.ports.is_empty()
            && ends.is_some_and(|ends| !has_plain_terminal_contexts(cx, term, ends)))
        || bound_of(&cx.get::<Bound>(term)?).is_some()
        || ends.is_some_and(|ends| {
            ends.needs_variants() && !has_plain_terminal_contexts(cx, term, ends)
        })
        || !matches!(
            crate::build::board_check::no_owner_checks(cx, term),
            Ok(true)
        )
        || has_direct_service_link(cx, term)?
        || *cx.get::<HasRackLinks>(term)?
    {
        return Ok(None);
    }

    // A direct child outside this aspect can still couple its peers
    // through the parent nets checked below. It contributes no internal
    // rows of its own here. A direct physical child that this universe
    // enters still needs the complete ordered owner check.
    let mut view = false;
    for &child in ids.distinct_children(term) {
        if bound_of(&cx.get::<Bound>(child)?).is_some() {
            if role(cx, child)? == (false, false) {
                continue;
            }
            return Ok(None);
        }
        let class = cx.internal_class(child);
        if ids.block(cx.class_terms(class)[0]).height >= block.height {
            return Ok(None);
        }
        let Ok(child_view) = cx.get::<ClassTopologyView>(class) else {
            return Ok(None);
        };
        view |= *child_view;
    }
    if !view || !disjoint_child_paths(ids, term) {
        return Ok(None);
    }

    // The wrapper assigns the actual exterior coordinates. An inherited
    // assignment can only alter results below the child on one of its peer
    // nets. The dynamic path also handles package/board, service and rack
    // obligations until their support is expressed on these same coordinates.
    let pins = cx.get::<Pins>(term)?;
    if !preserves_child_partition(&pins.up_runs) {
        return Ok(None);
    }
    if observes_coupled_parent_net(cx, term, &pins)? {
        return Ok(None);
    }
    Ok(Some(TopologyOf {
        parts: PartTable::for_term(cx, term, true)?,
        view,
        ..Default::default()
    }))
}

/// Check a bare owner using the selected physical contexts of its children.
/// Each child sees its exact quotient of the parent nets. A crossing or a
/// child that observes an unproved partition needs the whole owner walk.
pub(super) fn contextual_owner_projection(
    cx: &BuildCx<'_>,
    term: TermKey,
    enclosure: Enclosure,
    ends: &crate::build::terminal_ends::Ends,
    ordinal: u32,
) -> Result<Option<TopologyOf>> {
    let ids = cx.ids();
    let block = ids.block(term);
    let Some(context) = ends
        .contexts(term)
        .and_then(|list| list.get(ordinal as usize))
    else {
        return Ok(None);
    };
    if !enclosure.below_none
        || enclosure.below_a_part
        || !block.ports.is_empty()
        || bound_of(&cx.get::<Bound>(term)?).is_some()
        || !context.inherited_nets.is_empty()
        || context.has_ends()
        || !matches!(
            crate::build::board_check::no_owner_checks(cx, term),
            Ok(true)
        )
        || *cx.get::<HasUniverseServices>(term)?
        || *cx.get::<HasRackLinks>(term)?
        || !disjoint_child_paths(ids, term)
    {
        return Ok(None);
    }
    let joins = cx.get::<BoundaryJoins>(term)?;
    let Some((crossed, within)) = joins.contextual_coupling() else {
        return Ok(None);
    };
    if !crossed.is_empty() {
        return Ok(None);
    }

    let mut view = false;
    for &child in ids.distinct_children(term) {
        let (component, descend) = role(cx, child)?;
        let bound = bound_of(&cx.get::<Bound>(child)?).is_some();
        // Leave direct bound leaf rows in the ordinary owner graph.
        if bound && (!component || !descend) {
            return Ok(None);
        }
        if !descend {
            continue;
        }
        if ids.block(child).height >= block.height {
            return Ok(None);
        }
        let Some(selected) = ends.contexts(child) else {
            return Ok(None);
        };
        let topologies = super::contextual_owner_topologies(cx, child)?;
        if topologies.len() != selected.len() {
            return Ok(None);
        }
        for (context, topology) in selected.iter().zip(topologies.iter()) {
            let mut placed = false;
            for (_, _, cells) in context
                .edges
                .iter()
                .filter(|(parent, parent_ordinal, _)| *parent == term && *parent_ordinal == ordinal)
            {
                for cell in cells.clone().map(super::LocalCell) {
                    if !joins.matches_child_partition(
                        cell,
                        &context.inherited_nets,
                        within.get(&cell).copied().unwrap_or(0),
                    ) {
                        return Ok(None);
                    }
                }
                placed = true;
            }
            if placed {
                // The typed self-owned body proves that a bound child is
                // a complete bare topology owner. A board can own this
                // body without being a public graph hierarchy node.
                if (bound && !topology.owned.iter().any(|row| row.part.is_none()))
                    || !topology.logical_links.is_empty()
                    || !topology.required.is_empty()
                    || !topology.chips.is_empty()
                    || !topology.attachments.is_empty()
                {
                    return Ok(None);
                }
                view |= topology.view;
            }
        }
    }
    if !view {
        return Ok(None);
    }
    Ok(Some(TopologyOf {
        parts: PartTable::for_term(cx, term, true)?,
        view,
        ..Default::default()
    }))
}
