use std::collections::BTreeMap;
use std::ops::Range;

use super::{BoundaryPort, SlotKind};

/// A child needs the union of its parents' requested terminals. Group the
/// intervals by path and slot kind until assigning the child's port ordinals.
#[derive(Default)]
pub(super) struct BoundaryDemand(BTreeMap<Vec<u32>, [Vec<Range<u32>>; 2]>);

impl BoundaryDemand {
    pub(super) fn insert(&mut self, path: &[u32], kind: SlotKind, mut span: Range<u32>) {
        if span.is_empty() {
            return;
        }
        let slots = self.0.entry(path.to_vec()).or_default();
        let ranges = match kind {
            SlotKind::Pin => &mut slots[0],
            SlotKind::Vertex => &mut slots[1],
        };
        let first = ranges.partition_point(|old| old.end < span.start);
        let last = ranges.partition_point(|old| old.start <= span.end);
        if first < last {
            span.start = span.start.min(ranges[first].start);
            span.end = span.end.max(ranges[last - 1].end);
        }
        ranges.splice(first..last, std::iter::once(span));
    }

    pub(super) fn into_ports(self) -> Vec<BoundaryPort> {
        let count = self.0.values().flatten().flatten().map(Range::len).sum();
        let mut ports = Vec::with_capacity(count);
        for (path, slots) in self.0 {
            // Preserve BoundaryPort ordering, including pins before vertices
            // at the same path and index.
            for (kind, ranges) in [SlotKind::Pin, SlotKind::Vertex].into_iter().zip(slots) {
                for index in ranges.into_iter().flatten() {
                    ports.push(BoundaryPort {
                        path: path.clone(),
                        slot: kind.at(index),
                    });
                }
            }
        }
        ports
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn interval_demand_matches_each_ordered_point_and_preserves_holes_and_slot_kinds() {
        let mut compact = BoundaryDemand::default();
        let mut points = BTreeSet::new();
        for (path, kind, span) in [
            (&[1, 0][..], SlotKind::Pin, 7..9),
            (&[1, 0], SlotKind::Pin, 2..4),
            (&[1, 0], SlotKind::Vertex, 3..8),
            (&[1], SlotKind::Pin, 4..7),
            (&[1, 0], SlotKind::Pin, 4..5),
            (&[1, 0], SlotKind::Pin, 8..12),
            (&[1, 0], SlotKind::Pin, 7..8),
            (&[], SlotKind::Pin, 0..1),
            (&[0, 5, 9, 3], SlotKind::Vertex, (u32::MAX - 2)..u32::MAX),
            (&[0], SlotKind::Pin, 4..4),
        ] {
            compact.insert(path, kind, span.clone());
            points.extend(span.map(|index| BoundaryPort {
                path: path.to_vec(),
                slot: kind.at(index),
            }));
        }
        assert_eq!(compact.0[&vec![1, 0]][0], [2..5, 7..12]);
        assert_eq!(compact.into_ports(), points.into_iter().collect::<Vec<_>>());
    }
}
