use super::{af, split, AffN, FamilyN, Result, Seg};
use fabric_model::affine::PreparedJoinKey;
use std::collections::HashMap;
use std::sync::OnceLock;

type Bounds = (i64, i64);

/// An end keeps this exact geometry until its route is consumed or sliced.
pub(super) struct PanelKeys {
    pub(super) raw: PreparedJoinKey,
    pub(super) opposite: Vec<PreparedJoinKey>,
}

pub(super) type PanelKeySlot = OnceLock<Box<PanelKeys>>;

const PIN_SHAPE_RANK: usize = 8;

#[derive(Hash, PartialEq, Eq)]
struct PinShape {
    rank: usize,
    dim: [u64; PIN_SHAPE_RANK],
    pin: [i64; PIN_SHAPE_RANK + 1],
}

impl PinShape {
    fn of(key: &FamilyN) -> Option<Self> {
        let rank = key.dim.len();
        if rank > PIN_SHAPE_RANK
            || key.origin.len() != rank
            || key.origin.iter().any(|&index| index != 0)
            || key.cols.iter().any(|col| col.coef.len() != rank)
        {
            return None;
        }
        let pin = key.cols.first()?;
        let mut shape = Self {
            rank,
            dim: [0; PIN_SHAPE_RANK],
            pin: [0; PIN_SHAPE_RANK + 1],
        };
        shape.dim[..rank].copy_from_slice(&key.dim);
        shape.pin[0] = pin.base;
        shape.pin[1..1 + rank].copy_from_slice(&pin.coef);
        Some(shape)
    }
}

struct PinPiece {
    origin: Vec<u64>,
    dim: Vec<u64>,
    pin: AffN,
}

/// Reuse exact pin splits among the repeated shapes in one placement group.
/// A cached piece holds local slot indices and the transformed pin. The
/// original placement columns are still evaluated at each piece's origin.
pub(super) struct PinSplits<'a> {
    table: &'a [Seg],
    shapes: HashMap<PinShape, Vec<PinPiece>>,
    pub(super) reused: usize,
}

impl<'a> PinSplits<'a> {
    pub(super) fn new(table: &'a [Seg]) -> Self {
        Self {
            table,
            shapes: HashMap::new(),
            reused: 0,
        }
    }

    pub(super) fn pieces(&mut self, key: &FamilyN) -> Result<Vec<FamilyN>> {
        const MAX_SHAPES: usize = 1024;
        const MAX_PIECES: usize = 16;
        let Some(shape) = PinShape::of(key) else {
            return Ok(split("panel join pin", key, self.table)?.0);
        };
        if let Some(pieces) = self.shapes.get(&shape) {
            self.reused += 1;
            return pieces
                .iter()
                .map(|piece| {
                    let mut cols = Vec::with_capacity(key.cols.len());
                    cols.push(piece.pin.clone());
                    for column in &key.cols[1..] {
                        cols.push(AffN {
                            base: af(column.at(&piece.origin))?,
                            coef: column.coef.clone(),
                        });
                    }
                    Ok(FamilyN {
                        origin: piece.origin.clone(),
                        dim: piece.dim.clone(),
                        cols,
                    })
                })
                .collect();
        }
        let (pieces, _) = split("panel join pin", key, self.table)?;
        if self.shapes.len() < MAX_SHAPES && pieces.len() <= MAX_PIECES {
            let reusable = pieces
                .iter()
                .map(|piece| PinPiece {
                    origin: piece.origin.clone(),
                    dim: piece.dim.clone(),
                    pin: piece.cols[0].clone(),
                })
                .collect();
            self.shapes.insert(shape, reusable);
        }
        Ok(pieces)
    }
}

/// A conservative pin filter for unchanged panel ends. A join needs a
/// mapped pin from one side to occur inside the other side's pin bounds.
pub(super) struct PinFrontier {
    active: Vec<Bounds>,
    mapped: Vec<Bounds>,
}

impl PinFrontier {
    pub(super) fn new(pins: impl Iterator<Item = Bounds>, table: &[Seg]) -> Self {
        let active = union(pins.collect());
        let mapped = union(
            active
                .iter()
                .flat_map(|&bounds| mapped_bounds(bounds, table))
                .collect(),
        );
        Self { active, mapped }
    }

