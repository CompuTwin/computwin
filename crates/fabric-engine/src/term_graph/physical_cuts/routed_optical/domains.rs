//! Join each declared terminal box to switch components through its actual cable attachment.
use super::*;
use crate::build::{
    domains::{domain_summaries, DomainSummary},
    paths::LocatedPairs,
};
use crate::term_graph::local_graph::DomainRow;
use std::collections::btree_map::Entry;

struct Attachments<'a> {
    model: &'a Model,
    located: &'a LocatedPairs,
    term: TermKey,
    pins: &'a BTreeMap<Pinned, Pinned>,
}

impl Attachments<'_> {
    /// Count the selected NICs at their actual switch before repeating an attachment.
    fn local_sites(&self, depth: usize, boxes: &[&DomainRow]) -> Option<Vec<(u32, u128)>> {
        let mut counts = BTreeMap::new();
        for &row in boxes {
            let first = row.first.get(depth..)?;
            let last = row.last.get(depth..)?;
            let bound = |path: &[u32], pin| Pinned {
                chain: path.iter().copied().map(LocalCell).collect(),
                pin: LocalPin(pin),
            };
            let low = bound(first, row.pin);
            let high = bound(last, row.pin_last);
            if low > high || first.len() != last.len() {
                return None;
            }
            // A lexical interval contains the box. The per-axis test excludes gaps in it.
            for (nic, switch) in self.pins.range(low..=high) {
                if nic.chain.len() == first.len()
                    && (row.pin..=row.pin_last).contains(&nic.pin.0)
                    && nic
                        .chain
                        .iter()
                        .zip(first.iter().zip(last))
                        .all(|(c, (a, b))| (*a..=*b).contains(&c.0))
                {
                    let site = self.located.origin(self.model, self.term, &switch.chain)?;
                    *counts.entry(site).or_default() += 1;
                }
            }
        }
        Some(counts.into_iter().collect())
    }

    fn selected(
        &self,
        term: TermKey,
        depth: usize,
        boxes: &[&DomainRow],
    ) -> Option<Vec<(u32, u128)>> {
        if term == self.term {
            return self.local_sites(depth, boxes);
        }
        // Boxes with the same next range select the same child placements. Resolve
        // their suffixes together once for each child definition in that range.
        let mut ranges = BTreeMap::<_, Vec<_>>::new();
        for &row in boxes {
            let range = (*row.first.get(depth)?, *row.last.get(depth)?);
            ranges.entry(range).or_default().push(row);
        }
        let cells = self.model.cells_of(term);
        let mut group = Vec::new();
        for ((first, last), suffixes) in ranges {
            let mut children = BTreeMap::new();
            for index in first..=last {
                let child = cells.get(index as usize)?.child;
                let sites = match children.entry(child) {
                    Entry::Occupied(held) => held.into_mut(),
                    Entry::Vacant(slot) => {
                        slot.insert(self.selected(child, depth + 1, &suffixes)?)
                    }
                };
                let offset = self.located.origin(self.model, term, &[LocalCell(index)])?;
                for &(site, count) in sites.iter() {
                    group.push((offset.checked_add(site)?, count));
                }
            }
        }
        Some(group)
    }
}

/// The switch component of each physical device site and the verified domains on it.
pub(super) struct DomainLocations {
    pub layout: LocatedPairs,
    pub components: Vec<u32>,
    pub summaries: Vec<DomainSummary>,
    pub by_component: BTreeMap<u32, Vec<u32>>,
}

/// Each domain has one placement and all its NICs share a connected forwarding component.
/// Equal domain sizes make lexical order the physical cut report's order for equal losses.
pub(super) fn equally_connected(
    model: &Model,
    rows: &[TermRows],
    located: LocatedPairs,
    fabric: TermKey,
    attachment: TermKey,
    pins: &BTreeMap<Pinned, Pinned>,
) -> Result<Option<(DomainLocations, BTreeMap<u32, (u32, u128)>)>> {
    let domains = domain_summaries(model, model)?;
    let Some(first) = domains.first() else {
        return Ok(None);
    };
    if first.members == 0
        || domains
            .iter()
            .any(|d| d.count != 1 || d.members != first.members)
    {
        return Ok(None);
    }
    let Some(components) = located.switch_components(model, fabric) else {
        return Ok(None);
    };
    let attachments = Attachments {
        model,
        located: &located,
        term: attachment,
        pins,
    };
    let mut members = BTreeMap::<u32, (u32, u128)>::new();
    for row in rows {
        if row.domains.is_empty() {
            continue;
        }
        let owner = TermKey(u32::try_from(row.id)?);
        let Some(origins) = located.origins(model, owner) else {
            return Ok(None);
        };
        let mut boxes = BTreeMap::<_, Vec<_>>::new();
        for entry in row.domains.iter().filter(|d| d.kind == KIND_ENDPOINT) {
            boxes.entry(entry.domain).or_default().push(entry);
        }
        for (domain, selections) in boxes {
            let Some(group) = attachments.selected(owner, 0, &selections) else {
                return Ok(None);
            };
            for &origin in &origins {
                for &(site, n) in group.iter() {
                    let Some(&piece) = origin
                        .checked_add(site)
                        .and_then(|s| components.get(s as usize))
                    else {
                        return Ok(None);
                    };
                    let (held, total) = members.entry(domain).or_insert((piece, 0));
                    if piece != *held {
                        return Ok(None);
                    }
                    *total = total.checked_add(n).context("domain membership overflow")?;
                }
            }
        }
    }
    if members.len() != domains.len()
        || !domains.iter().all(|d| {
            u32::try_from(d.class)
                .ok()
                .and_then(|i| members.get(&i))
                .is_some_and(|&(_, n)| n == d.members)
        })
    {
        return Ok(None);
    }
    let mut by_component = BTreeMap::<_, Vec<_>>::new();
    for (&domain, &(component, _)) in &members {
        by_component.entry(component).or_default().push(domain);
    }
    Ok(Some((
        DomainLocations {
            layout: located,
            components,
            summaries: domains,
            by_component,
        },
        members,
    )))
}
