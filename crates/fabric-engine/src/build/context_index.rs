//! Navigation of the contexts of a term model (RT-ARCH-1009): which context of a child a cell
//! of a parent in a given context holds, and which term (the block term or one of its variants)
//! has the rows of a context. A walk keyed by `(term, context)` visits each term once per context,
//! whatever the placement count, and substitutes variant rows where a context is a variant.
use super::LocalCell;
use fabric_model::normalized::{Model, TermKey};
use fabric_model::variants::CellRun;
use std::{collections::HashMap, ops::Range};

type Edges = HashMap<(u32, u32), Vec<(CellRun, u32, u32)>>;

pub struct ContextIndex {
    /// By (parent term, parent context): the runs of parent cells that hold a child term in a
    /// context of it, as `(cells, child term, child context)`.
    children: Edges,
    /// The variant term that stands for a context of a block term.
    effective: HashMap<(u32, u32), TermKey>,
}

impl ContextIndex {
    pub fn new(model: &Model) -> Self {
        let mut children = Edges::new();
        for (term, variants) in model.contexts.terms.iter().enumerate() {
            for variant in variants {
                for edge in &variant.edges {
                    children
                        .entry((edge.parent_term, edge.parent_context))
                        .or_default()
                        .push((edge.cells, term as u32, variant.key.ordinal));
                }
            }
        }
        let mut effective = HashMap::new();
        for (variant, contexts) in &model.variant_contexts {
            let base = model
                .terms
                .get(variant)
                .and_then(|t| t.variant_of)
                .unwrap_or(*variant);
            for context in contexts {
                effective.insert((base.0, *context), *variant);
            }
        }
        ContextIndex {
            children,
            effective,
        }
    }

    /// The context of the child term `child` at `cell` of `term` in its context `context`: the one
    /// whose edge from `(term, context)` holds the cell (0 when the model keeps no contexts).
    pub fn child_context(
        &self,
        term: TermKey,
        context: u32,
        cell: LocalCell,
        child: TermKey,
    ) -> u32 {
        self.children
            .get(&(term.0, context))
            .and_then(|edges| {
                edges
                    .iter()
                    .find(|(run, t, _)| *t == child.0 && run.start <= cell.0 && cell.0 < run.end)
                    .map(|(_, _, ctx)| *ctx)
            })
            .unwrap_or(0)
    }

    /// Count children by type and effective context at the boundaries of the two partitions.
    pub(super) fn child_weights(
        &self,
        ids: &super::ids::TermIds<'_>,
        term: TermKey,
        context: u32,
    ) -> std::collections::BTreeMap<(TermKey, u32), u128> {
        self.child_weights_at(
            term,
            context,
            ids.block(term).cells.len(),
            ids.child_run_starts(term),
            |cell| ids.child(term, cell),
        )
    }

    pub(super) fn child_weights_at(
        &self,
        term: TermKey,
        context: u32,
        end: usize,
        starts: &[LocalCell],
        child_at: impl Fn(LocalCell) -> TermKey,
    ) -> std::collections::BTreeMap<(TermKey, u32), u128> {
        let mut counts = std::collections::BTreeMap::new();
        for (cells, child, context) in self.child_spans_at(term, context, end, starts, child_at) {
            *counts.entry((child, context)).or_default() += cells.len() as u128;
        }
        counts
    }