    #[cfg(test)]
    pub(super) fn allows(&self, pin: &AffN, dim: &[u64], table: &[Seg]) -> bool {
        self.allows_bounds(pin.bounds(dim).ok().flatten(), table)
    }

    pub(super) fn allows_bounds(&self, bounds: Option<Bounds>, table: &[Seg]) -> bool {
        let Some(bounds) = bounds else {
            return true;
        };
        overlaps(&self.mapped, bounds)
            || mapped_bounds(bounds, table).any(|mapped| overlaps(&self.active, mapped))
    }
}

fn overlaps(ranges: &[Bounds], (low, high): Bounds) -> bool {
    let first = ranges.partition_point(|&(_, end)| end < low);
    ranges.get(first).is_some_and(|&(start, _)| start <= high)
}

fn union(mut ranges: Vec<Bounds>) -> Vec<Bounds> {
    ranges.sort_unstable();
    let mut count = 0;
    for index in 0..ranges.len() {
        let (low, high) = ranges[index];
        if count > 0 && low <= ranges[count - 1].1 {
            ranges[count - 1].1 = ranges[count - 1].1.max(high);
        } else {
            ranges[count] = (low, high);
            count += 1;
        }
    }
    ranges.truncate(count);
    ranges
}

fn mapped_bounds((low, high): Bounds, table: &[Seg]) -> impl Iterator<Item = Bounds> + '_ {
    let start = table.partition_point(|segment| segment.end() <= i128::from(low));
    table[start..]
        .iter()
        .take_while(move |segment| segment.lo <= high)
        .map(move |segment| {
            let first = i128::from(low.max(segment.lo));
            let last = i128::from(high).min(segment.end() - 1);
            let value = |slot| {
                i128::from(segment.base)
                    + i128::from(segment.step) * (slot - i128::from(segment.lo))
            };
            let a = value(first);
            let b = value(last);
            // The exact join is responsible for reporting out-of-range pins.
            // Keep such pieces in the conservative filter.
            match (i64::try_from(a.min(b)), i64::try_from(a.max(b))) {
                (Ok(min), Ok(max)) => (min, max),
                _ => (i64::MIN, i64::MAX),
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reused_pin_pieces_keep_signed_placement_coordinates_and_overflow() {
        let table = [
            Seg {
                lo: 0,
                n: 2,
                base: 40,
                step: -4,
            },
            Seg {
                lo: 3,
                n: 3,
                base: 60,
                step: 2,
            },
        ];
        let key = |base, coef| {
            FamilyN::new(
                vec![6, 2],
                vec![
                    AffN {
                        base: 0,
                        coef: vec![1, 0],
                    },
                    AffN { base, coef },
                ],
            )
        };
        let mut cache = PinSplits::new(&table);
        let first = key(-8, vec![-3, 5]);
        let second = key(30, vec![7, -2]);
        for key in [&first, &second] {
            assert_eq!(
                cache.pieces(key).unwrap(),
                split("panel join pin", key, &table).unwrap().0
            );
        }
        assert_eq!(cache.reused, 1);
        let too_wide = key(i64::MAX - 2, vec![7, -2]);
        assert_eq!(
            cache.pieces(&too_wide).unwrap_err().to_string(),
            split("panel join pin", &too_wide, &table)
                .unwrap_err()
                .to_string(),
        );
    }

    #[test]
    fn frontier_covers_both_pin_orientations_across_table_holes() {
        let table = [
            Seg {
                lo: 0,
                n: 4,
                base: 13,
                step: -1,
            },
            Seg {
                lo: 20,
                n: 4,
                base: 2,
                step: 1,
            },
        ];
        let frontier = PinFrontier::new([(1, 3)].into_iter(), &table);
        let pin = |base, step| AffN {
            base,
            coef: vec![step],
        };
        assert!(frontier.allows(&pin(11, 1), &[2], &table));
        assert!(frontier.allows(&pin(19, 2), &[2], &table));
        assert!(!frontier.allows(&pin(13, 1), &[3], &table));
        assert!(!frontier.allows(&pin(22, 1), &[3], &table));
        assert!(!frontier.allows(&pin(4, 1), &[6], &table));
    }
}
