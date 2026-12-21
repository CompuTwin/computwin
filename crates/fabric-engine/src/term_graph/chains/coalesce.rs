//! Combine consecutive, equally spaced copies of the same cable path as they are resolved.
use super::open_routes::{OpenRoute, ResolvedRow};
use super::{FEnd, Fam, Hop};
use fabric_model::affine::AffN;
use rayon::iter::Either;
use std::iter::once;

fn end_columns(end: &FEnd) -> impl Iterator<Item = &AffN> {
    end.cell.iter().chain(&end.comps).chain(once(&end.pin))
}

fn hop_columns(hop: &Hop) -> impl Iterator<Item = &AffN> {
    hop.cell_path.iter().chain(&hop.pin_in).chain(&hop.pin_out)
}

fn columns(family: &Fam) -> impl Iterator<Item = &AffN> {
    family
        .e
        .iter()
        .flat_map(end_columns)
        .chain(family.hops.iter().flat_map(hop_columns))
}

fn same_family_layout(a: &Fam, b: &Fam) -> bool {
    a.dim == b.dim
        && a.e.iter().zip(&b.e).all(|(x, y)| {
            x.kind == y.kind
                && x.leaf == y.leaf
                && x.port == y.port
                && x.cell.is_some() == y.cell.is_some()
                && x.comps.len() == y.comps.len()
        })
        && a.hops.len() == b.hops.len()
        && a.hops.iter().zip(&b.hops).all(|(x, y)| {
            x.ty == y.ty
                && x.cable == y.cable
                && x.cell_path.len() == y.cell_path.len()
                && x.pin_in.is_some() == y.pin_in.is_some()
                && x.pin_out.is_some() == y.pin_out.is_some()
        })
        && columns(a).zip(columns(b)).all(|(x, y)| x.coef == y.coef)
}

fn mixed_layout(point: OpenRoute<'_>, family: &Fam) -> bool {
    point.dim() == family.dim
        && point.ends().iter().zip(&family.e).all(|(a, b)| {
            a.kind == b.kind
                && a.leaf == b.leaf
                && a.port == b.port
                && a.cell.is_some() == b.cell.is_some()
                && a.path.len() == b.comps.len()
        })
        && point.hops().len() == family.hops.len()
        && point.hops().zip(&family.hops).all(|(a, b)| {
            a.ty == b.ty
                && a.cable == b.cable
                && a.cells.len() == b.cell_path.len()
                && a.pin_in.is_some() == b.pin_in.is_some()
                && a.pin_out.is_some() == b.pin_out.is_some()
        })
        && point
            .columns()
            .zip(columns(family))
            .all(|((_, coefficients), column)| coefficients == column.coef)
}

#[derive(Clone, Copy)]
pub(super) enum Layout<'a> {
    Family(&'a Fam),
    Point(OpenRoute<'a>),
}

impl<'a> Layout<'a> {
    fn same_as(self, other: Self) -> bool {
        match (self, other) {
            (Self::Family(a), Self::Family(b)) => same_family_layout(a, b),
            (Self::Point(a), Self::Point(b)) => a.same_layout(b),
            (Self::Point(point), Self::Family(family))
            | (Self::Family(family), Self::Point(point)) => mixed_layout(point, family),
        }
    }

    fn bases(self) -> impl Iterator<Item = i64> + 'a {
        match self {
            Self::Family(family) => Either::Left(columns(family).map(|column| column.base)),
            Self::Point(point) => Either::Right(point.columns().map(|(base, _)| base)),
        }
    }
}

pub(super) trait RunFamily {
    fn layout(&self) -> Layout<'_>;
    fn family_mut(&mut self) -> &mut Fam;
}

impl RunFamily for Fam {
    fn layout(&self) -> Layout<'_> {
        Layout::Family(self)
    }

    fn family_mut(&mut self) -> &mut Fam {
        self
    }
}

impl RunFamily for ResolvedRow {
    fn layout(&self) -> Layout<'_> {
        match self {
            Self::Family(family) => Layout::Family(family),
            Self::Point { arena, index } => Layout::Point(arena.get(*index).unwrap()),
        }
    }

    fn family_mut(&mut self) -> &mut Fam {
        if let Self::Point { arena, index } = self {
            *self = Self::Family(arena.get(*index).unwrap().to_fam());
        }
        let Self::Family(family) = self else {
            unreachable!()
        };
        family
    }
}

fn follows(first: Layout<'_>, next: Layout<'_>, steps: &[i64], index: u64) -> bool {
    first.same_as(next)
        && first
            .bases()
            .zip(next.bases())
            .zip(steps)
            .all(|((a, b), &step)| {
                i128::from(b) == i128::from(a) + i128::from(step) * i128::from(index)
            })
}