    /// The shared partition of child ordinals by term type and effective context.
    pub(super) fn child_spans_at<'a>(
        &'a self,
        term: TermKey,
        context: u32,
        end: usize,
        starts: &[LocalCell],
        child_at: impl Fn(LocalCell) -> TermKey + 'a,
    ) -> impl Iterator<Item = (Range<usize>, TermKey, u32)> + 'a {
        let mut cuts: Vec<_> = starts.iter().map(|cell| cell.index()).collect();
        let mut edges: Vec<_> = self
            .children
            .get(&(term.0, context))
            .into_iter()
            .flatten()
            .filter(|(run, _, _)| !run.is_empty())
            .collect();
        edges.sort_by_key(|(run, _, _)| run.start);
        for (run, _, _) in &edges {
            cuts.push(end.min(run.start as usize));
            cuts.push(end.min(run.end as usize));
        }
        if !edges.is_empty() {
            cuts.sort_unstable();
            cuts.dedup();
        }
        cuts.push(end);
        let disjoint = edges
            .windows(2)
            .all(|pair| pair[0].0.end <= pair[1].0.start);
        let first = cuts[0];
        cuts.into_iter()
            .skip(1)
            .scan(first, |start, end| Some(std::mem::replace(start, end)..end))
            .filter(|span| !span.is_empty())
            .map(move |span| {
                let cell = LocalCell(span.start as u32);
                let child = child_at(cell);
                let child_context = if disjoint {
                    let skip = edges.partition_point(|(run, _, _)| run.end <= cell.0);
                    edges
                        .get(skip)
                        .filter(|(run, ty, _)| run.start <= cell.0 && *ty == child.0)
                        .map_or(0, |(_, _, value)| *value)
                } else {
                    // Preserve the existing first matching edge for overlapping historical runs.
                    self.child_context(term, context, cell, child)
                };
                (span, child, child_context)
            })
    }

    /// The term whose rows the context `context` of the block term `term` holds: the variant term
    /// when the context is a variant, else the block term.
    pub fn rows_term(&self, term: TermKey, context: u32) -> TermKey {
        self.effective
            .get(&(term.0, context))
            .copied()
            .unwrap_or(term)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::ids::TermIds;
    use fabric_verilog::block_tree::{BlockCell, BlockTree, BlockType};
    use std::collections::BTreeMap;

    #[test]
    fn child_weights_preserve_cell_types_and_the_first_matching_context() {
        let cells = ["a", "a", "b", "b", "a", "a", "b", "a"];
        let mut types = BTreeMap::new();
        for (name, children) in [("a", &[][..]), ("b", &[][..]), ("root", &cells[..])] {
            let cells = children
                .iter()
                .enumerate()
                .map(|(index, &child)| BlockCell {
                    local_name: index.to_string(),
                    segments: Vec::new(),
                    module_type: child.to_owned(),
                    original_module: child.to_owned(),
                    specification: None,
                    source: String::new(),
                })
                .collect();
            types.insert(
                name.to_owned(),
                BlockType {
                    original_module: name.to_owned(),
                    ports: Vec::new(),
                    cells,
                    placements: 1,
                    height: usize::from(name == "root"),
                },
            );
        }
        let tree = BlockTree {
            top: "root".to_owned(),
            types,
        };
        let ids = TermIds::new(&tree, "root").unwrap();
        let root = ids.root();
        let a = ids.child(root, LocalCell(0));
        let b = ids.child(root, LocalCell(2));
        let index = ContextIndex {
            children: HashMap::from([
                (
                    (root.0, 1),
                    vec![
                        (CellRun { start: 4, end: 6 }, a.0, 3),
                        (CellRun { start: 2, end: 3 }, b.0, 9),
                    ],
                ),
                (
                    (root.0, 2),
                    vec![
                        (CellRun { start: 1, end: 5 }, a.0, 7),
                        (CellRun { start: 0, end: 7 }, a.0, 3),
                        (CellRun { start: 2, end: 8 }, b.0, 9),
                    ],
                ),
            ]),
            effective: HashMap::new(),
        };
        for context in [0, 1, 2] {
            let mut expected = BTreeMap::new();
            for ordinal in 0..cells.len() {
                let cell = LocalCell(ordinal as u32);
                let child = ids.child(root, cell);
                *expected
                    .entry((child, index.child_context(root, context, cell, child)))
                    .or_default() += 1u128;
            }
            assert_eq!(index.child_weights(&ids, root, context), expected);
        }
    }
}
