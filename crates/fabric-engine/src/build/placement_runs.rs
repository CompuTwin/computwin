//! The placements of a term as runs (RT-ARCH-1037): never a list of placements.
//!
//! A placement of a term is a chain of cells from the top. Its type path (the parent terms and the
//! child type taken at each hop) is shared by many placements; at each hop the cells of the parent
//! that instantiate the next type are sorted ordinals, and consecutive ordinals are one [`CellRun`].
//! A [`Context`] is a type path with one run per hop: a placement takes one cell of each run, so
//! the context stands for the product of the run lengths. The contexts of a term partition its
//! placements, and their number depends on the structure (types and runs), never on a count.
//!
//! Flat order of the placements of one context is lexicographic by the chosen ordinals, so the
//! n-th placement is a mixed-radix digit string ([`chain_at`]) and the first is the run starts
//! ([`first_chain`]), found by descending the runs.
use super::ids::{Chain, LocalCell};
use super::wiring::Structure;
use fabric_model::normalized::TermKey;
use std::collections::HashMap;

/// A run `start..end` of the own-cell ordinals of a parent term (the shape of
/// `fabric_model::variants::CellRun`, the run type of RT-ARCH-1009).
#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord, Hash)]
pub struct CellRun {
    pub start: u32,
    pub end: u32,
}

impl CellRun {
    pub fn len(&self) -> u32 {
        self.end - self.start
    }

    pub fn is_empty(&self) -> bool {
        self.end <= self.start
    }
}

/// The cells of a parent term as sorted runs of consecutive ordinals.
pub fn runs_of(mut cells: Vec<u32>) -> Vec<CellRun> {
    cells.sort_unstable();
    cells.dedup();
    let mut runs: Vec<CellRun> = Vec::new();
    for c in cells {
        match runs.last_mut() {
            Some(run) if run.end == c => run.end += 1,
            _ => runs.push(CellRun {
                start: c,
                end: c + 1,
            }),
        }
    }
    runs
}

/// One hop of a context: the parent term and the run of its cells taken.
#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord, Hash)]
pub struct Hop<P = TermKey> {
    pub parent: P,
    pub run: CellRun,
}

/// The type path and runs of a set of placements, from the top to the term.
pub type Context<P = TermKey> = Vec<Hop<P>>;

/// The number of placements a context stands for.
pub fn count<P>(context: &[Hop<P>]) -> u128 {
    context.iter().map(|h| u128::from(h.run.len())).product()
}

/// The first placement of a context in flat order: the start of each run.
pub fn first_chain<P: Copy>(context: &[Hop<P>]) -> Vec<(P, LocalCell)> {
    context
        .iter()
        .map(|h| (h.parent, LocalCell(h.run.start)))
        .collect()
}

/// The placement of a context at `ordinal` in flat order (`ordinal < count`): the digits of the
/// ordinal, last hop least significant.
pub fn chain_at<P: Copy>(context: &[Hop<P>], mut ordinal: u128) -> Vec<(P, LocalCell)> {
    let mut out = Vec::with_capacity(context.len());
    for hop in context.iter().rev() {
        let len = u128::from(hop.run.len());
        out.push((
            hop.parent,
            LocalCell(hop.run.start + (ordinal % len) as u32),
        ));
        ordinal /= len;
    }
    out.reverse();
    out
}

/// The ordinal in flat order of the placement `chain` of a context, `None` when it takes a cell
/// outside a run or follows another path.
pub fn ordinal_of<P: Eq>(context: &[Hop<P>], chain: &[(P, LocalCell)]) -> Option<u128> {
    if chain.len() != context.len() {
        return None;
    }
    let mut ordinal = 0u128;
    for (hop, (parent, cell)) in context.iter().zip(chain) {
        if *parent != hop.parent || cell.0 < hop.run.start || cell.0 >= hop.run.end {
            return None;
        }
        ordinal = ordinal * u128::from(hop.run.len()) + u128::from(cell.0 - hop.run.start);
    }
    Some(ordinal)
}

