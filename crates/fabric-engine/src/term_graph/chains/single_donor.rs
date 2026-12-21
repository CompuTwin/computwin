//! Ordered arbitration for a donor whose incident families partition parallel fibers.
//! Coordinates are in the original donor, with its last axis varying along each fiber.

use super::{subtract_strided, visit_panel_remainder, ClaimedPanelSlots, PanelSlice, StridedBox};
use std::collections::BTreeMap;
use std::ops::Range;

#[derive(Clone, Copy, Debug)]
pub(super) struct LeftInterval {
    pub fiber: [u64; 2],
    pub start: u64,
    pub count: u64,
}

#[derive(Debug)]
pub(super) struct DonorPiece {
    pub donor: usize,
    pub local_slot: Option<u128>,
    pub first: u64,
    pub stride: u64,
    pub count: u64,
}

#[derive(Debug)]
pub(super) struct Winner {
    pub wave: usize,
    pub left: usize,
    pub pieces: Range<usize>,
}

#[derive(Debug, Default)]
pub(super) struct Schedule {
    pub donors: Vec<Vec<StridedBox>>,
    pub pieces: Vec<DonorPiece>,
    pub winners: Vec<Winner>,
}

struct Fiber {
    /// Disjoint intervals in coordinate order. A range minimum chooses the
    /// earliest original source even when geometry order and writer order differ.
    ranks: Vec<usize>,
    minima: Vec<usize>,
    points: Vec<usize>,
}

impl Fiber {
    fn new(mut ranks: Vec<usize>, length: u64, left: &[LeftInterval]) -> Option<Self> {
        ranks.sort_unstable_by_key(|&rank| left[rank].start);
        let mut cursor = 0;
        let mut points = Vec::new();
        for &rank in &ranks {
            let row = left[rank];
            if row.start != cursor || row.count == 0 {
                return None;
            }
            cursor = cursor.checked_add(row.count)?;
            if row.count == 1 {
                points.push(rank);
            }
        }
        if cursor != length {
            return None;
        }
        let n = ranks.len();
        let mut minima = vec![usize::MAX; n.checked_mul(2)?];
        minima[n..].copy_from_slice(&ranks);
        for i in (1..n).rev() {
            minima[i] = minima[2 * i].min(minima[2 * i + 1]);
        }
        Some(Self {
            ranks,
            minima,
            points,
        })
    }

    fn least(&self, window: Range<usize>) -> usize {
        let mut lo = self.ranks.len() + window.start;
        let mut hi = self.ranks.len() + window.end;
        let mut first = usize::MAX;
        while lo < hi {
            if lo % 2 == 1 {
                first = first.min(self.minima[lo]);
                lo += 1;
            }
            if hi % 2 == 1 {
                hi -= 1;
                first = first.min(self.minima[hi]);
            }
            lo /= 2;
            hi /= 2;
        }
        first
    }
}

fn intersection(row: LeftInterval, z: &Range<u64>) -> Range<u64> {
    row.start.max(z.start)..(row.start + row.count).min(z.end)
}

fn child_box(parent: &StridedBox, lo: &[u64], stride: &[u64], count: &[u64]) -> Option<StridedBox> {
    let mut child = StridedBox {
        origin: Vec::with_capacity(3),
        stride: Vec::with_capacity(3),
        count: count.to_vec(),
    };
    for i in 0..3 {
        child
            .origin
            .push(parent.origin[i].checked_add(parent.stride[i].checked_mul(lo[i])?)?);
        child.stride.push(parent.stride[i].checked_mul(stride[i])?);
    }
    Some(child)
}

fn participating_fibers<'a>(
    donor: &StridedBox,
    fibers: &'a BTreeMap<[u64; 2], Fiber>,
    z: &Range<u64>,
    left: &[LeftInterval],
) -> Vec<(&'a Fiber, Range<usize>)> {
    let first = [donor.origin[0], donor.origin[1]];
    let last = [0, 1].map(|i| first[i] + (donor.count[i] - 1) * donor.stride[i]);
    let mut windows = Vec::new();
    for (key, fiber) in fibers.range(first..=last) {
        if !(0..2).all(|i| {
            (first[i]..=last[i]).contains(&key[i]) && (key[i] - first[i]) % donor.stride[i] == 0
        }) {
            continue;
        }
        let lo = fiber
            .ranks
            .partition_point(|&i| left[i].start + left[i].count <= z.start);
        let hi = fiber.ranks.partition_point(|&i| left[i].start < z.end);
        if lo < hi {
            windows.push((fiber, lo..hi));
        }
    }
    windows
}

