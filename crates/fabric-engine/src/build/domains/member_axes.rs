//! A member run uses ordinals of one child type at each hierarchy level.
//! Alternating child types can occupy strided raw cells and still form a contiguous run.
use crate::build::{placement_runs as pr, BuildCx, LocalCell};
use anyhow::{Context, Result};
use fabric_model::normalized::TermKey;
use std::{collections::BTreeMap, sync::Arc};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MemberAxis {
    pub parent: TermKey,
    pub child: TermKey,
}

pub type MemberContext = pr::Context<MemberAxis>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct MemberAxes(BTreeMap<MemberAxis, Arc<AxisCells>>);

impl MemberAxes {
    #[cfg(test)]
    pub(super) fn insert_test_axis(&mut self, axis: MemberAxis, raw: &[u32]) {
        let mut cells = AxisCells::default();
        for &cell in raw {
            cells.push(cell);
        }
        self.0.insert(axis, Arc::new(cells));
    }

    fn axis(&mut self, cx: &BuildCx<'_>, axis: MemberAxis) -> &AxisCells {
        self.0.entry(axis).or_insert_with(|| {
            let mut slots = AxisCells::default();
            let ids = cx.ids();
            for cell in 0..ids.paths(axis.parent).len() {
                let cell = LocalCell(cell as u32);
                if ids.child(axis.parent, cell) == axis.child {
                    slots.push(cell.0);
                }
            }
            Arc::new(slots)
        })
    }

    pub(super) fn share_from(&mut self, source: &Self) {
        for (&axis, cells) in &source.0 {
            self.0.entry(axis).or_insert_with(|| Arc::clone(cells));
        }
    }

    pub(super) fn restricted(&self, axes: impl Iterator<Item = MemberAxis>) -> Self {
        let mut out = BTreeMap::new();
        for axis in axes {
            out.entry(axis)
                .or_insert_with(|| Arc::clone(&self.0[&axis]));
        }
        Self(out)
    }

    pub(crate) fn point(
        &mut self,
        cx: &BuildCx<'_>,
        parent: TermKey,
        cell: LocalCell,
    ) -> pr::Hop<MemberAxis> {
        let child = cx.ids().child(parent, cell);
        let axis = MemberAxis { parent, child };
        let start = self
            .axis(cx, axis)
            .rank(cell.0)
            .expect("known cell of this type");
        pr::Hop {
            parent: axis,
            run: pr::CellRun {
                start,
                end: start + 1,
            },
        }
    }

    /// All placements of a term, with one interval for each child type on a path.
    pub(crate) fn contexts_of(&mut self, cx: &BuildCx<'_>, target: TermKey) -> Vec<MemberContext> {
        fn walk(
            axes: &mut MemberAxes,
            cx: &BuildCx<'_>,
            reaches: &[bool],
            parent: TermKey,
            target: TermKey,
            path: &mut MemberContext,
            out: &mut Vec<MemberContext>,
        ) {
            if parent == target {
                out.push(path.clone());
                return;
            }
            for &child in cx.ids().distinct_children(parent) {
                if !reaches[child.0 as usize] {
                    continue;
                }
                let axis = MemberAxis { parent, child };
                let end = axes.axis(cx, axis).count;
                path.push(pr::Hop {
                    parent: axis,
                    run: pr::CellRun { start: 0, end },
                });
                walk(axes, cx, reaches, child, target, path, out);
                path.pop();
            }
        }

        let ids = cx.ids();
        let mut reaches = vec![false; ids.len()];
        for &term in ids.levels().iter().flatten() {
            reaches[term.0 as usize] = !ids.paths(term).is_empty()
                && (term == target
                    || ids
                        .distinct_children(term)
                        .iter()
                        .any(|child| reaches[child.0 as usize]));
        }
        let mut out = Vec::new();
        walk(
            self,
            cx,
            &reaches,
            ids.root(),
            target,
            &mut Vec::new(),
            &mut out,
        );
        out
    }

    /// Project one raw placement context. Its terminal type is supplied by the
    /// producer of the raw context, and each interior type by the following hop.
    pub(crate) fn placement(
        &mut self,
        cx: &BuildCx<'_>,
        context: &[pr::Hop],
        leaf: TermKey,
    ) -> Result<MemberContext> {
        context
            .iter()
            .enumerate()
            .map(|(at, hop)| {
                let child = context.get(at + 1).map_or(leaf, |next| next.parent);
                let axis = MemberAxis {
                    parent: hop.parent,
                    child,
                };
                let slots = self.axis(cx, axis);
                let start = slots
                    .rank(hop.run.start)
                    .context("first cell in member placement axis")?;
                let last = slots
                    .rank(hop.run.end - 1)
                    .context("last cell in member placement axis")?;
                anyhow::ensure!(
                    last + 1 - start == hop.run.len(),
                    "member placement axis changes child type"
                );
                Ok(pr::Hop {
                    parent: axis,
                    run: pr::CellRun {
                        start,
                        end: last + 1,
                    },
                })
            })
            .collect()
    }

    pub(crate) fn raw_cell(&self, axis: MemberAxis, rank: LocalCell) -> LocalCell {
        LocalCell(self.0[&axis].slot(rank.0).expect("member cell ordinal"))
    }

    pub(super) fn ordinal(&self, axis: MemberAxis, cell: LocalCell) -> Option<u32> {
        self.0.get(&axis)?.rank(cell.0)
    }

