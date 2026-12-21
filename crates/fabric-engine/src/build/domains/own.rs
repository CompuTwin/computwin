use super::{cells_and_tail, member_order, merge_boxes, MemberAxes, MemberContext, RunContext};
use crate::build::{constraints::ordered_cell_names, placement_runs, BuildCx};
use anyhow::Result;
use fabric_model::normalized::TermKey;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

#[cfg(test)]
thread_local! {
    pub(super) static RENDERED_FOR_TEST: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

type LocalNames = Arc<[Arc<str>]>;
type MemberBox = (String, MemberContext);

/// A declaration's physical members. The labels are the build's shared local
/// cell names so legacy string queries can render even after source lowering.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OwnMembers {
    boxes: Arc<[MemberBox]>,
    axes: MemberAxes,
    names: Arc<BTreeMap<TermKey, LocalNames>>,
    count: usize,
}

impl OwnMembers {
    pub(super) fn from_paths(
        cx: &BuildCx<'_>,
        term: TermKey,
        paths: Vec<String>,
        axes: &mut MemberAxes,
    ) -> Result<Self> {
        let count = paths.len();
        let mut points = Vec::with_capacity(count);
        for path in paths {
            let (chain, tail) = cells_and_tail(cx, term, &path)?;
            let levels = chain
                .iter()
                .map(|&(parent, cell)| axes.point(cx, parent, cell))
                .collect();
            points.push((tail, levels));
        }
        let boxes: Arc<[_]> = merge_boxes(points).into();
        let parents: BTreeSet<_> = boxes
            .iter()
            .flat_map(|(_, levels)| levels.iter().map(|h| h.parent.parent))
            .collect();
        let mut names = BTreeMap::new();
        for parent in parents {
            names.insert(parent, ordered_cell_names(cx, parent)?);
        }
        Ok(Self {
            axes: axes.restricted(
                boxes
                    .iter()
                    .flat_map(|(_, levels)| levels.iter().map(|h| h.parent)),
            ),
            boxes,
            names: Arc::new(names),
            count,
        })
    }

    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn boxes(&self) -> &[(String, MemberContext)] {
        &self.boxes
    }

    /// Local names along one member axis. The remaining axes stay factored.
    pub(super) fn labels(
        &self,
        hop: placement_runs::Hop<super::MemberAxis>,
    ) -> impl Iterator<Item = &str> {
        let names = &self.names[&hop.parent.parent];
        (hop.run.start..hop.run.end).map(move |rank| {
            let cell = self
                .axes
                .raw_cell(hop.parent, crate::build::LocalCell(rank));
            names[cell.index()].as_ref()
        })
    }

    pub(super) fn contains_under(&self, prefix: &[(TermKey, crate::build::LocalCell)]) -> bool {
        self.boxes.iter().any(|(_, levels)| {
            prefix.len() <= levels.len()
                && prefix.iter().zip(levels).all(|(&(parent, cell), hop)| {
                    parent == hop.parent.parent
                        && self
                            .axes
                            .ordinal(hop.parent, cell)
                            .is_some_and(|rank| (hop.run.start..hop.run.end).contains(&rank))
                })
        })
    }

    pub(crate) fn raw_chain_at(
        &self,
        levels: &MemberContext,
        ordinal: u128,
    ) -> super::super::ids::Chain {
        placement_runs::chain_at(levels, ordinal)
            .into_iter()
            .map(|(axis, rank)| (axis.parent, self.axes.raw_cell(axis, rank)))
            .collect()
    }

    pub(crate) fn path_at(&self, tail: &str, levels: &MemberContext, ordinal: u128) -> String {
        #[cfg(test)]
        RENDERED_FOR_TEST.with(|n| n.set(n.get() + 1));
        let chain = self.raw_chain_at(levels, ordinal);
        let mut path = String::new();
        for (parent, cell) in chain {
            path.push_str(&self.names[&parent][cell.index()]);
            path.push('/');
        }
        path.push_str(tail);
        path
    }

    /// Count own terminal paths preceding a query and check its exact spelling.
    /// Each differing local label decides its entire suffix box at once.
    pub(super) fn rank_at(&self, path: &str) -> (u128, bool) {
        let mut before = 0;
        let mut present = false;
        for (tail, levels) in self.boxes.iter() {
            let (less, equal) = self.rank_in_box(tail, levels, path);
            before += less;
            present |= equal;
        }
        (before, present)
    }