fn choose(
    order: usize,
    donor: &StridedBox,
    fibers: &BTreeMap<[u64; 2], Fiber>,
    left: &[LeftInterval],
    won: &mut Vec<(usize, DonorPiece)>,
    next: &mut Vec<StridedBox>,
) -> Option<()> {
    // A sparse last axis could split a source interval into several progressions.
    if donor.stride[2] != 1 {
        return None;
    }
    let z = donor.origin[2]..donor.origin[2].checked_add(donor.count[2])?;
    let windows = participating_fibers(donor, fibers, &z, left);
    let earliest = windows
        .iter()
        .map(|(fiber, window)| fiber.least(window.clone()))
        .min()?;
    let row = left[earliest];
    let hit = intersection(row, &z);
    let count = hit.end - hit.start;
    let local = |row: LeftInterval, first: u64| {
        [
            (row.fiber[0] - donor.origin[0]) / donor.stride[0],
            (row.fiber[1] - donor.origin[1]) / donor.stride[1],
            first - z.start,
        ]
    };
    if count > 1 {
        // A multi-slot claim excludes every other claim at this donor in this wave.
        won.push((
            earliest,
            DonorPiece {
                donor: order,
                local_slot: None,
                first: hit.start,
                stride: 1,
                count,
            },
        ));
        let taken = StridedBox {
            origin: local(row, hit.start).to_vec(),
            stride: vec![1; 3],
            count: vec![1, 1, count],
        };
        for piece in subtract_strided(&donor.count, &taken).ok()? {
            next.push(child_box(
                donor,
                &piece.origin,
                &piece.stride,
                &piece.count,
            )?);
        }
        return Some(());
    }

    let mut fixed = ClaimedPanelSlots::default();
    let mut take = |i: usize, first: u64| {
        let [x, y, z] = local(left[i], first).map(u128::from);
        let slot = x + u128::from(donor.count[0]) * (y + u128::from(donor.count[1]) * z);
        fixed.insert(slot);
        won.push((
            i,
            DonorPiece {
                donor: order,
                local_slot: Some(slot),
                first,
                stride: 1,
                count: 1,
            },
        ));
    };
    for (fiber, window) in windows {
        // Complete point families and the two clipped boundary intervals are
        // the only possible singleton intersections on a contiguous axis.
        let a = fiber.points.partition_point(|&i| left[i].start < z.start);
        let b = fiber.points.partition_point(|&i| left[i].start < z.end);
        for &i in &fiber.points[a..b] {
            take(i, left[i].start);
        }
        let boundary = [fiber.ranks[window.start], fiber.ranks[window.end - 1]];
        for (side, rank) in boundary.into_iter().enumerate() {
            if left[rank].count == 1 || (side == 1 && rank == boundary[0]) {
                continue;
            }
            let hit = intersection(left[rank], &z);
            if hit.end - hit.start == 1 {
                take(rank, hit.start);
            }
        }
    }
    visit_panel_remainder(&donor.count, &fixed, |part| {
        let b = match part {
            PanelSlice::Dense(lo, size) => child_box(donor, lo, &[1; 3], size),
            PanelSlice::Strided(p) => child_box(donor, &p.origin, &p.stride, &p.count),
        };
        next.push(b.ok_or_else(|| anyhow::anyhow!("donor coordinate overflow"))?);
        Ok(())
    })
    .ok()?;
    Some(())
}

