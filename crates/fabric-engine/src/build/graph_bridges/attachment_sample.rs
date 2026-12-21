//! A route closed inside one repeated module has the same relative cable names
//! at every copy. For equally ranked attachments, only the least placement
//! prefixes can contribute to the requested sample.
use super::super::{
    domains::{ClassBody, DomainSet, MemberRun},
    ids::LocalCell,
    placement_runs::{chain_at, count, Hop},
    wiring::{closed_lanes::closed_in_run, render_chain, terminal_from, WireSource},
    BuildCx,
};
use super::Analysis;
use anyhow::Result;
use std::collections::BinaryHeap;

fn keep<T: Ord>(held: &mut BinaryHeap<T>, item: T, limit: usize) {
    if held.len() < limit {
        held.push(item);
    } else if let Some(mut last) = held.peek_mut() {
        if item < *last {
            *last = item;
        }
    }
}

/// Keep the separator in the key so generated names sort in exactly the same
/// order as absolute cable paths (including indices such as 1, 10 and 11).
fn prefixes(cx: &BuildCx<'_>, base: &str, levels: &[Hop], limit: usize) -> Option<Vec<String>> {
    let mut paths = vec![base.to_owned()];
    for hop in levels {
        let mut next = BinaryHeap::new();
        let mut names: Vec<_> = (hop.run.start..hop.run.end)
            .map(|cell| render_chain(cx, hop.parent, &[LocalCell(cell)]) + "/")
            .collect();
        names.sort_unstable();
        // If a flattened sibling name is also a scope prefix of another,
        // their descendants could interleave in lexical order.
        if names.windows(2).any(|p| p[1].starts_with(&p[0])) {
            return None;
        }
        names.truncate(limit);
        for path in paths {
            for name in &names {
                keep(&mut next, format!("{path}{name}"), limit);
            }
        }
        paths = next.into_vec();
    }
    Some(paths)
}

fn local_names(
    cx: &BuildCx<'_>,
    parent: &Hop,
    hops: &[Hop],
    tail: &str,
    limit: usize,
    _analysis: &Analysis,
) -> Result<Option<Vec<Vec<String>>>> {
    let root = hops[0].parent;
    let mut best = BinaryHeap::new();
    for ordinal in 0..count(hops) {
        let cells: Vec<_> = chain_at(hops, ordinal)
            .into_iter()
            .map(|(_, cell)| cell)
            .collect();
        let start = terminal_from(cx, root, &cells, tail)?;
        #[cfg(test)]
        _analysis
            .attachment_walks
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let Some(path) = closed_in_run(cx, root, &start, parent) else {
            return Ok(None);
        };
        let mut names: Vec<_> = path.cables().map(|c| render_chain(cx, root, c)).collect();
        if names.is_empty() {
            return Ok(None);
        }
        names.sort_unstable();
        keep(&mut best, (names.join(" -> "), names), limit);
    }
    Ok(Some(best.into_iter().map(|(_, names)| names).collect()))
}

pub(super) fn closed_labels(
    cx: &BuildCx<'_>,
    domains: &DomainSet,
    class: usize,
    instance: u128,
    limit: usize,
    analysis: &Analysis,
) -> Result<Option<Vec<String>>> {
    let domain = &domains.classes[class];
    if !matches!(domain.body, ClassBody::Decl(_)) || domains.len(class) <= limit as u128 {
        return Ok(None);
    }
    let cells: Vec<_> = chain_at(&domain.context, instance)
        .into_iter()
        .map(|(_, c)| c)
        .collect();
    let mut base = render_chain(cx, cx.ids().root(), &cells);
    if !base.is_empty() {
        base.push('/');
    }
    let mut best = BinaryHeap::new();
    let mut prefix_levels = Vec::new();
    let mut places = Vec::new();
    for MemberRun { levels, tail, .. } in domains.member_runs(cx, class)? {
        let mut covered = false;
        for at in (1..levels.len()).rev() {
            let (above, below) = levels.split_at(at);
            if above[at - 1].run.len() <= 1 || count(above) <= limit as u128 {
                continue;
            }
            if !domain.context.iter().chain(&levels[..=at]).all(|h| {
                cx.kind(h.parent)
                    .is_ok_and(|kind| kind.is_none_or(|k| !k.is_device()))
            }) {
                continue;
            }
            let Some(local) = local_names(cx, &above[at - 1], below, &tail, limit, analysis)?
            else {
                continue;
            };
            // Consecutive member runs can share the same parents while naming different cables.
            if prefix_levels != above {
                let Some(next) = prefixes(cx, &base, above, limit) else {
                    return Ok(None);
                };
                places = next;
                above.clone_into(&mut prefix_levels);
            }
            for prefix in &places {
                for segments in &local {
                    let label = segments
                        .iter()
                        .map(|name| format!("{prefix}{name}"))
                        .collect::<Vec<_>>()
                        .join(" -> ");
                    keep(&mut best, label, limit);
                }
            }
            covered = true;
            break;
        }
        if !covered {
            return Ok(None);
        }
    }
    Ok((best.len() == limit).then(|| best.into_sorted_vec()))
}
