//! Repeated domains that share equivalent terminal routes within each actual switch.
use crate::build::{
    constraints::Whole,
    domains::{ClassBody, DomainSet},
    figures::{LinkFigSig, LinkFigures},
    flat_order::{FlatVertexKey, Seq},
    hop_runs::{GroupKind, HopRuns, LocIter, Sites},
    internal::LocalPin,
    path_classes::{Classifier, OwnedEnd},
    paths::{flat_of, PKind, PathSigs, PathTable},
    placement_runs::{chain_at, count, first_chain, min_text_chain, CellRun, Hop},
    wiring::WireSource,
    BuildCx, LocalCell, TermKey,
};
use anyhow::Result;
use fabric_model::identifier_escape::escape;
use std::collections::BTreeMap;

type Anchor = (u32, TermKey);
type TerminalSite = (u64, (TermKey, u32));
type ExposedRoutes = BTreeMap<TerminalSite, Option<u32>>;

struct Member {
    class: usize,
    cells: CellRun,
    next: u32,
    cohorts: BTreeMap<Anchor, Cohort>,
}

struct Cohort {
    cells: CellRun,
    figure: (LinkFigSig, OwnedEnd, u64),
}

/// Index the exposed half of each actual terminal in a local term. If a
/// terminal has more than one exposed half, a signature cannot identify its
/// relative cable or panel witnesses.
fn exposed_routes(cx: &BuildCx<'_>, owner: TermKey, table: &PathTable) -> Result<ExposedRoutes> {
    let runs = cx.get::<HopRuns>(owner)?;
    let mut routes = ExposedRoutes::new();
    for run in runs.exposed.iter().flatten() {
        let PKind::Half(pattern) = run.kind else {
            continue;
        };
        let pattern = table.pat_of(pattern);
        let sites = LocIter::new(table, run.loc);
        for (index, site) in (0..run.hi - run.lo).zip(sites) {
            let half = pattern[(index % pattern.len() as u64) as usize];
            let end = table.half_sig(half).end;
            routes
                .entry((site, end))
                .and_modify(|old| *old = None)
                .or_insert(Some(half));
        }
    }
    Ok(routes)
}

