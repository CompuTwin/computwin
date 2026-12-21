use super::{PanelEnd, PanelIntersection};
use std::borrow::Cow;
use std::num::NonZeroU64;

struct InlinePair {
    order: [u32; 2],
    slots: NonZeroU64,
}

struct WidePair {
    order: [usize; 2],
    intersection: Option<PanelIntersection>,
}

enum Storage {
    Inline(InlinePair),
    Wide(Box<WidePair>),
}

/// A canonical pair of original end ordinals and its exact intersection.
/// Short ordinals and small slot tuples keep each candidate in two words.
pub(super) struct PanelPair(Storage);

impl PanelPair {
    pub(super) fn new(
        left: PanelEnd,
        right: PanelEnd,
        intersection: Option<PanelIntersection>,
    ) -> Self {
        let order = [left, right].map(|(family, side)| {
            debug_assert!(side < 2 && family <= usize::MAX / 2);
            (family << 1) | side
        });
        if let (Ok(left), Ok(right), Some(slots)) = (
            u32::try_from(order[0]),
            u32::try_from(order[1]),
            encode(intersection.as_ref()),
        ) {
            return Self(Storage::Inline(InlinePair {
                order: [left, right],
                slots,
            }));
        }
        Self(Storage::Wide(Box::new(WidePair {
            order,
            intersection,
        })))
    }

    pub(super) fn order(&self) -> [usize; 2] {
        match &self.0 {
            Storage::Inline(row) => row.order.map(|end| end as usize),
            Storage::Wide(row) => row.order,
        }
    }

    pub(super) fn ends(&self) -> [PanelEnd; 2] {
        self.order().map(|end| (end >> 1, end & 1))
    }

    pub(super) fn intersection(&self) -> Option<Cow<'_, PanelIntersection>> {
        match &self.0 {
            Storage::Inline(row) => decode(row.slots).map(Cow::Owned),
            Storage::Wide(row) => row.intersection.as_ref().map(Cow::Borrowed),
        }
    }

    pub(super) fn is_inline(&self) -> bool {
        matches!(self.0, Storage::Inline(_))
    }
}

const TAG_SHIFT: u32 = 62;
const SINGLE_BITS: u32 = 56;
const MULTI_BITS: u32 = 46;
const POINT: NonZeroU64 = NonZeroU64::MIN;

fn encode(intersection: Option<&PanelIntersection>) -> Option<NonZeroU64> {
    let value = match intersection {
        None => return Some(POINT),
        Some(PanelIntersection::Slot { axis, index }) => {
            if *axis >= 64 || *index >> SINGLE_BITS != 0 {
                return None;
            }
            (1 << TAG_SHIFT) | ((*axis as u64) << SINGLE_BITS) | index
        }
        Some(PanelIntersection::PackedSlots { axes, values }) => {
            if u16::try_from(*axes).is_err() {
                return None;
            }
            let count = axes.count_ones();
            debug_assert!(count > 1);
            let mut compact = 0;
            for index in 0..count {
                let slot = extract(*values, u64::BITS / count, index);
                let width = MULTI_BITS / count;
                if slot >> width != 0 {
                    return None;
                }
                compact |= slot << (index * width);
            }
            (2 << TAG_SHIFT) | (axes << MULTI_BITS) | compact
        }
        Some(PanelIntersection::Slots(_) | PanelIntersection::Range(_)) => return None,
    };
    NonZeroU64::new(value)
}

fn decode(slots: NonZeroU64) -> Option<PanelIntersection> {
    let code = slots.get();
    match code >> TAG_SHIFT {
        0 => None,
        1 => Some(PanelIntersection::Slot {
            axis: (code >> SINGLE_BITS & 63) as usize,
            index: extract(code, SINGLE_BITS, 0),
        }),
        2 => {
            let axes = extract(code >> MULTI_BITS, u16::BITS, 0);
            let count = axes.count_ones();
            let values = (0..count).fold(0, |values, index| {
                values | (extract(code, MULTI_BITS / count, index) << (index * (u64::BITS / count)))
            });
            Some(PanelIntersection::PackedSlots { axes, values })
        }
        _ => unreachable!("a panel pair uses one of three exact slot encodings"),
    }
}

fn extract(value: u64, width: u32, index: u32) -> u64 {
    value >> (index * width) & ((1 << width) - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_pairs_keep_order_all_slots_and_wide_fallbacks() {
        assert!(std::mem::size_of::<PanelPair>() <= 16);
        let wanted = [
            (vec![0, 0, 0], true),
            (vec![0, 1 << 55, 0], true),
            (vec![0, 1 << 56, 0], false),
            (vec![3, 31, 0, 0, 65], true),
            (vec![1 << 31, 1, 0, 0, 0], false),
            (vec![4; 18], false),
        ];
        for (slots, fits) in wanted {
            let hit = PanelIntersection::inline_slots(slots.iter().copied())
                .unwrap_or_else(|| PanelIntersection::Slots(slots.as_slice().into()));
            let pair = PanelPair::new((84, 1), (97, 0), Some(hit));
            assert_eq!(pair.order(), [169, 194]);
            assert_eq!(pair.ends(), [(84, 1), (97, 0)]);
            assert_eq!(pair.is_inline(), fits);
            let hit = pair.intersection().unwrap();
            assert!((0..slots.len()).map(|i| hit.slot(i).unwrap()).eq(slots));
        }
        let point = PanelPair::new((1, 0), (8, 1), None);
        assert!(point.is_inline());
        assert!(point.intersection().is_none());
        if let Ok(ordinal) = usize::try_from(u64::from(u32::MAX) + 1) {
            let wide = PanelPair::new((1, 0), (ordinal, 1), None);
            assert!(!wide.is_inline());
            assert_eq!(wide.ends(), [(1, 0), (ordinal, 1)]);
        }
    }
}
