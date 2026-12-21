//! Ordered adjacency and tied axes for one cable-unit assignment pass.

use std::ops::Index;

pub(super) struct Adjacency {
    offsets: Vec<usize>,
    values: Vec<usize>,
}

impl Adjacency {
    pub(super) fn new(
        families: usize,
        edges: impl DoubleEndedIterator<Item = (usize, usize)> + Clone,
    ) -> Self {
        let mut offsets = vec![0; families + 1];
        for (family, _) in edges.clone() {
            offsets[family] += 1;
        }
        let mut count = 0;
        for end in &mut offsets[..families] {
            count += *end;
            *end = count;
        }
        let mut values = vec![0; count];
        // Fill each list backwards so forward iteration has the exact
        // encounter order of the original per-family appends.
        for (family, value) in edges.rev() {
            offsets[family] -= 1;
            values[offsets[family]] = value;
        }
        offsets[families] = count;
        Self { offsets, values }
    }
}

impl Index<usize> for Adjacency {
    type Output = [usize];

    fn index(&self, family: usize) -> &Self::Output {
        &self.values[self.offsets[family]..self.offsets[family + 1]]
    }
}

pub(super) struct TiedAxes {
    offsets: Vec<usize>,
    axes: Vec<bool>,
}

impl TiedAxes {
    pub(super) fn new(families: usize) -> Self {
        let mut offsets = Vec::with_capacity(families.saturating_add(1));
        offsets.push(0);
        Self {
            offsets,
            axes: Vec::new(),
        }
    }

    pub(super) fn push(&mut self, axes: &[bool]) {
        self.axes.extend_from_slice(axes);
        self.offsets.push(self.axes.len());
    }
}

impl Index<usize> for TiedAxes {
    type Output = [bool];

    fn index(&self, family: usize) -> &Self::Output {
        &self.axes[self.offsets[family]..self.offsets[family + 1]]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adjacency_preserves_encounter_order_duplicates_and_empty_families() {
        let adjacency = Adjacency::new(
            5,
            [(2, 8), (0, 2), (2, 7), (4, 3), (0, 1), (2, 8)].into_iter(),
        );
        assert_eq!(&adjacency[0], &[2, 1]);
        assert!(adjacency[1].is_empty());
        assert_eq!(&adjacency[2], &[8, 7, 8]);
        assert!(adjacency[3].is_empty());
        assert_eq!(&adjacency[4], &[3]);
        let mut tied = TiedAxes::new(3);
        tied.push(&[true, false]);
        tied.push(&[]);
        tied.push(&[false, true, true]);
        assert_eq!(&tied[0], &[true, false]);
        assert!(tied[1].is_empty());
        assert_eq!(&tied[2], &[false, true, true]);
    }
}
