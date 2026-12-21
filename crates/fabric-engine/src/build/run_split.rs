//! Splitting a run of cells at the indices a parent's rows name (RT-ARCH-1020, shared by the
//! segment algebra, the islands of a context and the domain classes).
//!
//! A run of cells `start..end` of a parent term behaves alike over its interior and differs only
//! where something names a cell: the two ends of the run, a wrap edge, a vertex a row shares, a
//! failure. [`split_run`] cuts the run there. The result does not depend on the length of the
//! run: ten cells and a million cells with one wrap edge give the same segments (the two ends,
//! the wrap index, the stretches between them as one segment each), so a consumer works per
//! segment, never per cell. Each consumer gives the segments its own signature by the `tag` of
//! the marks it passes in.
use fabric_model::variants::CellRun;

/// A cell ordinal that something names. `tag` is the consumer's own meaning (a wrap edge, a
/// vertex id, a failure id); the split keeps it on the segment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Mark {
    pub ordinal: u32,
    pub tag: u32,
}

/// What a segment is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The first or the last cell of the run (a singleton).
    Edge,
    /// A cell strictly inside the run that a mark names (a singleton).
    Marked,
    /// A stretch of cells no mark names, between two singletons.
    Interior,
}

/// One segment of a split run: consecutive cells, with the tags of the marks at its ordinal when
/// it is a singleton.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub run: CellRun,
    pub kind: Kind,
    pub tags: Vec<u32>,
}

/// Cut `run` at its ends and at every mark inside it, with a window of `margin` cells. The
/// segments partition the run in ordinal order. The `margin` first and the `margin` last cells are
/// singleton [`Kind::Edge`] segments (a run of one cell is one edge); a mark inside, and the
/// `margin - 1` cells each side of it, are singleton [`Kind::Marked`] segments (`margin = 1`: the
/// mark alone); the tags of the
/// marks sit on the segment of their own ordinal, sorted and without repeats (a mark on an end
/// adds its tag to the edge); the cells between two singletons are one [`Kind::Interior`] segment.
/// Marks outside the run are ignored. A parent row that joins cell `i` to cell `i + k` (a stencil of
/// width `k`) needs `margin = k`: `margin = 1` is the plain split. At most
/// `2 * margin * (marks + 2) + marks + 1` segments, whatever the run's length.
pub fn split_run(run: CellRun, marks: &[Mark], margin: u32) -> Vec<Segment> {
    if run.is_empty() {
        return Vec::new();
    }
    let last = run.end - 1;
    let margin = margin.max(1);
    // The singleton ordinals, each with the tags of the marks at it.
    let mut singles: std::collections::BTreeMap<u32, Vec<u32>> = std::collections::BTreeMap::new();
    let window = |from: u32, to: u32, singles: &mut std::collections::BTreeMap<u32, Vec<u32>>| {
        for ordinal in from.max(run.start)..=to.min(last) {
            singles.entry(ordinal).or_default();
        }
    };
    window(
        run.start,
        run.start.saturating_add(margin - 1),
        &mut singles,
    );
    window(last.saturating_sub(margin - 1), last, &mut singles);
    for mark in marks
        .iter()
        .filter(|m| run.start <= m.ordinal && m.ordinal <= last)
    {
        window(
            mark.ordinal.saturating_sub(margin - 1),
            mark.ordinal.saturating_add(margin - 1),
            &mut singles,
        );
        let tags = singles.entry(mark.ordinal).or_default();
        if let Err(at) = tags.binary_search(&mark.tag) {
            tags.insert(at, mark.tag);
        }
    }
    let near_end = |ordinal: u32| ordinal - run.start < margin || last - ordinal < margin;
    let mut out = Vec::with_capacity(singles.len() * 2);
    let mut next = run.start;
    for (ordinal, tags) in singles {
        if next < ordinal {
            out.push(Segment {
                run: CellRun {
                    start: next,
                    end: ordinal,
                },
                kind: Kind::Interior,
                tags: Vec::new(),
            });
        }
        out.push(Segment {
            run: CellRun {
                start: ordinal,
                end: ordinal + 1,
            },
            kind: if near_end(ordinal) {
                Kind::Edge
            } else {
                Kind::Marked
            },
            tags,
        });
        next = ordinal + 1;
    }
    out
}

/// [`split_run`] on the innermost hop of a context of placements (RT-ARCH-1037): the context is
/// refined into contexts that partition it, one per segment of the last hop's run, the outer hops
/// kept. Their placement counts add up to the original's.
pub fn split_context(
    context: &[super::placement_runs::Hop],
    marks: &[Mark],
    margin: u32,
) -> Vec<Vec<super::placement_runs::Hop>> {
    use super::placement_runs::{CellRun as PlacementRun, Hop};
    let Some((last, outer)) = context.split_last() else {
        return Vec::new();
    };
    let run = CellRun {
        start: last.run.start,
        end: last.run.end,
    };
    split_run(run, marks, margin)
        .into_iter()
        .map(|segment| {
            let mut refined = outer.to_vec();
            refined.push(Hop {
                parent: last.parent,
                run: PlacementRun {
                    start: segment.run.start,
                    end: segment.run.end,
                },
            });
            refined
        })
        .collect()
}
