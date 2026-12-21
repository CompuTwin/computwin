//! The source-child axis of repeated exits and their original emitted order.

use super::{narrow, AffN, ExitRun, FEnd, FamilyN, Seg};
use anyhow::Result;
use std::collections::BTreeMap;

/// All original exit rows are visible at their original ordinal. The
/// endpoint geometry of exact sibling runs is carried once.
pub(super) enum ExitMap {
    Original(Vec<ExitRun>),
    Factored {
        ordinary: Vec<(usize, ExitRun)>,
        repeated: Vec<RepeatedExit>,
    },
}

pub(super) struct RepeatedExit {
    first: usize,
    stride: usize,
    extent: u64,
    row: ExitRun,
}

#[derive(Clone, Copy)]
pub(super) struct ExitView<'a> {
    original: usize,
    row: &'a ExitRun,
    occurrence: Option<u64>,
}

impl ExitMap {
    pub(super) fn new(exits: Vec<ExitRun>, cells: &[Seg]) -> Self {
        if exits.len() < 2 {
            return Self::Original(exits);
        }
        let mut slots: BTreeMap<i64, Option<Vec<i64>>> = BTreeMap::new();
        for cell in cells {
            // The writer's original direct slot is meaningful only for a
            // whole repeated child type with single-slot placed segments.
            let group = slots.entry(cell.base).or_insert_with(|| Some(Vec::new()));
            if cell.n != 1 {
                *group = None;
            } else if let Some(group) = group {
                group.push(cell.lo);
            }
        }
        slots.retain(|_, group| {
            let Some([first, second, ..]) = group.as_deref() else {
                return false;
            };
            let step = second - first;
            step > 1
                && group
                    .as_ref()
                    .unwrap()
                    .windows(2)
                    .all(|pair| pair[1] - pair[0] == step)
        });
        if slots.is_empty() {
            return Self::Original(exits);
        }
        let mut by_cell: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
        for (index, row) in exits.iter().enumerate() {
            if row
                .dim
                .iter()
                .zip(&row.cell.coef)
                .all(|(&n, &step)| n == 1 || step == 0)
            {
                by_cell.entry(row.cell.base).or_default().push(index);
            }
        }
        let mut selected = vec![false; exits.len()];
        let mut repeated = Vec::new();
        for child_slots in slots.values().filter_map(Option::as_deref) {
            let Some(items) = child_slots
                .iter()
                .map(|slot| by_cell.get(slot))
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            if items.iter().any(|list| list.len() != items[0].len()) {
                continue;
            }
            for within_cell in 0..items[0].len() {
                let ordinals: Vec<_> = items.iter().map(|list| list[within_cell]).collect();
                let Some(stride) = ordinals[1]
                    .checked_sub(ordinals[0])
                    .filter(|&stride| stride != 0)
                else {
                    continue;
                };
                if !ordinals
                    .windows(2)
                    .all(|pair| pair[1].checked_sub(pair[0]) == Some(stride))
                {
                    continue;
                }
                let copies: Vec<_> = ordinals.iter().map(|&ordinal| &exits[ordinal]).collect();
                let Some(row) = repeat(&copies) else { continue };
                for &ordinal in &ordinals {
                    selected[ordinal] = true;
                }
                repeated.push(RepeatedExit {
                    first: ordinals[0],
                    stride,
                    extent: copies.len() as u64,
                    row,
                });
            }
        }
        if repeated.is_empty() {
            return Self::Original(exits);
        }
        let ordinary = exits
            .into_iter()
            .enumerate()
            .filter(|(i, _)| !selected[*i])
            .collect();
        Self::Factored { ordinary, repeated }
    }

    pub(super) fn for_port(&self, port: &str) -> Vec<ExitView<'_>> {
        let (ordinary, repeated) = match self {
            Self::Original(exits) => {
                return exits
                    .iter()
                    .enumerate()
                    .filter(|(_, row)| row.port == port)
                    .map(|(original, row)| ExitView {
                        original,
                        row,
                        occurrence: None,
                    })
                    .collect()
            }
            Self::Factored { ordinary, repeated } => (ordinary, repeated),
        };
        let mut rows = Vec::new();
        rows.extend(
            ordinary
                .iter()
                .filter(|(_, row)| row.port == port)
                .map(|(original, row)| ExitView {
                    original: *original,
                    row,
                    occurrence: None,
                }),
        );
        for group in repeated.iter().filter(|group| group.row.port == port) {
            rows.extend((0..group.extent).map(|occurrence| ExitView {
                original: group.first + group.stride * occurrence as usize,
                row: &group.row,
                occurrence: Some(occurrence),
            }));
        }
        rows.sort_unstable_by_key(|view| view.original);
        rows
    }

    #[cfg(test)]
    fn shape_count(&self) -> usize {
        match self {
            Self::Original(orig) => orig.len(),
            Self::Factored { ordinary, repeated } => ordinary.len() + repeated.len(),
        }
    }
}

impl<'a> ExitView<'a> {
    pub(super) fn key(self) -> Result<FamilyN> {
        Ok(FamilyN::new(
            self.dim().to_vec(),
            vec![self.project(&self.row.cell)?, self.project(&self.row.bit)?],
        ))
    }