fn repeated_steps(first: Layout<'_>, second: Layout<'_>, third: Layout<'_>) -> Option<Vec<i64>> {
    if !first.same_as(second) || !first.same_as(third) {
        return None;
    }

    // Verify the full triple before allocating steps for a run.
    let mut any_step = false;
    for ((a, b), c) in first.bases().zip(second.bases()).zip(third.bases()) {
        let step = b.checked_sub(a)?;
        if i128::from(c) != i128::from(a) + 2 * i128::from(step) {
            return None;
        }
        any_step |= step != 0;
    }
    // The same first two rows already proved that every subtraction fits.
    any_step.then(|| {
        first
            .bases()
            .zip(second.bases())
            .map(|(a, b)| b - a)
            .collect()
    })
}

/// Hold a run in its original coordinates until a layout or increment changes. Three
/// matching rows establish both the increment and its repetition. The appended axis goes
/// outside the existing box, so visiting the original families in order yields the same paths.
/// A packed run retains the tag of its first family.
pub(super) struct FamilyRuns<T = (), R = Fam> {
    rows: Vec<(R, T)>,
    count: u64,
    steps: Vec<i64>,
}

impl<T, R> Default for FamilyRuns<T, R> {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            count: 0,
            steps: Vec::new(),
        }
    }
}

impl<T, R: RunFamily> FamilyRuns<T, R> {
    pub(super) fn push_tagged(&mut self, next: R, tag: T) {
        self.push_merging_tags(next, tag, |_, _| {});
    }

    fn push_merging_tags(&mut self, next: R, tag: T, merge: impl Fn(&mut T, T)) {
        if self.count > 0 {
            let (first, first_tag) = self.rows.last_mut().unwrap();
            if follows(first.layout(), next.layout(), &self.steps, self.count) {
                merge(first_tag, tag);
                self.count += 1;
                return;
            }
            self.finish_run();
        }
        if let [.., (first, _), (second, _)] = self.rows.as_slice() {
            if let Some(steps) = repeated_steps(first.layout(), second.layout(), next.layout()) {
                let (_, second_tag) = self.rows.pop().unwrap();
                let (_, first_tag) = self.rows.last_mut().unwrap();
                merge(first_tag, second_tag);
                merge(first_tag, tag);
                self.count = 3;
                self.steps = steps;
                return;
            }
        }
        self.rows.push((next, tag));
    }

    /// The newest two candidates suffice to continue packing. The ordered pass emits each
    /// older family directly into its exit's collector instead of retaining the full result.
    pub(super) fn push_streaming(&mut self, next: R, tag: T) -> Option<(R, T)> {
        self.push_tagged(next, tag);
        (self.rows.len() > 2).then(|| self.rows.remove(0))
    }

    fn finish_run(&mut self) {
        if self.count == 0 {
            return;
        }
        let first = self.rows.last_mut().unwrap().0.family_mut();
        let reuse = first.dim.last() == Some(&1);
        if reuse {
            *first.dim.last_mut().unwrap() = self.count;
        } else {
            first.dim.push(self.count);
        }
        let ends = first.e.iter_mut().flat_map(|end| {
            end.cell
                .iter_mut()
                .chain(&mut end.comps)
                .chain(once(&mut end.pin))
        });
        let hops = first.hops.iter_mut().flat_map(|hop| {
            hop.cell_path
                .iter_mut()
                .chain(&mut hop.pin_in)
                .chain(&mut hop.pin_out)
        });
        for (column, step) in ends.chain(hops).zip(self.steps.drain(..)) {
            if reuse {
                *column.coef.last_mut().unwrap() = step;
            } else {
                column.coef.push(step);
            }
        }
        self.count = 0;
    }

    pub(super) fn finish_tagged(mut self) -> impl ExactSizeIterator<Item = (R, T)> {
        self.finish_run();
        self.rows.into_iter()
    }

    pub(super) fn push_distinct(&mut self, family: R, tag: T) {
        self.finish_run();
        self.rows.push((family, tag));
    }
}

impl<T: Ord> FamilyRuns<T> {
    pub(super) fn has_unmerged_tail(&self, first: &T, second: &T) -> bool {
        self.count == 0
            && matches!(self.rows.as_slice(), [.., (_, a), (_, b)] if a == first && b == second)
    }

    /// Slot order packs the affine run, while its earliest join orders the output.
    pub(super) fn push_by_first_use_streaming(&mut self, next: Fam, order: T) -> Option<(Fam, T)> {
        self.push_merging_tags(next, order, |first, order| {
            if order < *first {
                *first = order;
            }
        });
        (self.rows.len() > 2).then(|| self.rows.remove(0))
    }
}

