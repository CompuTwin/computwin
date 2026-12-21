//! Borrow fixed coordinates from storage without allocating widened paths.

use super::affine_points::PointColumn;

pub(super) const STACK_PATH: usize = 16;
const BLOCK_COORDINATES: usize = 1 << 18;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Width {
    Short,
    Medium,
    Wide,
}

/// Store the width in the low bits of the virtual coordinate offset without
/// growing each record. Each block starts at a multiple of its virtual stride.
#[derive(Clone, Copy, Debug)]
pub(super) struct Offset(usize);

impl Offset {
    fn new(first: usize, width: Width) -> Self {
        let tag = match width {
            Width::Short => 0,
            Width::Medium => 1,
            Width::Wide => 2,
        };
        Self(
            first
                .checked_mul(4)
                .expect("a vector offset fits below its byte bound")
                | tag,
        )
    }

    fn parts(self) -> (usize, Width) {
        let width = match self.0 & 3 {
            0 => Width::Short,
            1 => Width::Medium,
            2 => Width::Wide,
            _ => unreachable!("invalid coordinate width"),
        };
        (self.0 >> 2, width)
    }
}

#[derive(Default)]
pub(super) struct Bases {
    short: Blocks<i16, BLOCK_COORDINATES>,
    medium: Blocks<i32, BLOCK_COORDINATES>,
    wide: Blocks<i64, BLOCK_COORDINATES>,
}

/// Each record occupies one block. Only the first block grows, which keeps
/// small arenas small. Later allocations do not move earlier coordinates.
struct Blocks<T, const STRIDE: usize> {
    blocks: Vec<Block<T>>,
    len: usize,
}

struct Block<T> {
    values: Vec<T>,
    records: usize,
}

impl<T, const STRIDE: usize> Default for Blocks<T, STRIDE> {
    fn default() -> Self {
        Self {
            blocks: Vec::new(),
            len: 0,
        }
    }
}

impl<T, const STRIDE: usize> Blocks<T, STRIDE> {
    fn push(&mut self, count: usize, values: impl Iterator<Item = T>) -> usize {
        debug_assert!(count != 0);
        let fits = self.blocks.last().is_some_and(|block| {
            count <= STRIDE.saturating_sub(block.values.len()) && block.values.len() <= STRIDE
        });
        if !fits {
            // An oversized record gets a dedicated allocation. No future row
            // can append to an oversized block.
            let capacity = if self.blocks.is_empty() || count > STRIDE {
                count
            } else {
                STRIDE
            };
            self.blocks.push(Block {
                values: Vec::with_capacity(capacity),
                records: 0,
            });
        }
        let index = self.blocks.len() - 1;
        let block = &mut self.blocks[index];
        let first = block.values.len();
        let needed = first + count;
        if needed > block.values.capacity() {
            let capacity = needed.next_power_of_two().min(STRIDE);
            block.values.reserve_exact(capacity - first);
        }
        block.values.extend(values);
        block.records += 1;
        debug_assert_eq!(block.values.len(), needed);
        self.len += count;
        index
            .checked_mul(STRIDE)
            .and_then(|start| start.checked_add(first))
            .expect("a coordinate block offset fits in memory")
    }

    fn row(&self, offset: usize, count: usize) -> &[T] {
        let block = &self.blocks[offset / STRIDE].values;
        let first = offset % STRIDE;
        &block[first..first + count]
    }

    fn release(&mut self, offset: usize) {
        let block = &mut self.blocks[offset / STRIDE];
        block.records -= 1;
        if block.records == 0 {
            self.len -= block.values.len();
            block.values = Vec::new();
        }
    }

    fn storage_bytes(&self) -> usize {
        self.blocks
            .iter()
            .map(|block| block.values.capacity() * std::mem::size_of::<T>())
            .sum::<usize>()
            + self.blocks.capacity() * std::mem::size_of::<Block<T>>()
    }
}

