//! Count pairs in member order. Each part keeps its own anchor and witness positions.
use super::{interval_pairs, Component, PartView, NONE};
use std::collections::{HashMap, HashSet};

type Pair = (u64, u64);
type Contribution = (usize, u64, Pair);

#[derive(Default)]
struct Class {
    members: Vec<(u64, u64)>,
    parts: Vec<(u64, usize)>,
    count: u64,
    same_anchor: u64,
    first_same: Option<Pair>,
}

pub(super) struct Classes {
    groups: Vec<Class>,
    leaders: HashMap<usize, usize>,
    pub part_pairs: u64,
}

impl Classes {
    /// Unambiguous walks via a common tight neighbor read only these rows.
    /// Other walks can depend on the identities of the two physical hubs.
    pub(super) fn from_neighborhoods(
        component: &Component,
        views: &[PartView<'_>],
        adjacent: &[Vec<u64>],
        tight: &[Vec<(u32, u64, u64)>],
        marked: &[Vec<u64>],
        outward: &[u32],
        inward: &[u32],
        ambiguous: &[bool],
    ) -> Option<Self> {
        let mut hubs = vec![0; component.hubs.len().div_ceil(64)];
        let mut anchors = HashSet::new();
        let mut shapes = HashMap::new();
        let mut masks = HashSet::new();
        let mut classes = Vec::with_capacity(views.len());
        for v in views {
            let i = v.anchor;
            let a = &component.anchors[i];
            if v.marked
                || ambiguous[i]
                || marked[i].iter().any(|&w| w != 0)
                || outward[i] == NONE
                || inward[i] == NONE
                || !anchors.insert(i)
            {
                return None;
            }
            hubs[a.hub as usize / 64] |= 1 << (a.hub % 64);
            let bounds = (&a.weight_tight, &a.hop_tight);
            masks.insert(bounds);
            let next = shapes.len();
            classes.push(
                *shapes
                    .entry((
                        bounds,
                        a.wmin?,
                        &tight[i],
                        outward[i],
                        inward[i],
                        v.part.chain,
                        v.weight,
                    ))
                    .or_insert(next),
            );
        }
        if shapes.len() == views.len() {
            return None;
        }
        let overlaps = |a: &[u64], b: &[u64]| a.iter().zip(b).any(|(x, y)| x & y != 0);
        if anchors.iter().any(|&i| overlaps(&adjacent[i], &hubs)) {
            return None;
        }
        let masks: Vec<_> = masks.into_iter().collect();
        for (i, (weight, hops)) in masks.iter().enumerate() {
            if masks[i..]
                .iter()
                .any(|(w, h)| !overlaps(weight, w) || !overlaps(hops, h))
            {
                return None;
            }
        }
        Self::from_parts(
            views
                .iter()
                .map(|v| v.part.intervals.as_slice())
                .zip(classes),
        )
    }

    fn from_parts<'a>(parts: impl Iterator<Item = (&'a [(u64, u64)], usize)>) -> Option<Self> {
        let mut groups = Vec::<Class>::new();
        let (mut starts, mut ends) = (Vec::new(), Vec::new());
        let mut members = 0u128;
        for (part, (positions, class)) in parts.enumerate() {
            let start = positions.first()?.0;
            starts.push(start);
            ends.push(positions.last()?.1);
            if class == groups.len() {
                groups.push(Class::default());
            }
            let group = &mut groups[class];
            group.members.extend_from_slice(positions);
            group.parts.push((start, part));
            let count = positions.iter().map(|&(a, b)| b - a + 1).sum::<u64>();
            members += u128::from(count);
            // Preserve the existing tally when the combined count cannot fit in one row.
            if members.checked_mul(members.saturating_sub(1))? / 2 > u128::from(u64::MAX) {
                return None;
            }
            group.count += count;
            if let Some((n, first)) = interval_pairs(positions, positions, true) {
                group.same_anchor += n;
                group.first_same = Some(group.first_same.map_or(first, |prior| prior.min(first)));
            }
        }
        ends.sort_unstable();
        // A pair of parts contributes in this direction iff its first member precedes the other's last.
        let part_pairs = starts
            .into_iter()
            .map(|start| (ends.len() - ends.partition_point(|&end| end <= start)) as u64)
            .sum();
        let mut leaders = HashMap::new();
        for (i, group) in groups.iter_mut().enumerate() {
            group.parts.sort_unstable();
            group.members.sort_unstable();
            leaders.insert(group.parts[0].1, i);
        }
        Some(Self {
            groups,
            leaders,
            part_pairs,
        })
    }

    pub(super) fn from(&self, part: usize) -> Vec<Contribution> {
        let Some(&i) = self.leaders.get(&part) else {
            return Vec::new();
        };
        let group = &self.groups[i];
        let mut row = Vec::new();
        if let Some(first) = group.first_same {
            row.push((part, group.same_anchor, first));
        }
        if let [a, b, ..] = group.parts.as_slice() {
            let total = (u128::from(group.count) * u128::from(group.count - 1) / 2) as u64;
            row.push((b.1, total - group.same_anchor, (a.0, b.0)));
        }
        for (j, other) in self.groups.iter().enumerate() {
            if i != j {
                if let Some((n, first)) = interval_pairs(&group.members, &other.members, false) {
                    row.push((other.parts[0].1, n, first));
                }
            }
        }
        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn grouped_counts_and_first_witnesses_follow_interleaved_physical_members() {
        for encoding in 0..3usize.pow(6) {
            let members: Vec<_> = (0..6).map(|at| encoding / 3usize.pow(at) % 3).collect();
            let mut positions = vec![Vec::new(); 3];
            for (at, &part) in members.iter().enumerate() {
                positions[part].push((at as u64, at as u64));
            }
            // Alternate grouping the first two, last two, or all three parts.
            for labels in [[0, 0, 1], [0, 1, 1], [0, 0, 0]] {
                let used: Vec<_> = (0..3).filter(|&p| !positions[p].is_empty()).collect();
                let mut ids = HashMap::new();
                let grouped = Classes::from_parts(used.iter().map(|&part| {
                    let next = ids.len();
                    (
                        positions[part].as_slice(),
                        *ids.entry(labels[part]).or_insert(next),
                    )
                }))
                .unwrap();
                let mut expected = BTreeMap::new();
                let mut part_pairs = HashSet::new();
                for (a, &first) in members.iter().enumerate() {
                    for (b, &second) in members.iter().enumerate().skip(a + 1) {
                        part_pairs.insert((first, second));
                        let key = (labels[first], labels[second], first == second);
                        let entry = expected.entry(key).or_insert((0, (a as u64, b as u64)));
                        entry.0 += 1;
                    }
                }
                let mut actual = BTreeMap::new();
                for (i, &first) in used.iter().enumerate() {
                    for (j, n, witness) in grouped.from(i) {
                        let key = (labels[first], labels[used[j]], i == j);
                        assert!(actual.insert(key, (n, witness)).is_none());
                    }
                }
                assert_eq!(grouped.part_pairs, part_pairs.len() as u64);
                assert_eq!(actual, expected);
            }
        }
    }
}