impl<R: RunFamily> FamilyRuns<(), R> {
    pub(super) fn push(&mut self, family: R) {
        self.push_tagged(family, ());
    }

    pub(super) fn finish(self) -> impl ExactSizeIterator<Item = R> {
        self.finish_tagged().map(|(family, ())| family)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term_graph::chains::{open_routes::OpenRoutes, FEnd, Hop, Kind};
    use fabric_model::{affine::AffN, normalized::TermKey};

    fn point(path: i64, pin: i64, hop: i64) -> Fam {
        let column = |base| AffN {
            base,
            coef: vec![0],
        };
        let end = |path, pin| FEnd {
            kind: Kind::Dev,
            leaf: TermKey(2),
            port: String::new(),
            cell: None,
            comps: vec![column(path)],
            pin: column(pin),
        };
        Fam {
            dim: vec![1],
            e: [end(path, pin), end(0, 0)],
            hops: vec![Hop {
                cell_path: vec![column(hop)],
                ty: TermKey(3),
                cable: true,
                pin_in: Some(column(0)),
                pin_out: None,
            }],
        }
    }

    #[test]
    fn repeated_steps_keep_column_order_and_widen_the_third_coordinate() {
        let first = point(i64::MIN, 7, -4);
        let second = point(-1, 5, -1);
        let third = point(i64::MAX - 1, 3, 2);
        assert_eq!(
            repeated_steps(first.layout(), second.layout(), third.layout()),
            Some(vec![i64::MAX, -2, 0, 0, 3, 0])
        );
        assert_eq!(
            repeated_steps(third.layout(), second.layout(), first.layout()),
            Some(vec![-i64::MAX, 2, 0, 0, -3, 0])
        );
        assert_eq!(
            repeated_steps(first.layout(), third.layout(), second.layout()),
            None
        );
        let first = point(i64::MAX, 0, 0);
        let second = point(-1, 0, 0);
        let third = point(i64::MIN, 0, 0);
        assert_eq!(
            repeated_steps(first.layout(), second.layout(), third.layout()),
            None
        );
    }

    #[test]
    fn repeated_steps_require_compatible_shapes_and_a_nonzero_step() {
        let first = point(4, 8, 12);
        let second = point(5, 7, 14);
        let mut third = point(6, 6, 16);
        let mut points = OpenRoutes::default();
        assert!(points.push(second.clone()).is_ok());
        let borrowed = Layout::Point(points.get(0).unwrap());
        assert_eq!(
            repeated_steps(first.layout(), borrowed, third.layout()),
            Some(vec![1, -1, 0, 0, 2, 0])
        );

        third.hops[0].cell_path[0].coef[0] = 1;
        assert_eq!(
            repeated_steps(first.layout(), borrowed, third.layout()),
            None
        );
        assert_eq!(
            repeated_steps(first.layout(), third.layout(), borrowed),
            None
        );
        assert_eq!(
            repeated_steps(second.layout(), borrowed, second.layout()),
            None
        );
    }

    #[test]
    fn resolved_exit_siblings_keep_their_paths_and_pins_in_one_run() {
        let mut output = FamilyRuns::default();
        for sibling in 0..512 {
            let column = |base, step| AffN {
                base,
                coef: vec![step],
            };
            let end = |part, pin| FEnd {
                kind: Kind::Dev,
                leaf: TermKey(2),
                port: String::new(),
                cell: None,
                comps: vec![column(part, 0)],
                pin: column(pin, 1),
            };
            output.push(Fam {
                dim: vec![4],
                e: [end(sibling, 5), end(2000 - sibling, 3 * sibling)],
                hops: vec![Hop {
                    cell_path: vec![column(sibling * 7, 0)],
                    ty: TermKey(3),
                    cable: true,
                    pin_in: Some(column(3, 1)),
                    pin_out: None,
                }],
            });
        }
        let compact: Vec<_> = output.finish().collect();
        assert_eq!(compact.len(), 1);
        let f = &compact[0];
        assert_eq!(f.dim, [4, 512]);
        for sibling in 0..512 {
            for lane in 0..4 {
                let at = |a: &AffN| a.base + a.coef[0] * lane + a.coef[1] * sibling;
                assert_eq!(at(&f.e[0].comps[0]), sibling);
                assert_eq!(at(&f.e[0].pin), 5 + lane);
                assert_eq!(at(&f.e[1].comps[0]), 2000 - sibling);
                assert_eq!(at(&f.e[1].pin), 3 * sibling + lane);
                assert_eq!(at(&f.hops[0].cell_path[0]), sibling * 7);
                assert_eq!(at(f.hops[0].pin_in.as_ref().unwrap()), 3 + lane);
            }
        }
    }
}