#[derive(Clone, Copy, Debug)]
pub(in crate::term_graph) enum Coordinates<'a> {
    Short(&'a [i16]),
    Medium(&'a [i32]),
    Wide(&'a [i64]),
    AliasedShort(&'a [i16], &'a [u8]),
    AliasedMedium(&'a [i32], &'a [u8]),
    AffinePoint(&'a [PointColumn], u8),
}

impl PartialEq for Coordinates<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.compare(*other).is_eq()
    }
}

impl Eq for Coordinates<'_> {}

impl Bases {
    pub(super) fn push(
        &mut self,
        width: Width,
        count: usize,
        values: impl Iterator<Item = i64>,
    ) -> Offset {
        let first = match width {
            Width::Short => self
                .short
                .push(count, values.map(|value| i16::try_from(value).unwrap())),
            Width::Medium => self
                .medium
                .push(count, values.map(|value| i32::try_from(value).unwrap())),
            Width::Wide => self.wide.push(count, values),
        };
        Offset::new(first, width)
    }

    pub(super) fn row(&self, offset: Offset, columns: usize) -> Coordinates<'_> {
        let (first, width) = offset.parts();
        match width {
            Width::Short => Coordinates::Short(self.short.row(first, columns)),
            Width::Medium => Coordinates::Medium(self.medium.row(first, columns)),
            Width::Wide => Coordinates::Wide(self.wide.row(first, columns)),
        }
    }

    pub(super) fn release(&mut self, offset: Offset) {
        let (first, width) = offset.parts();
        match width {
            Width::Short => self.short.release(first),
            Width::Medium => self.medium.release(first),
            Width::Wide => self.wide.release(first),
        }
    }

    pub(super) fn coordinate_counts(&self) -> [usize; 3] {
        [self.short.len, self.medium.len, self.wide.len]
    }

    pub(super) fn storage_bytes(&self) -> usize {
        self.short.storage_bytes() + self.medium.storage_bytes() + self.wide.storage_bytes()
    }
}

impl Width {
    pub(super) fn include(self, value: i64) -> Self {
        if self == Self::Wide || i32::try_from(value).is_err() {
            Self::Wide
        } else if self == Self::Medium || i16::try_from(value).is_err() {
            Self::Medium
        } else {
            Self::Short
        }
    }
}

impl<'a> Coordinates<'a> {
    pub(in crate::term_graph) fn len(self) -> usize {
        match self {
            Self::Short(values) => values.len(),
            Self::Medium(values) => values.len(),
            Self::Wide(values) => values.len(),
            Self::AliasedShort(_, columns) | Self::AliasedMedium(_, columns) => columns.len(),
            Self::AffinePoint(columns, _) => columns.len(),
        }
    }

    pub(in crate::term_graph) fn get(self, index: usize) -> i64 {
        match self {
            Self::Short(values) => i64::from(values[index]),
            Self::Medium(values) => i64::from(values[index]),
            Self::Wide(values) => values[index],
            Self::AliasedShort(values, columns) => i64::from(values[usize::from(columns[index])]),
            Self::AliasedMedium(values, columns) => i64::from(values[usize::from(columns[index])]),
            Self::AffinePoint(columns, ordinal) => columns[index].at(ordinal),
        }
    }

    pub(in crate::term_graph::chains) fn point_block_bounds(
        self,
        index: usize,
    ) -> Option<(i64, i64)> {
        let Self::AffinePoint(columns, _) = self else {
            return None;
        };
        Some(columns[index].bounds())
    }