    fn rank_in_box(
        &self,
        tail: &str,
        levels: &[placement_runs::Hop<super::MemberAxis>],
        path: &str,
    ) -> (u128, bool) {
        let Some((hop, suffix)) = levels.split_first() else {
            let order = member_order(tail, path);
            return (u128::from(order.is_lt()), order.is_eq());
        };
        let names = &self.names[&hop.parent.parent];
        let width = placement_runs::count(suffix);
        let mut before = 0;
        let mut present = false;
        for rank in hop.run.start..hop.run.end {
            let raw = self
                .axes
                .raw_cell(hop.parent, crate::build::LocalCell(rank));
            let label: &str = &names[raw.index()];
            if let Some(rest) = path.strip_prefix(label).and_then(|s| s.strip_prefix('/')) {
                let (less, equal) = self.rank_in_box(tail, suffix, rest);
                before += less;
                present |= equal;
            } else if member_order(label, path).is_lt() {
                before += width;
            }
        }
        (before, present)
    }

    pub(super) fn raw_boxes(&self, levels: &MemberContext) -> Vec<RunContext> {
        self.axes.raw_boxes(levels)
    }

    pub(super) fn share_axes(&self, axes: &mut MemberAxes) {
        axes.share_from(&self.axes);
    }

    pub(crate) fn paths(&self) -> impl Iterator<Item = String> + '_ {
        self.boxes.iter().flat_map(move |(tail, levels)| {
            (0..placement_runs::count(levels))
                .map(move |ordinal| self.path_at(tail, levels, ordinal))
        })
    }

    /// Text only for the existing listing and flattened compatibility callers.
    pub(crate) fn ordered_paths(&self) -> Vec<String> {
        let mut output = self.paths().collect::<Vec<_>>();
        output.sort_by(|a, b| member_order(a, b));
        output
    }

    #[cfg(test)]
    pub(super) fn from_test_paths(paths: &[&str]) -> Self {
        Self {
            boxes: paths
                .iter()
                .map(|&path| (path.to_owned(), Vec::new()))
                .collect(),
            names: Default::default(),
            axes: Default::default(),
            count: paths.len(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::MemberAxis;
    use super::*;
    use crate::build::placement_runs::{CellRun, Hop};

    #[test]
    fn ranked_member_boxes_match_full_paths_in_natural_order() {
        let outer = MemberAxis {
            parent: TermKey(0),
            child: TermKey(1),
        };
        let inner = MemberAxis {
            parent: TermKey(1),
            child: TermKey(2),
        };
        let mut axes = MemberAxes::default();
        axes.insert_test_axis(outer, &[0, 2, 3]);
        axes.insert_test_axis(inner, &[0, 1, 3, 4]);
        let levels = vec![
            Hop {
                parent: outer,
                run: CellRun { start: 0, end: 3 },
            },
            Hop {
                parent: inner,
                run: CellRun { start: 0, end: 4 },
            },
        ];
        let labels = |names: &[&str]| -> LocalNames {
            names.iter().map(|name| Arc::<str>::from(*name)).collect()
        };
        let own = OwnMembers {
            boxes: vec![
                ("n[10]".to_owned(), levels.clone()),
                ("n[2]".to_owned(), levels),
                ("r[2]/left".to_owned(), vec![]),
            ]
            .into(),
            axes,
            names: Arc::new(BTreeMap::from([
                (
                    outer.parent,
                    labels(&["r[10]/left", "absent", "r[2]/left", "hub"]),
                ),
                (
                    inner.parent,
                    labels(&["a[10]", "a[2]/nested", "excluded", "a[2]", "a%5F"]),
                ),
            ])),
            count: 25,
        };
        let sorted = own.ordered_paths();
        assert_eq!(sorted.len(), own.len());
        RENDERED_FOR_TEST.with(|n| n.set(0));
        let missing = [
            "",
            "absent/n[2]",
            "hub",
            "hub/a[2]/nested",
            "hub/a[2]/n[3]",
            "hub/a[2]/nested/n[2]/extra",
            "hub/a_/n[2]",
            "r[02]/left",
            "r[11]",
            "zz",
        ];
        for path in sorted.iter().map(String::as_str).chain(missing) {
            let rank = sorted.partition_point(|p| member_order(p, path).is_lt());
            let present = sorted.get(rank).is_some_and(|p| p == path);
            assert_eq!(own.rank_at(path), (rank as u128, present), "{path}");
        }
        assert_eq!(RENDERED_FOR_TEST.with(|n| n.get()), 0);
    }
}