    fn dim(self) -> &'a [u64] {
        &self.row.dim[..self.row.dim.len() - usize::from(self.occurrence.is_some())]
    }

    fn project(self, col: &AffN) -> Result<AffN> {
        let Some(occurrence) = self.occurrence else {
            return Ok(col.clone());
        };
        let (step, coef) = col
            .coef
            .split_last()
            .expect("a repeated exit has a child axis");
        Ok(AffN {
            base: narrow(i128::from(col.base) + i128::from(*step) * i128::from(occurrence))?,
            coef: coef.to_vec(),
        })
    }
}

impl ExitView<'_> {
    pub(super) fn map_end(self, map: &dyn Fn(&AffN) -> Result<AffN>) -> Result<FEnd> {
        if self.occurrence.is_none() {
            self.row.b.map(map)
        } else {
            self.row.b.map(&|column| map(&self.project(column)?))
        }
    }

    #[cfg(test)]
    fn row(self) -> Result<ExitRun> {
        Ok(ExitRun {
            port: self.row.port.clone(),
            dim: self.dim().to_vec(),
            cell: self.project(&self.row.cell)?,
            bit: self.project(&self.row.bit)?,
            b: self.map_end(&|col| Ok(col.clone()))?,
        })
    }
}

fn repeat(rows: &[&ExitRun]) -> Option<ExitRun> {
    let first = rows[0];
    if rows.iter().any(|row| {
        row.port != first.port
            || row.dim != first.dim
            || row.bit != first.bit
            || row.b.kind != first.b.kind
            || row.b.leaf != first.b.leaf
            || row.b.port != first.b.port
            || row.b.cell.is_some()
            || row.b.comps.len() != first.b.comps.len()
    }) {
        return None;
    }
    // The first two copies propose a slope. Every coefficient and origin of
    // every copy must agree on its complete original box before reuse.
    let axis = |column: fn(&ExitRun) -> &AffN| repeat_column(rows.iter().map(|row| column(row)));
    let mut dim = first.dim.clone();
    dim.push(rows.len() as u64);
    Some(ExitRun {
        port: first.port.clone(),
        dim,
        cell: axis(|row| &row.cell)?,
        bit: axis(|row| &row.bit)?,
        b: FEnd {
            kind: first.b.kind,
            leaf: first.b.leaf,
            port: first.b.port.clone(),
            cell: None,
            comps: (0..first.b.comps.len())
                .map(|i| repeat_column(rows.iter().map(|row| &row.b.comps[i])))
                .collect::<Option<_>>()?,
            pin: axis(|row| &row.b.pin)?,
        },
    })
}

fn repeat_column<'a>(columns: impl Iterator<Item = &'a AffN> + Clone) -> Option<AffN> {
    let mut prefix = columns.clone();
    let first = prefix.next()?;
    let stride = prefix.next()?.base.checked_sub(first.base)?;
    if !columns.enumerate().all(|(i, col)| {
        col.coef == first.coef
            && i128::from(first.base) + i as i128 * i128::from(stride) == i128::from(col.base)
    }) {
        return None;
    }
    let mut column = first.clone();
    column.coef.push(stride);
    Some(column)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term_graph::chains::{konst, Kind, TermKey};

    fn exit(cell: i64, target: i64) -> ExitRun {
        ExitRun {
            port: "outer".into(),
            dim: vec![2, 1],
            cell: konst(cell, 2),
            bit: AffN {
                base: 10,
                coef: vec![1, 0],
            },
            b: FEnd {
                kind: Kind::Dev,
                leaf: TermKey(2),
                port: String::new(),
                cell: None,
                comps: vec![konst(target, 2)],
                pin: AffN {
                    base: 0,
                    coef: vec![1, 0],
                },
            },
        }
    }

    #[test]
    fn exact_typed_siblings_replay_original_exit_chunks_in_order() {
        let cells = (0..7)
            .map(|lo| Seg {
                lo,
                n: 1,
                base: lo % 2,
                step: 0,
            })
            .collect::<Vec<_>>();
        let standard = (0..7).map(|i| exit(i, i / 2)).collect::<Vec<_>>();
        let replay = |expected: &[ExitRun], map: &ExitMap| {
            let projected = map.for_port("outer");
            assert_eq!(projected.len(), expected.len());
            for (&view, expected) in projected.iter().zip(expected) {
                let got = view.row().unwrap();
                assert_eq!(got.port, expected.port);
                assert_eq!(got.dim, expected.dim);
                assert_eq!(got.cell, expected.cell);
                assert_eq!(got.bit, expected.bit);
                assert_eq!(got.b.comps, expected.b.comps);
                assert_eq!(got.b.pin, expected.b.pin);
            }
        };
        let map = ExitMap::new(standard.clone(), &cells);
        assert_eq!(map.shape_count(), 2);
        replay(&standard, &map);

        let mut irregular = standard;
        irregular[4].b.pin.base += 1;
        let map = ExitMap::new(irregular.clone(), &cells);
        // The altered even sibling class stays in its original chunks.
        assert_eq!(map.shape_count(), 5);
        replay(&irregular, &map);
    }
}