    pub(in crate::term_graph) fn iter(
        self,
    ) -> impl ExactSizeIterator<Item = i64> + DoubleEndedIterator + 'a {
        (0..self.len()).map(move |index| self.get(index))
    }

    pub(in crate::term_graph) fn compare(self, other: Self) -> std::cmp::Ordering {
        match (self, other) {
            (Self::Short(a), Self::Short(b)) => a.cmp(b),
            (Self::Medium(a), Self::Medium(b)) => a.cmp(b),
            (Self::Wide(a), Self::Wide(b)) => a.cmp(b),
            _ => self.iter().cmp(other.iter()),
        }
    }

    pub(in crate::term_graph) fn to_vec(self) -> Vec<i64> {
        self.iter().collect()
    }

    pub(in crate::term_graph) fn with_key<T>(self, read: impl FnOnce(&[i64]) -> T) -> T {
        if let Self::Wide(values) = self {
            return read(values);
        }
        read(self.key(&mut [0; STACK_PATH]))
    }

    pub(super) fn aliased(self, columns: &'a [u8]) -> Self {
        match self {
            Self::Short(values) => Self::AliasedShort(values, columns),
            Self::Medium(values) => Self::AliasedMedium(values, columns),
            _ => unreachable!("only native narrow storage has alias recipes"),
        }
    }

    pub(super) fn width(self) -> Width {
        match self {
            Self::Short(_) | Self::AliasedShort(..) => Width::Short,
            Self::Medium(_) | Self::AliasedMedium(..) | Self::AffinePoint(..) => Width::Medium,
            Self::Wide(_) => Width::Wide,
        }
    }

    pub(super) fn split_at(self, index: usize) -> (Self, Self) {
        match self {
            Self::Short(values) => {
                let (left, right) = values.split_at(index);
                (Self::Short(left), Self::Short(right))
            }
            Self::Medium(values) => {
                let (left, right) = values.split_at(index);
                (Self::Medium(left), Self::Medium(right))
            }
            Self::Wide(values) => {
                let (left, right) = values.split_at(index);
                (Self::Wide(left), Self::Wide(right))
            }
            Self::AliasedShort(values, columns) => {
                let (left, right) = columns.split_at(index);
                (
                    Self::AliasedShort(values, left),
                    Self::AliasedShort(values, right),
                )
            }
            Self::AliasedMedium(values, columns) => {
                let (left, right) = columns.split_at(index);
                (
                    Self::AliasedMedium(values, left),
                    Self::AliasedMedium(values, right),
                )
            }
            Self::AffinePoint(columns, ordinal) => {
                let (left, right) = columns.split_at(index);
                (
                    Self::AffinePoint(left, ordinal),
                    Self::AffinePoint(right, ordinal),
                )
            }
        }
    }

    /// Ordered owner lookups need contiguous i64 keys. Packed cable paths
    /// fit the caller's buffer. Full-width paths borrow the original slice.
    pub(in crate::term_graph) fn key<'b>(
        &'b self,
        scratch: &'b mut [i64; STACK_PATH],
    ) -> &'b [i64] {
        if let Self::Wide(values) = self {
            return values;
        }
        let values = &mut scratch[..self.len()];
        for (slot, value) in values.iter_mut().zip(self.iter()) {
            *slot = value;
        }
        values
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_rows_borrow_contiguous_blocks_across_growth_and_oversized_records() {
        let mut blocks = Blocks::<i64, 16>::default();
        let mut offsets = Vec::new();
        let count = [2, 3, 10, 4, 31, 6, 10, 9, 16];
        let mut start = -40;
        let mut stable = None;
        for (row, count) in count.into_iter().enumerate() {
            let next = start + count as i64;
            let offset = blocks.push(count, start..next);
            if row == 2 {
                stable = Some(blocks.row(offset, count).as_ptr());
            }
            offsets.push((offset, count, start));
            start = next;
        }
        for &(offset, count, start) in &offsets {
            assert!(blocks
                .row(offset, count)
                .iter()
                .copied()
                .eq(start..start + count as i64));
        }
        assert_eq!(
            blocks.row(offsets[2].0, offsets[2].1).as_ptr(),
            stable.unwrap()
        );
        assert!(blocks
            .blocks
            .iter()
            .any(|block| block.values.len() == 31 && block.values.capacity() == 31));
    }

    #[test]
    fn a_coordinate_block_is_released_after_its_last_route() {
        let mut blocks = Blocks::<i64, 32>::default();
        let first = blocks.push(8, 0i64..8);
        let second = blocks.push(8, 100i64..108);
        let third = blocks.push(20, 200i64..220);
        let all = blocks.storage_bytes();
        blocks.release(first);
        assert_eq!(blocks.storage_bytes(), all);
        assert_eq!(blocks.row(second, 8), &(100i64..108).collect::<Vec<_>>());
        blocks.release(second);
        assert!(blocks.storage_bytes() < all);
        assert_eq!(blocks.len, 20);
        assert_eq!(blocks.row(third, 20), &(200i64..220).collect::<Vec<_>>());
        blocks.release(third);
        assert_eq!(blocks.len, 0);
        let reused = blocks.push(2, [-4, 7].into_iter());
        assert_eq!(blocks.row(reused, 2), &[-4, 7]);
    }

    #[test]
    fn fixed_width_chunks_bound_capacity_for_the_full_route_shape() {
        let mut chunks = Blocks::<i16, 4096>::default();
        let mut old = Vec::<i16>::new();
        const COLUMNS: usize = 34;
        let count = 4097;
        for _ in 0..count {
            chunks.push(COLUMNS, std::iter::repeat_n(7, COLUMNS));
            old.extend(std::iter::repeat_n(7, COLUMNS));
        }
        let live = count * COLUMNS * size_of::<i16>();
        assert!(chunks.storage_bytes() < live + 2 * 4096 * size_of::<i16>());
        assert!(old.capacity() * size_of::<i16>() > 17 * chunks.storage_bytes() / 10);
        eprintln!(
            "fixed-width bounded model: {live} B live, {} B chunks, {} B growing Vec",
            chunks.storage_bytes(),
            old.capacity() * size_of::<i16>()
        );

        let fixed_count = 4_055_040usize;
        let rows_per_block = BLOCK_COORDINATES / COLUMNS;
        let blocks = fixed_count.div_ceil(rows_per_block);
        let payload = blocks * BLOCK_COORDINATES * size_of::<i16>();
        // The archived stage's 402,653,184 buffer bytes include two
        // 4,194,304-record journals (two usize + one usize per record).
        let observed_coordinates = 402_653_184 - 4_194_304 * 3 * 8;
        assert!(
            payload - fixed_count * COLUMNS * size_of::<i16>()
                <= 2 * BLOCK_COORDINATES * size_of::<i16>()
        );
        eprintln!("fixed-width full profile geometry: {fixed_count} rows x {COLUMNS} columns, {blocks} blocks, {payload} B chunk capacity vs {observed_coordinates} B archived coordinate capacity");
    }

    #[test]
    fn widths_interleave_without_widening_existing_records() {
        let mut bases = Bases::default();
        let narrow = [i64::from(i16::MIN), 0, i64::from(i16::MAX)];
        let medium = [i64::from(i32::MIN), -1, i64::from(i32::MAX)];
        let wide = [i64::MIN, 1, i64::MAX];
        let mut retained = Vec::new();
        for values in [narrow, medium, wide, narrow] {
            let width = values.into_iter().fold(Width::Short, Width::include);
            retained.push((
                width,
                bases.push(width, values.len(), values.into_iter()),
                values,
            ));
        }
        assert_eq!(
            retained
                .iter()
                .map(|(width, _, _)| *width)
                .collect::<Vec<_>>(),
            [Width::Short, Width::Medium, Width::Wide, Width::Short]
        );
        let mut scratch = [0; STACK_PATH];
        for (width, first, expected) in retained {
            assert_eq!(first.parts().1, width);
            let row = bases.row(first, expected.len());
            assert_eq!(row.iter().collect::<Vec<_>>(), expected);
            assert_eq!(row.key(&mut scratch), &expected);
            assert_eq!(row.split_at(1).1.iter().collect::<Vec<_>>(), &expected[1..]);
        }
    }
}