    pub(crate) fn natural_first_chain(
        &self,
        cx: &BuildCx<'_>,
        levels: &MemberContext,
    ) -> super::super::ids::Chain {
        levels
            .iter()
            .map(|hop| {
                let parent = hop.parent.parent;
                let paths = cx.ids().paths(parent);
                let cell = (hop.run.start..hop.run.end)
                    .map(|rank| self.raw_cell(hop.parent, LocalCell(rank)))
                    .map(|cell| (paths.render(cell), cell))
                    .min_by(|a, b| fabric_model::path_order::compare_paths(&a.0, &b.0))
                    .expect("member placement run is nonempty")
                    .1;
                (parent, cell)
            })
            .collect()
    }

    /// Present typed intervals to readers with the older contiguous raw-slot API.
    pub(super) fn raw_boxes(&self, levels: &MemberContext) -> Vec<pr::Context> {
        let mut boxes = vec![Vec::new()];
        for hop in levels {
            let cells = &self.0[&hop.parent];
            let ranges = cells.raw_ranges(hop.run);
            boxes = boxes
                .into_iter()
                .flat_map(|prefix| {
                    ranges.iter().map(move |&run| {
                        let mut raw = prefix.clone();
                        raw.push(pr::Hop {
                            parent: hop.parent.parent,
                            run,
                        });
                        raw
                    })
                })
                .collect();
        }
        boxes
    }
}
/// Consecutive ordinals of one child type and their progression in the parent's cell slots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SlotRun {
    rank: u32,
    first: u32,
    step: u32,
    count: u32,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct AxisCells {
    runs: Vec<SlotRun>,
    count: u32,
}

impl AxisCells {
    fn push(&mut self, cell: u32) {
        if let Some(last) = self.runs.last_mut() {
            if last.count == 1 {
                last.step = cell - last.first;
                last.count += 1;
                self.count += 1;
                return;
            }
            if u64::from(last.first) + u64::from(last.step) * u64::from(last.count)
                == u64::from(cell)
            {
                last.count += 1;
                self.count += 1;
                return;
            }
        }
        self.runs.push(SlotRun {
            rank: self.count,
            first: cell,
            step: 1,
            count: 1,
        });
        self.count += 1;
    }

    fn raw_ranges(&self, selected: pr::CellRun) -> Vec<pr::CellRun> {
        let mut out: Vec<pr::CellRun> = Vec::new();
        for run in &self.runs {
            let lo = selected.start.max(run.rank);
            let hi = selected.end.min(run.rank + run.count);
            if lo >= hi {
                continue;
            }
            let slot = |rank: u32| run.first + (rank - run.rank) * run.step;
            if run.step == 1 {
                out.push(pr::CellRun {
                    start: slot(lo),
                    end: slot(hi - 1) + 1,
                });
            } else {
                for rank in lo..hi {
                    let start = slot(rank);
                    out.push(pr::CellRun {
                        start,
                        end: start + 1,
                    });
                }
            }
        }
        out
    }

    fn rank(&self, cell: u32) -> Option<u32> {
        let at = self
            .runs
            .partition_point(|run| run.first <= cell)
            .checked_sub(1)?;
        let run = self.runs[at];
        let offset = cell - run.first;
        let digit = offset / run.step;
        (digit < run.count && offset % run.step == 0).then_some(run.rank + digit)
    }

    fn slot(&self, rank: u32) -> Option<u32> {
        let at = self
            .runs
            .partition_point(|run| run.rank <= rank)
            .checked_sub(1)?;
        let run = self.runs[at];
        let digit = rank - run.rank;
        if digit < run.count {
            // The final slot was observed while building the run, so these exact values fit.
            Some(run.first + digit * run.step)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retains_non_affine_slot_law_and_rejects_gaps() {
        let original = [0, 2, 4, 7, 11, 15, 42, 80, 118];
        let mut slots = AxisCells::default();
        for slot in original {
            slots.push(slot);
        }
        assert_eq!(slots.runs.len(), 3);
        for cell in 0..=120 {
            assert_eq!(
                slots.rank(cell),
                original.iter().position(|&i| i == cell).map(|i| i as u32)
            );
        }
        for (i, cell) in original.into_iter().enumerate() {
            assert_eq!(slots.slot(i as u32), Some(cell));
        }
        assert_eq!(slots.slot(original.len() as u32), None);
    }

    #[test]
    fn maximum_slots_and_two_interleaved_child_types_stay_distinct() {
        let mut even = AxisCells::default();
        let mut odd = AxisCells::default();
        for cell in 0..18 {
            if cell % 2 == 0 {
                even.push(cell)
            } else {
                odd.push(cell)
            }
        }
        assert_eq!(even.runs.len(), 1);
        assert_eq!(odd.runs.len(), 1);
        for rank in 0..9 {
            let slot = even.slot(rank).unwrap();
            assert!(odd.rank(slot).is_none());
            assert_eq!(even.rank(slot), Some(rank));
        }
        let mut edge = AxisCells::default();
        edge.push(u32::MAX - 2);
        edge.push(u32::MAX);
        assert_eq!(edge.rank(u32::MAX - 1), None);
        assert_eq!(edge.rank(u32::MAX), Some(1));
        assert_eq!(edge.slot(1), Some(u32::MAX));
    }
}
