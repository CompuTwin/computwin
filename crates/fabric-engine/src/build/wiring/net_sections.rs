//! The typed fragments of a highest net, with placed endpoint identity supplied at read time.

use super::{LocalCell, LocalNet, LocalPin, Pinned, TermKey, WireSource};
use crate::build::internal::End;
use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
    sync::Arc,
};

/// One reader and one immutable wire source. The keys carry no placement paths.
#[derive(Default)]
pub(crate) struct NetSections {
    nets: HashMap<(TermKey, LocalNet), Sections>,
    uncounted: bool,
}

struct Sections {
    cuts: Vec<u64>,
    ranges: BTreeMap<u64, Arc<Section>>,
}

struct Section {
    offsets: Range<u64>,
    ends: Box<[(LocalCell, SectionEnd)]>,
}

enum SectionEnd {
    Pin(LocalPin),
    Stub { child: Arc<Section>, offset: u64 },
}

impl NetSections {
    pub(crate) fn uncounted() -> Self {
        Self {
            nets: HashMap::new(),
            uncounted: true,
        }
    }

    /// The caller chooses the actual highest placed net before asking for its relative ends.
    /// Keep export alias and containing-device decisions in the absolute caller.
    pub(super) fn terminals<S: WireSource + ?Sized>(
        &mut self,
        source: &S,
        term: TermKey,
        prefix: &[LocalCell],
        net: LocalNet,
        offset: u64,
    ) -> Option<Vec<Pinned>> {
        self.terminals_with_width(source, term, prefix, net, offset)
            .map(|(_, terminals)| terminals)
    }

    pub(super) fn terminals_with_width<S: WireSource + ?Sized>(
        &mut self,
        source: &S,
        term: TermKey,
        prefix: &[LocalCell],
        net: LocalNet,
        offset: u64,
    ) -> Option<(u64, Vec<Pinned>)> {
        let (bounds, ends) = self.terminals_with_bounds(source, term, prefix, net, offset)?;
        Some((bounds.end - offset, ends))
    }

    pub(crate) fn terminals_with_bounds<S: WireSource + ?Sized>(
        &mut self,
        source: &S,
        term: TermKey,
        prefix: &[LocalCell],
        net: LocalNet,
        offset: u64,
    ) -> Option<(Range<u64>, Vec<Pinned>)> {
        let section = self.section(source, term, net, offset)?;
        if !self.uncounted {
            record(0);
        }
        let mut out = Vec::new();
        section.append(offset, &mut prefix.to_vec(), &mut out);
        Some((section.offsets.clone(), out))
    }

    fn section<S: WireSource + ?Sized>(
        &mut self,
        source: &S,
        term: TermKey,
        net: LocalNet,
        offset: u64,
    ) -> Option<Arc<Section>> {
        let key = (term, net);
        if let Some(known) = self.nets.get(&key) {
            if let Some((_, section)) = known.ranges.range(..=offset).next_back() {
                if section.offsets.contains(&offset) {
                    return Some(Arc::clone(section));
                }
            }
        }
        let pins = source.pins(term).ok()?;
        let net_ends = &pins.nets.get(net.0 as usize)?.ends;
        let known = match self.nets.entry(key) {
            std::collections::hash_map::Entry::Occupied(known) => known.into_mut(),
            std::collections::hash_map::Entry::Vacant(unknown) => {
                let mut cuts = Vec::with_capacity(2 * net_ends.len());
                for end in net_ends {
                    cuts.push(end.offset);
                    cuts.push(end.offset.checked_add(end.len)?);
                }
                cuts.sort_unstable();
                cuts.dedup();
                unknown.insert(Sections {
                    cuts,
                    ranges: BTreeMap::new(),
                })
            }
        };
        let cut = known.cuts.partition_point(|&edge| edge <= offset);
        let mut before = offset - known.cuts[..cut].last().copied().unwrap_or(0);
        let right = known.cuts.get(cut).copied().unwrap_or(u64::MAX);
        let mut after = right.checked_sub(offset.checked_add(1)?)?;
        let mut ends = Vec::new();
        // The list is stable between local end transitions. Intersect that band with
        // each child section's preimage. All wire coordinates have slope one.
        for end in pins.ends_covering(net, offset) {
            let delta = offset - end.offset;
            let cell = match end.end {
                End::Part { cell, .. } | End::Stub { cell, .. } => cell,
            };
            if cell.index() >= source.cell_count(term) {
                return None;
            }
            let next = match end.end {
                End::Part { cell, pin } => {
                    let pin = u64::from(pin.0).checked_add(delta)?;
                    let pin = u32::try_from(pin).ok()?;
                    before = before.min(u64::from(pin));
                    after = after.min(u64::from(u32::MAX - pin));
                    (cell, SectionEnd::Pin(LocalPin(pin)))
                }
                End::Stub {
                    cell,
                    class,
                    offset: child_start,
                } => {
                    let offset = child_start.checked_add(delta)?;
                    let child = self.section(source, source.child(term, cell), class, offset)?;
                    before = before.min(offset - child.offsets.start);
                    after = after.min(child.offsets.end - offset - 1);
                    (cell, SectionEnd::Stub { child, offset })
                }
            };
            ends.push(next);
        }
        // Rebase each exact terminal and child offset at the start of the intersection.
        for (_, end) in &mut ends {
            match end {
                SectionEnd::Pin(pin) => pin.0 -= before as u32,
                SectionEnd::Stub { offset, .. } => *offset -= before,
            }
        }
        let right = offset + 1 + after;
        let section = Arc::new(Section {
            offsets: offset - before..right,
            ends: ends.into_boxed_slice(),
        });
        self.nets
            .get_mut(&key)?
            .ranges
            .insert(section.offsets.start, Arc::clone(&section));
        if !self.uncounted {
            record(1);
        }
        Some(section)
    }
}

impl Section {
    fn append(&self, offset: u64, chain: &mut Vec<LocalCell>, out: &mut Vec<Pinned>) {
        debug_assert!(self.offsets.contains(&offset));
        let delta = offset - self.offsets.start;
        for (cell, end) in &self.ends {
            chain.push(*cell);
            match end {
                SectionEnd::Pin(pin) => out.push(Pinned {
                    chain: chain.clone(),
                    pin: LocalPin(pin.0 + delta as u32),
                }),
                SectionEnd::Stub { child, offset } => child.append(offset + delta, chain, out),
            }
            chain.pop();
        }
    }
}

thread_local! {
    static SECTIONS: std::cell::Cell<[usize; 2]> = const { std::cell::Cell::new([0; 2]) };
}

pub(super) fn counts() -> [usize; 2] {
    SECTIONS.with(std::cell::Cell::get)
}

fn record(slot: usize) {
    SECTIONS.with(|counts| {
        let mut n = counts.get();
        n[slot] += 1;
        counts.set(n);
    });
}