/// The placement of a context whose rendered path is the smallest in string order. The pieces
/// `name/` of one hop contain no other `/`, so none is a prefix of another and the choice per hop
/// is exact. `last_end` is the character that follows the last cell in the text compared (`:` for
/// the key of a domain, `/` for a path that goes on).
pub fn min_text_chain(structure: &dyn Structure, context: &[Hop], last_end: char) -> Chain {
    let mut out: Chain = Vec::with_capacity(context.len());
    for (at, hop) in context.iter().enumerate() {
        let end = if at + 1 == context.len() {
            last_end
        } else {
            '/'
        };
        let best = (hop.run.start..hop.run.end)
            .map(|c| {
                let mut text = structure.render_cell(hop.parent, LocalCell(c));
                text.push(end);
                (text, c)
            })
            .min()
            .map(|(_, c)| c)
            .unwrap_or(hop.run.start);
        out.push((hop.parent, LocalCell(best)));
    }
    out
}

/// The placements of `context` split by whether their last `suffix.len()` pairs equal `suffix`:
/// the matching ones (one context, every hop of the suffix a single cell) and the others (up to
/// two contexts per hop of the suffix: the first hop that differs is the cut). Never lists.
pub fn split_suffix(
    context: &[Hop],
    suffix: &[(TermKey, LocalCell)],
) -> (Vec<Context>, Vec<Context>) {
    let (len, m) = (context.len(), suffix.len());
    if m > len {
        return (Vec::new(), vec![context.to_vec()]);
    }
    let base = len - m;
    for (i, (parent, cell)) in suffix.iter().enumerate() {
        let hop = &context[base + i];
        if hop.parent != *parent || cell.0 < hop.run.start || cell.0 >= hop.run.end {
            return (Vec::new(), vec![context.to_vec()]);
        }
    }
    let single = |at: usize| Hop {
        parent: context[base + at].parent,
        run: CellRun {
            start: suffix[at].1 .0,
            end: suffix[at].1 .0 + 1,
        },
    };
    let mut matched = context.to_vec();
    for at in 0..m {
        matched[base + at] = single(at);
    }
    let mut rest = Vec::new();
    for at in 0..m {
        let hop = context[base + at];
        let cell = suffix[at].1 .0;
        for run in [
            CellRun {
                start: hop.run.start,
                end: cell,
            },
            CellRun {
                start: cell + 1,
                end: hop.run.end,
            },
        ] {
            if run.is_empty() {
                continue;
            }
            let mut piece = context.to_vec();
            for before in 0..at {
                piece[base + before] = single(before);
            }
            piece[base + at] = Hop {
                parent: hop.parent,
                run,
            };
            rest.push(piece);
        }
    }
    (vec![matched], rest)
}

/// The hop that takes exactly the cell `cell` of `parent`.
pub fn hop_of(parent: TermKey, cell: LocalCell) -> Hop {
    Hop {
        parent,
        run: CellRun {
            start: cell.0,
            end: cell.0 + 1,
        },
    }
}

/// The placements both contexts stand for, `None` when there are none: the contexts must have the
/// same parents hop by hop and runs that meet.
pub fn intersect<P: Copy + Eq>(a: &[Hop<P>], b: &[Hop<P>]) -> Option<Context<P>> {
    if a.len() != b.len() {
        return None;
    }
    a.iter()
        .zip(b)
        .map(|(x, y)| {
            let run = CellRun {
                start: x.run.start.max(y.run.start),
                end: x.run.end.min(y.run.end),
            };
            (x.parent == y.parent && !run.is_empty()).then_some(Hop {
                parent: x.parent,
                run,
            })
        })
        .collect()
}