pub(super) fn covering_switches(
    cx: &BuildCx<'_>,
    set: &DomainSet,
) -> Result<Option<Vec<BTreeMap<Hop, String>>>> {
    if cx.has_selected_pools()
        || !cx.placement_choices().is_empty()
        || crate::build::internal::has_topology_view(cx)?
        || crate::build::terminal_ends::terminal_end_contexts(cx)?
            .is_some_and(|ends| ends.needs_variants())
    {
        return Ok(None);
    }
    let root = cx.ids().root();
    let root_routes = cx.get::<HopRuns>(root)?;
    if root_routes.unsupported.is_some() {
        return Ok(None);
    }
    let routes = root_routes
        .terminal_runs
        .iter()
        .filter(|(kind, _)| *kind == GroupKind::Anchored)
        .map(|(_, run)| u128::from(run.len()))
        .sum::<u128>();
    let required = set
        .classes
        .iter()
        .enumerate()
        .try_fold(0u128, |count, (index, class)| {
            count.checked_add(set.len(index).checked_mul(class.count)?)
        });
    if required.is_none_or(|required| required > routes) {
        return Ok(None);
    }

    let sites = cx.get::<Sites>(root)?;
    let order = cx.get::<FlatVertexKey>(Whole)?;
    // Index each distinct relative terminal once. Its claiming cell windows
    // distinguish repeated declarations that use the same terminal role.
    let mut members = BTreeMap::<(TermKey, u64, TermKey), BTreeMap<String, Vec<Member>>>::new();
    for (index, class) in set.classes.iter().enumerate() {
        let (ClassBody::Decl(decl), [origin]) = (&class.body, class.context.as_slice()) else {
            return Ok(None);
        };
        if origin.parent != root || origin.run.len() <= 1 || set.decls[*decl].scope.is_some() {
            return Ok(None);
        }
        let owner = set.decls[*decl].term;
        let own = cx.get::<HopRuns>(owner)?;
        if own.unsupported.is_some() || !own.terminal_runs.is_empty() || !own.class_runs.is_empty()
        {
            return Ok(None);
        }
        let width = cx.get::<Sites>(owner)?.count;
        let mut supplied = 0u128;
        for member in set.member_runs(cx, index)? {
            for ordinal in 0..count(&member.levels) {
                let (mut term, mut site) = (owner, 0u64);
                for (parent, cell) in chain_at(&member.levels, ordinal) {
                    if parent != term {
                        return Ok(None);
                    }
                    let routes = cx.get::<HopRuns>(term)?;
                    if !routes.terminal_runs.is_empty() || !routes.class_runs.is_empty() {
                        return Ok(None);
                    }
                    site += cx.get::<Sites>(term)?.offset[cell.index()];
                    term = cx.ids().child(term, cell);
                }
                if !order.device(term).is_some_and(|device| {
                    device.seq == Seq::Compute
                        && device.nvlink_ports == 0
                        && device
                            .slots
                            .get(&member.tail)
                            .is_some_and(|slot| *slot < device.ports)
                }) || site >= width
                {
                    return Ok(None);
                }
                members
                    .entry((owner, site, term))
                    .or_default()
                    .entry(member.tail.clone())
                    .or_default()
                    .push(Member {
                        class: index,
                        cells: origin.run,
                        next: origin.run.start,
                        cohorts: BTreeMap::new(),
                    });
                supplied += 1;
            }
        }
        if supplied != set.len(index) {
            return Ok(None);
        }
    }
    for windows in members.values_mut().flat_map(BTreeMap::values_mut) {
        windows.sort_unstable_by_key(|member| member.cells.start);
        if windows
            .windows(2)
            .any(|pair| pair[0].cells.end > pair[1].cells.start)
        {
            return Ok(None);
        }
    }

    let table = cx.get::<PathSigs>(Whole)?;
    let classifier = Classifier::new(cx)?;
    let links = LinkFigures::new(&classifier);
    let mut exports = BTreeMap::new();
    for (kind, run) in &root_routes.terminal_runs {
        for row in run.expand() {
            // Invert the existing ordered site axis only where an actual
            // terminal route lands. No placed domain or path is listed.
            let site = u64::from(row.hi);
            let index = sites.order.partition_point(|(offset, _)| *offset <= site);
            let Some(&(offset, cell)) = index.checked_sub(1).and_then(|at| sites.order.get(at))
            else {
                continue;
            };
            let owner = cx.ids().child(root, LocalCell(cell));
            let signature = table.link_sig(row.link);
            let link = flat_of(&table, &signature);
            let local_site = site - offset;
            let Some(ports) = members.get_mut(&(owner, local_site, link.b.0)) else {
                continue;
            };
            let pin = escape(&cx.terminal_id(link.b.0, LocalPin(link.b.1))?);
            let Some(windows) = ports.get_mut(&pin) else {
                continue;
            };
            let range = windows.partition_point(|member| member.cells.end <= cell);
            let Some(member) = windows
                .get_mut(range)
                .filter(|member| member.cells.start <= cell)
            else {
                continue;
            };
            if *kind != GroupKind::Anchored
                || cell != member.next
                || !order.device(link.a.0).is_some_and(|switch| {
                    switch.seq == Seq::Switch
                        && switch.tier.is_some()
                        && !switch.composite
                        && switch.has_crossbar(false, false)
                })
            {
                return Ok(None);
            }
            if !matches!(link.steps.as_slice(), [step] if step.cable) {
                // The entire compound route must be the declaring owner's
                // unique exported half. A middle step can be in another cell
                // and need a different naming and placement proof.
                if !signature.mid.is_empty()
                    || !table.half_sig(signature.a).steps.is_empty()
                    || !link.steps.iter().any(|step| step.cable)
                {
                    return Ok(None);
                }
                if let std::collections::btree_map::Entry::Vacant(entry) = exports.entry(owner) {
                    entry.insert(exposed_routes(cx, owner, &table)?);
                }
                if exports[&owner].get(&(local_site, link.b)) != Some(&Some(signature.b)) {
                    return Ok(None);
                }
            }
            let Some(link_figure) = links.resolved_sig(&link) else {
                return Ok(None);
            };
            let (forwarding, _) = classifier.end_key(link.a);
            let figure = (link_figure, forwarding, row.lanes);
            let cohort = member
                .cohorts
                .entry((row.lo, link.a.0))
                .or_insert_with(|| Cohort {
                    cells: CellRun {
                        start: cell,
                        end: cell,
                    },
                    figure: figure.clone(),
                });
            if cohort.cells.end != cell || cohort.figure != figure {
                return Ok(None);
            }
            cohort.cells.end += 1;
            member.next += 1;
        }
    }
    let mut first = vec![None::<&Member>; set.classes.len()];
    for member in members.values().flat_map(BTreeMap::values).flatten() {
        if member.next != member.cells.end {
            return Ok(None);
        }
        let representative = first[member.class].get_or_insert(member);
        // Equal counts alone could hide a placement whose other port is on
        // a different switch. Compare every exact physical anchor window.
        if !member
            .cohorts
            .iter()
            .map(|(anchor, cohort)| (anchor, cohort.cells))
            .eq(representative
                .cohorts
                .iter()
                .map(|(anchor, cohort)| (anchor, cohort.cells)))
        {
            return Ok(None);
        }
    }

    let mut switches = BTreeMap::new();
    let mut classes = Vec::with_capacity(first.len());
    for first in first {
        let Some(first) = first else {
            return Ok(None);
        };
        if !first.cohorts.values().any(|cohort| cohort.cells.len() > 1) {
            return Ok(None);
        }
        let mut ranges = BTreeMap::new();
        for (&(site, _), cohort) in &first.cohorts {
            let hop = Hop {
                parent: root,
                run: cohort.cells,
            };
            let context = std::slice::from_ref(&hop);
            if min_text_chain(cx, context, ':') != first_chain(context) {
                return Ok(None);
            }
            if let std::collections::btree_map::Entry::Vacant(entry) = switches.entry(site) {
                entry.insert(crate::build::skeleton::site_path(cx, u64::from(site))?);
            }
            ranges.insert(hop, switches[&site].clone());
        }
        classes.push(ranges);
    }
    Ok(Some(classes))
}
