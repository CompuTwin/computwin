use super::{
    decode, BuildCx, DomainCandidates, HashMap, MergedGroup, PosIndex, Renderer, Result, TermKey,
};
use std::sync::{Arc, Mutex};

pub(super) struct Placement {
    term: TermKey,
    pub(super) base: u32,
    prefix: String,
}

impl Placement {
    pub(super) fn groups<'g>(&self, groups_by_term: &'g [Vec<MergedGroup>]) -> &'g [MergedGroup] {
        &groups_by_term[self.term.0 as usize]
    }

    pub(super) fn new(cx: &BuildCx<'_>, term: TermKey, base: u64) -> Result<Self> {
        let ids = cx.ids();
        let mut chain = decode(cx, ids.root(), base)?;
        if let Some(end) = chain.iter().position(|(owner, _)| *owner == term) {
            chain.truncate(end);
        }
        let mut prefix = super::super::constraints::render_chain(ids, &chain);
        if !prefix.is_empty() {
            prefix.push('/');
        }
        Ok(Self {
            term,
            base: base as u32,
            prefix,
        })
    }
}

/// Sorted disjoint inclusive ranges in the member order of a declaration.
pub(super) type Intervals = Vec<(u64, u64)>;

fn joined(sorted: impl Iterator<Item = (u64, u64)>) -> Intervals {
    let mut out = Intervals::new();
    for (a, b) in sorted {
        match out.last_mut() {
            Some((_, end)) if a <= end.saturating_add(1) => *end = (*end).max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

pub(super) fn from_positions(mut positions: Vec<u64>) -> Intervals {
    positions.sort_unstable();
    joined(positions.into_iter().map(|pos| (pos, pos)))
}

pub(super) fn union(mut intervals: Intervals) -> Intervals {
    intervals.sort_unstable();
    joined(intervals.into_iter())
}

pub(super) fn count(intervals: &[(u64, u64)]) -> u64 {
    intervals.iter().map(|(a, b)| b - a + 1).sum()
}

/// A placed declaration keeps its own offset until the physical component
/// combines the terminal groups at each anchor.
pub(super) enum Positions {
    Absolute(Intervals),
    Placed {
        key: (TermKey, usize, usize),
        before: u64,
        relative: Arc<[(u64, u64)]>,
    },
}

impl Positions {
    pub(super) fn append_to(self, out: &mut Intervals) {
        match self {
            Self::Absolute(mut values) => {
                if out.is_empty() {
                    *out = values;
                } else {
                    out.append(&mut values);
                }
            }
            Self::Placed {
                before, relative, ..
            } => {
                out.extend(relative.iter().map(|&(a, b)| (before + a, before + b)));
            }
        }
    }
}

/// Relative part unions in a component. Each key names the input shapes by their
/// definition, terminal group and declaring domain. Their common placement offset
/// is applied only after their union, since translation preserves interval adjacency.
#[derive(Default)]
pub(super) struct PartUnions(HashMap<Vec<(TermKey, usize, usize)>, Intervals>);

impl PartUnions {
    pub(super) fn member_ranges(&mut self, parts: Vec<Positions>) -> Intervals {
        if let Some(Positions::Placed { before, .. }) = parts.first() {
            let keys: Option<Vec<_>> = parts
                .iter()
                .map(|part| match part {
                    Positions::Placed {
                        key,
                        before: offset,
                        ..
                    } if offset == before => Some(*key),
                    _ => None,
                })
                .collect();
            if let Some(keys) = keys {
                let ranges = self.0.entry(keys).or_insert_with(|| {
                    let mut ranges = Vec::new();
                    for part in &parts {
                        if let Positions::Placed { relative, .. } = part {
                            ranges.extend_from_slice(relative);
                        }
                    }
                    union(ranges)
                });
                return ranges
                    .iter()
                    .map(|&(a, b)| (before + a, before + b))
                    .collect();
            }
        }
        let mut absolute = Vec::new();
        for part in parts {
            part.append_to(&mut absolute);
        }
        union(absolute)
    }
}

pub(super) struct Hits {
    pub domains: HashMap<usize, Positions>,
    pub count: u64,
    pub outside: u64,
}

/// Positions within the declaration of a group’s own physical block. An included
/// declaration contributes the same positions at each placement plus its member offset.
#[derive(Default)]
pub(super) struct RelativePositions(Mutex<HashMap<usize, Option<Arc<[(u64, u64)]>>>>);

impl RelativePositions {
    pub(super) fn in_placement(
        &self,
        group: &MergedGroup,
        group_index: usize,
        placement: &Placement,
        candidates: &DomainCandidates<'_>,
        index: &PosIndex<'_>,
        renderer: &Renderer,
        keep_positions: bool,
        probes: &mut u64,
    ) -> Result<Option<Hits>> {
        let prefix = placement.prefix.as_str();
        // A narrower selected scope can split the group between placements.
        if prefix.is_empty() || candidates.has_descendant(prefix) {
            return Ok(None);
        }
        let count: u64 = group.runs.iter().map(|&(a, b)| u64::from(b - a) + 1).sum();
        let mut hits = Hits {
            count,
            outside: count,
            domains: HashMap::new(),
        };
        let mut matches = Vec::new();
        let mut cache = self.0.lock().unwrap();
        for &(_, d) in candidates.in_scope(prefix, &mut matches) {
            let Some(parent) = index.resolve_parent(d, prefix) else {
                return Ok(None);
            };
            if parent.skip != prefix.len() || index.set.decls[parent.decl].term != placement.term {
                return Ok(None);
            }
            let positions = match cache.entry(parent.decl) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let mut positions = Vec::new();
                    for &(lo, hi) in &group.runs {
                        for site in lo..=hi {
                            let path = renderer.path_from(
                                placement.term,
                                u64::from(site),
                                Some(&group.name),
                            );
                            *probes += 1;
                            if let Some(pos) = index.position_in(parent.decl, &path)? {
                                positions.push(u64::try_from(pos)?);
                            }
                        }
                    }
                    let uniform = positions.is_empty() || positions.len() as u64 == count;
                    entry.insert(uniform.then(|| Arc::from(from_positions(positions))))
                }
            };
            let Some(positions) = positions else {
                return Ok(None);
            };
            let Some(&(_, end)) = positions.last() else {
                continue;
            };
            hits.outside = 0;
            let placed = if keep_positions {
                // The sorted ranges share an offset. Their last end bounds all additions.
                let before = u64::try_from(parent.before)?;
                u64::try_from(u128::from(before) + u128::from(end))?;
                Positions::Placed {
                    key: (placement.term, group_index, parent.decl),
                    before,
                    relative: Arc::clone(positions),
                }
            } else {
                Positions::Absolute(Vec::new())
            };
            // Multiple bounds on this domain describe the same placement and ordinals.
            hits.domains.insert(d, placed);
        }
        Ok(Some(hits))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placed(group: usize, decl: usize, before: u64, ranges: &[(u64, u64)]) -> Positions {
        Positions::Placed {
            key: (TermKey(7), group, decl),
            before,
            relative: Arc::from(ranges),
        }
    }

    #[test]
    fn repeated_part_unions_preserve_placement_and_declaration_offsets() {
        let mut unions = PartUnions::default();
        for before in [100, 300] {
            let members = (0..4)
                .map(|i| placed(i as usize, 0, before, &[(i, i), (4 + i, 4 + i)]))
                .collect();
            assert_eq!(unions.member_ranges(members), [(before, before + 7)]);
        }
        let members = |decl, before, ranges: &[(u64, u64)]| {
            vec![
                placed(0, 1, 50, &[(0, 0), (2, 2)]),
                placed(1, decl, before, ranges),
            ]
        };
        assert_eq!(unions.member_ranges(members(2, 50, &[(1, 1)])), [(50, 52)]);
        assert_eq!(
            unions.member_ranges(members(3, 50, &[(3, 3)])),
            [(50, 50), (52, 53)]
        );
        assert_eq!(
            unions.member_ranges(members(2, 51, &[(1, 1)])),
            [(50, 50), (52, 52)]
        );
        assert_eq!(
            unions.member_ranges(vec![
                Positions::Absolute(vec![(52, 52)]),
                placed(2, 3, 50, &[(0, 1)])
            ]),
            [(50, 52)]
        );
    }
}