/// The placements of `a` that `b` does not stand for, as contexts: the first hop where a
/// placement leaves `b` is the cut (up to two runs of that hop).
pub fn subtract<P: Copy + Eq>(a: &[Hop<P>], b: &[Hop<P>]) -> Vec<Context<P>> {
    let Some(both) = intersect(a, b) else {
        return vec![a.to_vec()];
    };
    let mut out = Vec::new();
    for at in 0..a.len() {
        for run in [
            CellRun {
                start: a[at].run.start,
                end: both[at].run.start,
            },
            CellRun {
                start: both[at].run.end,
                end: a[at].run.end,
            },
        ] {
            if run.is_empty() {
                continue;
            }
            let mut piece = a.to_vec();
            piece[..at].copy_from_slice(&both[..at]);
            piece[at].run = run;
            out.push(piece);
        }
    }
    out
}

/// The first placement of a context in natural path order (`fabric_model::path_order`): the cell
/// of each run whose spelling comes first. A cell's spelling is whole segments between `/`, so
/// the first placement is the first cell per hop unless a spelling of one cell is a segment
/// prefix of another's in the same run (a generate scope), which the comparison below decides.
pub fn natural_first_chain(structure: &dyn Structure, context: &[Hop]) -> Chain {
    context
        .iter()
        .map(|hop| {
            let best = (hop.run.start..hop.run.end)
                .map(|c| (structure.render_cell(hop.parent, LocalCell(c)), c))
                .min_by(|a, b| fabric_model::path_order::compare_paths(&a.0, &b.0))
                .map_or(hop.run.start, |(_, c)| c);
            (hop.parent, LocalCell(best))
        })
        .collect()
}

/// The contexts of every placement of `target` below `start` (or `start` itself), in flat order
/// of their first placements. When `target == start`, returns one empty context.
pub fn contexts_from(structure: &dyn Structure, start: TermKey, target: TermKey) -> Vec<Context> {
    if target != start && structure.cell_count(target) == 0 {
        return Vec::new();
    }
    cell_contexts_from(structure, start, target)
}

/// Relative placements of any target definition, including a leaf device.
pub(crate) fn cell_contexts_from(
    structure: &dyn Structure,
    start: TermKey,
    target: TermKey,
) -> Vec<Context> {
    if target == start {
        return vec![Vec::new()];
    }
    fn holds(
        s: &dyn Structure,
        memo: &mut HashMap<TermKey, bool>,
        term: TermKey,
        target: TermKey,
    ) -> bool {
        if let Some(known) = memo.get(&term) {
            return *known;
        }
        let found = term == target
            || (0..s.cell_count(term))
                .any(|i| holds(s, memo, s.child(term, LocalCell(i as u32)), target));
        memo.insert(term, found);
        found
    }
    fn walk(
        s: &dyn Structure,
        memo: &mut HashMap<TermKey, bool>,
        from: TermKey,
        target: TermKey,
        path: &mut Context,
        out: &mut Vec<Context>,
    ) {
        // The cells of `from` that lead to the target, by the type they instantiate.
        let mut by_type: Vec<(TermKey, Vec<u32>)> = Vec::new();
        for index in 0..s.cell_count(from) {
            let child = s.child(from, LocalCell(index as u32));
            if !holds(s, memo, child, target) {
                continue;
            }
            match by_type.iter_mut().find(|(t, _)| *t == child) {
                Some((_, cells)) => cells.push(index as u32),
                None => by_type.push((child, vec![index as u32])),
            }
        }
        for (child, cells) in by_type {
            for run in runs_of(cells) {
                path.push(Hop { parent: from, run });
                if child == target {
                    out.push(path.clone());
                } else {
                    walk(s, memo, child, target, path, out);
                }
                path.pop();
            }
        }
    }
    let mut out = Vec::new();
    walk(
        structure,
        &mut HashMap::new(),
        start,
        target,
        &mut Vec::new(),
        &mut out,
    );
    out.sort_by_key(|c| first_chain(c));
    out
}

