//! Ordered point-owner paths.

use std::collections::BTreeMap;
use std::ops::Bound::Included;

const COORDINATE_BITS: usize = i16::BITS as usize;
const MAX_DEPTH: usize = u128::BITS as usize / COORDINATE_BITS;

/// Signed short coordinates encode a fixed-depth path in lexicographic order.
/// A wider path converts the index back to the ordinary ordered representation.
#[derive(Default)]
pub(super) enum PointPaths {
    #[default]
    Empty,
    Short {
        depth: usize,
        keys: BTreeMap<u128, usize>,
    },
    Wide(BTreeMap<Vec<i64>, usize>),
}

impl PointPaths {
    pub(super) fn is_empty(&self) -> bool {
        matches!(self, Self::Empty)
    }

    pub(super) fn short_count(&self) -> usize {
        match self {
            Self::Short { keys, .. } => keys.len(),
            _ => 0,
        }
    }

    pub(super) fn get(&self, path: &[i64]) -> Option<usize> {
        match self {
            Self::Empty => None,
            Self::Short { depth, keys } if path.len() == *depth => {
                keys.get(&short_key(path)?).copied()
            }
            Self::Short { .. } => None,
            Self::Wide(keys) => keys.get(path).copied(),
        }
    }

    pub(super) fn insert(&mut self, path: impl AsRef<[i64]>, owner: usize) {
        let path = path.as_ref();
        match self {
            Self::Wide(keys) => {
                keys.insert(path.to_vec(), owner);
                return;
            }
            Self::Short { depth, keys } if *depth == path.len() => {
                if let Some(key) = short_key(path) {
                    keys.insert(key, owner);
                    return;
                }
            }
            Self::Empty => {
                if let Some(key) = short_key(path) {
                    *self = Self::Short {
                        depth: path.len(),
                        keys: BTreeMap::from([(key, owner)]),
                    };
                    return;
                }
            }
            Self::Short { .. } => {}
        }
        // Order and ownership of every earlier key carry through a fallback.
        let mut keys = BTreeMap::new();
        std::mem::take(self).into_ordered(|key, owner| {
            keys.insert(key, owner);
        });
        keys.insert(path.to_vec(), owner);
        *self = Self::Wide(keys);
    }

    pub(super) fn into_ordered(self, mut visit: impl FnMut(Vec<i64>, usize)) {
        match self {
            Self::Empty => {}
            Self::Short { depth, keys } => {
                for (key, owner) in keys {
                    let path = (0..depth)
                        .map(|column| short_coordinate(key, depth, column))
                        .collect();
                    visit(path, owner);
                }
            }
            Self::Wide(keys) => {
                for (path, owner) in keys {
                    visit(path, owner);
                }
            }
        }
    }

    pub(super) fn visit_rectangle(
        &self,
        mut lower: Vec<i64>,
        mut upper: Vec<i64>,
        mut visit: impl FnMut(usize),
    ) -> usize {
        match self {
            Self::Empty => 0,
            Self::Wide(keys) => visit_rectangle(keys, lower, &upper, |&owner| visit(owner)),
            Self::Short { depth, keys } => {
                debug_assert_eq!((lower.len(), upper.len()), (*depth, *depth));
                for (low, high) in lower.iter_mut().zip(&mut upper) {
                    *low = (*low).max(i64::from(i16::MIN));
                    *high = (*high).min(i64::from(i16::MAX));
                    if *low > *high {
                        return 0;
                    }
                }
                let stop = short_key(&upper).unwrap();
                rectangle(
                    lower,
                    &upper,
                    |start, _| keys.range(short_key(start).unwrap()..=stop),
                    |_| *depth,
                    |&key, column| short_coordinate(key, *depth, column),
                    |&owner| visit(owner),
                )
            }
        }
    }
}