/// Prove complete coverage before admitting a schedule. A partial source family
/// or an exclusive source shared between donor boxes needs the general matcher.
pub(super) fn schedule(dim: [u64; 3], left: &[LeftInterval]) -> Option<Schedule> {
    if dim.contains(&0) {
        return None;
    }
    dim.iter()
        .try_fold(1u128, |n, &d| n.checked_mul(d.into()))?;
    let mut by_fiber = BTreeMap::<_, Vec<_>>::new();
    for (rank, row) in left.iter().enumerate() {
        if row.fiber[0] >= dim[0] || row.fiber[1] >= dim[1] {
            return None;
        }
        by_fiber.entry(row.fiber).or_default().push(rank);
    }
    if by_fiber.len() as u128 != u128::from(dim[0]) * u128::from(dim[1]) {
        return None;
    }
    let fibers = by_fiber
        .into_iter()
        .map(|(k, rows)| Some((k, Fiber::new(rows, dim[2], left)?)))
        .collect::<Option<BTreeMap<_, _>>>()?;
    let mut donors = vec![StridedBox {
        origin: vec![0; 3],
        stride: vec![1; 3],
        count: dim.to_vec(),
    }];
    let mut schedule = Schedule::default();
    let mut seen = vec![false; left.len()];
    while !donors.is_empty() {
        let wave = schedule.donors.len() + 1;
        let mut won = Vec::new();
        let mut next = Vec::new();
        for (order, donor) in donors.iter().enumerate() {
            choose(order, donor, &fibers, left, &mut won, &mut next)?;
        }
        if won.is_empty() {
            return None;
        }
        won.sort_unstable_by_key(|(rank, p)| (*rank, p.donor));
        let mut iter = won.into_iter().peekable();
        while let Some((rank, first)) = iter.next() {
            let start = schedule.pieces.len();
            let mut offered = first.count;
            let mut exclusive = first.local_slot.is_none();
            schedule.pieces.push(first);
            while let Some((_, piece)) = iter.next_if(|(i, _)| *i == rank) {
                offered = offered.checked_add(piece.count)?;
                exclusive |= piece.local_slot.is_none();
                schedule.pieces.push(piece);
            }
            let end = schedule.pieces.len();
            if std::mem::replace(&mut seen[rank], true)
                || offered != left[rank].count
                || (exclusive && end - start != 1)
            {
                return None;
            }
            schedule.winners.push(Winner {
                wave,
                left: rank,
                pieces: start..end,
            });
        }
        schedule.donors.push(donors);
        donors = next;
    }
    (schedule.winners.len() == left.len()).then_some(schedule)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(x: u64, y: u64, start: u64, count: u64) -> LeftInterval {
        LeftInterval {
            fiber: [x, y],
            start,
            count,
        }
    }

    #[test]
    fn the_first_long_claim_owns_its_donor_until_the_next_wave() {
        let left = [span(0, 0, 1, 2), span(0, 0, 0, 1), span(1, 0, 0, 3)];
        let solved = schedule([2, 1, 3], &left).unwrap();
        let ranks: Vec<_> = solved.winners.iter().map(|w| (w.wave, w.left)).collect();
        assert_eq!(ranks, [(1, 0), (2, 1), (2, 2)]);
        let pieces = &solved.pieces[solved.winners[0].pieces.clone()];
        assert_eq!(
            (pieces[0].first, pieces[0].count, pieces[0].local_slot),
            (1, 2, None)
        );
        assert_eq!(solved.donors[1].len(), 2);
    }

    #[test]
    fn a_large_affine_extent_needs_only_one_piece() {
        let n = 1u64 << 50;
        let solved = schedule([1, 1, n], &[span(0, 0, 0, n)]).unwrap();
        assert_eq!(solved.pieces.len(), 1);
        let piece = &solved.pieces[0];
        assert_eq!(
            (piece.donor, piece.first, piece.stride, piece.count),
            (0, 0, 1, n)
        );
    }

    #[test]
    fn overlapping_and_incomplete_covers_decline() {
        assert!(schedule([1, 1, 3], &[span(0, 0, 0, 2), span(0, 0, 1, 2)]).is_none());
        assert!(schedule([1, 1, 3], &[span(0, 0, 1, 2)]).is_none());
    }

    #[test]
    fn partial_winners_across_donor_boxes_decline() {
        let left = [
            span(0, 0, 5, 1),
            span(0, 0, 0, 2),
            span(1, 0, 4, 1),
            span(1, 0, 5, 1),
            span(1, 0, 0, 4),
            span(0, 0, 2, 3),
        ];
        assert!(schedule([2, 1, 6], &left).is_none());
    }

    #[test]
    fn separated_singletons_share_the_original_wave_and_slot_order() {
        let left = [span(0, 0, 3, 1), span(0, 0, 0, 2), span(0, 0, 2, 1)];
        let solved = schedule([1, 1, 4], &left).unwrap();
        let order: Vec<_> = solved.winners.iter().map(|w| (w.wave, w.left)).collect();
        assert_eq!(order, [(1, 0), (1, 2), (2, 1)]);
        let slots: Vec<_> = solved.pieces.iter().map(|p| p.local_slot).collect();
        assert_eq!(slots, [Some(3), Some(2), None]);
    }
}