/// The contexts of every placement of `target` (a term with cells, or the top), in flat order of
/// their first placements. The top has one, with no hop.
pub fn contexts_of(structure: &dyn Structure, target: TermKey) -> Vec<Context> {
    contexts_from(structure, structure.root(), target)
}

/// The first placement of `target` in flat order (depth first, cell order), without listing
/// placements: a walk that enters each type once reaches every type first at its first placement.
/// `None` when the term is placed nowhere below the top; the top's is the empty chain.
pub fn first_placement(structure: &dyn Structure, target: TermKey) -> Option<Chain> {
    fn find(
        s: &dyn Structure,
        from: TermKey,
        target: TermKey,
        seen: &mut HashMap<TermKey, ()>,
        path: &mut Chain,
    ) -> bool {
        for index in 0..s.cell_count(from) {
            let cell = LocalCell(index as u32);
            let child = s.child(from, cell);
            if s.cell_count(child) == 0 {
                continue;
            }
            path.push((from, cell));
            if child == target {
                return true;
            }
            if seen.insert(child, ()).is_none() && find(s, child, target, seen, path) {
                return true;
            }
            path.pop();
        }
        false
    }
    let mut path = Vec::new();
    if target == structure.root() {
        return Some(path);
    }
    let mut seen = HashMap::new();
    seen.insert(structure.root(), ());
    find(structure, structure.root(), target, &mut seen, &mut path).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tree: term 0 has cells 0..4 of term 1 and cell 4 of term 2 and cell 5 of term 1; term 1
    /// has two cells of term 2 (one of them after a leaf cell); term 2 has a leaf cell term 3.
    struct Tree;

    impl Structure for Tree {
        fn root(&self) -> TermKey {
            TermKey(0)
        }
        fn child(&self, term: TermKey, cell: LocalCell) -> TermKey {
            match (term.0, cell.0) {
                (0, 0..=3 | 5) => TermKey(1),
                (0, 4) => TermKey(2),
                (1, 0 | 2) => TermKey(2),
                (1, 1) => TermKey(3),
                (2, 0) => TermKey(3),
                _ => unreachable!(),
            }
        }
        fn render_cell(&self, term: TermKey, cell: LocalCell) -> String {
            format!("t{}c{}", term.0, cell.0)
        }
        fn cell_count(&self, term: TermKey) -> usize {
            match term.0 {
                0 => 6,
                1 => 3,
                2 => 1,
                _ => 0,
            }
        }
    }

    #[test]
    fn contexts_partition_the_placements_by_runs() {
        let contexts = contexts_of(&Tree, TermKey(2));
        // Via term 1: parent runs 0..4 and 5..6 of the top, cells {0} and {2} of term 1 (two
        // runs); directly: cell 4 of the top.
        assert_eq!(contexts.len(), 5);
        let total: u128 = contexts.iter().map(|c| count(c)).sum();
        // 5 cells of term 1 times 2, plus the direct one.
        assert_eq!(total, 5 * 2 + 1);
        assert_eq!(
            first_chain(&contexts[0]),
            vec![(TermKey(0), LocalCell(0)), (TermKey(1), LocalCell(0))]
        );
        assert_eq!(contexts_of(&Tree, TermKey(0)), vec![Vec::<Hop>::new()]);
    }

    #[test]
    fn nth_placement_is_the_flat_order_digits() {
        let context = vec![
            Hop {
                parent: TermKey(0),
                run: CellRun { start: 0, end: 4 },
            },
            Hop {
                parent: TermKey(1),
                run: CellRun { start: 2, end: 3 },
            },
        ];
        assert_eq!(count(&context), 4);
        for n in 0..4 {
            let chain = chain_at(&context, n);
            assert_eq!(chain[0].1, LocalCell(n as u32));
            assert_eq!(ordinal_of(&context, &chain), Some(n));
        }
        assert_eq!(
            ordinal_of(
                &context,
                &[(TermKey(0), LocalCell(5)), (TermKey(1), LocalCell(2))]
            ),
            None
        );
    }

    #[test]
    fn splitting_on_a_suffix_partitions_the_placements() {
        let context = vec![
            Hop {
                parent: TermKey(0),
                run: CellRun { start: 0, end: 4 },
            },
            Hop {
                parent: TermKey(1),
                run: CellRun { start: 0, end: 3 },
            },
        ];
        let suffix = [(TermKey(0), LocalCell(2)), (TermKey(1), LocalCell(1))];
        let (matched, rest) = split_suffix(&context, &suffix);
        assert_eq!(matched.len(), 1);
        assert_eq!(count(&matched[0]), 1);
        let total: u128 = rest.iter().map(|c| count(c)).sum();
        assert_eq!(total + 1, count(&context));
        // Every placement lands in exactly one part.
        for a in 0..4u32 {
            for b in 0..3u32 {
                let chain = vec![(TermKey(0), LocalCell(a)), (TermKey(1), LocalCell(b))];
                let hits = matched
                    .iter()
                    .chain(&rest)
                    .filter(|c| ordinal_of(c, &chain).is_some())
                    .count();
                assert_eq!(hits, 1);
            }
        }
        // A suffix that cannot match leaves the context whole.
        let (none, whole) = split_suffix(&context, &[(TermKey(2), LocalCell(0))]);
        assert!(none.is_empty());
        assert_eq!(whole, vec![context.clone()]);
    }

    #[test]
    fn intersect_and_subtract_partition_a_context() {
        let a = vec![
            Hop {
                parent: TermKey(0),
                run: CellRun { start: 0, end: 6 },
            },
            Hop {
                parent: TermKey(1),
                run: CellRun { start: 0, end: 4 },
            },
        ];
        let b = vec![
            Hop {
                parent: TermKey(0),
                run: CellRun { start: 2, end: 4 },
            },
            Hop {
                parent: TermKey(1),
                run: CellRun { start: 1, end: 9 },
            },
        ];
        let both = intersect(&a, &b).unwrap();
        assert_eq!(count(&both), 2 * 3);
        let rest = subtract(&a, &b);
        let total: u128 = rest.iter().map(|c| count(c)).sum();
        assert_eq!(total + count(&both), count(&a));
        for x in 0..6u32 {
            for y in 0..4u32 {
                let chain = vec![(TermKey(0), LocalCell(x)), (TermKey(1), LocalCell(y))];
                let in_rest = rest
                    .iter()
                    .filter(|c| ordinal_of(c, &chain).is_some())
                    .count();
                let in_b = ordinal_of(&b, &chain).is_some();
                assert_eq!(in_rest, usize::from(!in_b), "{x} {y}");
            }
        }
        // Another path leaves the context whole.
        let other = vec![hop_of(TermKey(2), LocalCell(0)); 2];
        assert_eq!(subtract(&a, &other), vec![a.clone()]);
    }

    #[test]
    fn first_placement_matches_the_first_listed() {
        assert_eq!(
            first_placement(&Tree, TermKey(2)),
            Some(vec![(TermKey(0), LocalCell(0)), (TermKey(1), LocalCell(0))])
        );
        assert_eq!(first_placement(&Tree, TermKey(0)), Some(Vec::new()));
        // A term with no cells is placed nowhere.
        assert_eq!(first_placement(&Tree, TermKey(3)), None);
    }

    #[test]
    fn the_smallest_text_takes_the_string_minimum_per_hop() {
        let context = vec![Hop {
            parent: TermKey(0),
            run: CellRun { start: 0, end: 4 },
        }];
        // "t0c0" < "t0c1": the first. A run over 10 cells would pick "t0c0" too, not c1.
        assert_eq!(min_text_chain(&Tree, &context, ':')[0].1, LocalCell(0));
    }
}