fn short_key(path: &[i64]) -> Option<u128> {
    if path.len() > MAX_DEPTH {
        return None;
    }
    path.iter().try_fold(0, |key, &coordinate| {
        let signed = i16::try_from(coordinate).ok()?;
        Some((key << COORDINATE_BITS) | u128::from((signed as u16) ^ 0x8000))
    })
}

fn short_coordinate(key: u128, depth: usize, column: usize) -> i64 {
    let shift = COORDINATE_BITS * (depth - 1 - column);
    let biased = (key >> shift) as u16;
    i64::from((biased ^ 0x8000) as i16)
}

/// Visit exactly the keys inside a coordinate box. A lexicographic range
/// can include unrelated suffixes when an earlier coordinate varies.
pub(super) fn visit_rectangle<T>(
    index: &BTreeMap<Vec<i64>, T>,
    start: Vec<i64>,
    upper: &[i64],
    visit: impl FnMut(&T),
) -> usize {
    rectangle(
        start,
        upper,
        |start, upper| index.range::<[i64], _>((Included(start), Included(upper))),
        Vec::len,
        |key, column| key[column],
        visit,
    )
}

fn rectangle<K, V, I: Iterator<Item = (K, V)>>(
    mut start: Vec<i64>,
    upper: &[i64],
    mut range: impl FnMut(&[i64], &[i64]) -> I,
    dimensions: impl Fn(K) -> usize,
    coordinate: impl Fn(K, usize) -> i64,
    mut visit: impl FnMut(V),
) -> usize
where
    K: Copy,
{
    let lower = start.clone();
    let mut inspected = 0;
    'seek: loop {
        for (key, value) in range(&start, upper) {
            inspected += 1;
            let field = |column| coordinate(key, column);
            let outside =
                (0..dimensions(key)).find(|&i| field(i) < lower[i] || field(i) > upper[i]);
            if let Some(i) = outside {
                // Keep the longest valid prefix, then choose the first
                // allowed suffix that is strictly later than the missed key.
                let next = if field(i) < lower[i] {
                    (i, lower[i])
                } else if let Some(j) = (0..i).rev().find(|&j| field(j) < upper[j]) {
                    (j, field(j) + 1)
                } else {
                    break 'seek;
                };
                start.copy_from_slice(&lower);
                for (column, value) in start[..next.0].iter_mut().enumerate() {
                    *value = field(column);
                }
                start[next.0] = next.1;
                continue 'seek;
            }
            visit(value);
        }
        break;
    }
    inspected
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_keys_keep_path_order_rectangle_membership_and_wide_fallback() {
        let mut compact = PointPaths::default();
        let mut oracle = BTreeMap::new();
        for (index, path) in [[200, -25], [-4, 25], [-4, -25], [-30000, 32500]]
            .into_iter()
            .enumerate()
        {
            compact.insert(path, index);
            oracle.insert(path.to_vec(), index);
        }
        assert_eq!(compact.short_count(), oracle.len());
        for (path, &owner) in &oracle {
            assert_eq!(compact.get(path), Some(owner));
        }
        for (start, stop) in [
            ([-35000, -30], [35000, -1]),
            ([-4, -30], [-4, 30]),
            ([-40000, -2], [-33000, 30]),
            ([-50000, -50000], [50000, 50000]),
        ] {
            let mut held = Vec::new();
            compact.visit_rectangle(start.to_vec(), stop.to_vec(), |owner| held.push(owner));
            let expected: Vec<_> = oracle
                .iter()
                .filter(|(path, _)| (0..2).all(|i| (start[i]..=stop[i]).contains(&path[i])))
                .map(|(_, &owner)| owner)
                .collect();
            assert_eq!(held, expected);
        }
        compact.insert([-40000, 50], 17);
        oracle.insert(vec![-40000, 50], 17);
        assert_eq!(compact.short_count(), 0);
        assert_eq!(compact.get(&[-40000, 50]), Some(17));
        let mut rows = Vec::new();
        compact.into_ordered(|path, owner| rows.push((path, owner)));
        assert_eq!(rows, oracle.into_iter().collect::<Vec<_>>());
    }
}
