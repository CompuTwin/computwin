//! Placements covered by an enclosing owner's topology and placements that own their own.

use super::base_of;
use crate::build::{
    constraints::Whole,
    internal::{role, skips_descent},
    scoped::ScopedParents,
    BuildCx, DenseKey, LocalCell,
};
use anyhow::{ensure, Result};
use fabric_model::normalized::{Model, TermKey};
use fabric_model::variants::{merge_chains, runs_of, ContextEdge, Variant, VariantTable};
use std::collections::BTreeSet;
use std::sync::Arc;

const OUTSIDE: usize = 0;
const INSIDE: usize = 1;

#[derive(Clone, Copy)]
struct Descent {
    enters: bool,
    owns_children: bool,
}

/// Inherit a claim only through the same boundaries that the owner's universe walks.
struct Coverage(Vec<Descent>);

impl Coverage {
    fn new(cx: &BuildCx<'_>, owners: &BTreeSet<TermKey>) -> Result<Self> {
        cx.ids()
            .keys()
            .map(|term| {
                Ok(Descent {
                    enters: role(cx, term)?.1,
                    owns_children: owners.contains(&term) && !skips_descent(cx, term)?,
                })
            })
            .collect::<Result<_>>()
            .map(Self)
    }

    fn child(&self, parent: TermKey, child: TermKey, state: usize) -> usize {
        usize::from(
            self.0[child.index()].enters
                && (state == INSIDE || self.0[parent.index()].owns_children),
        )
    }

    fn outside(&self, cx: &BuildCx<'_>) -> Vec<u128> {
        let ids = cx.ids();
        let mut weights = vec![[0, 0]; ids.len()];
        weights[ids.root().index()][OUTSIDE] = 1;
        for level in ids.levels().iter().rev() {
            for &term in level {
                let at = weights[term.index()];
                for slot in 0..ids.block(term).cells.len() {
                    let child = ids.child(term, LocalCell(slot as u32));
                    for state in [OUTSIDE, INSIDE] {
                        let next = self.child(term, child, state);
                        weights[child.index()][next] += at[state];
                    }
                }
            }
        }
        weights.into_iter().map(|weight| weight[OUTSIDE]).collect()
    }
}

pub(super) fn uncovered(cx: &BuildCx<'_>, owners: &BTreeSet<TermKey>) -> Result<Vec<u128>> {
    Ok(Coverage::new(cx, owners)?.outside(cx))
}

/// Counts follow authored cells once per term. Context runs are held only if
/// the same owner has placements both inside and outside another universe.
pub(super) struct OwnerPlacements {
    counts: Vec<u128>,
    mixed: BTreeSet<TermKey>,
    contexts: Option<Arc<VariantTable>>,
}

impl OwnerPlacements {
    pub(super) fn new(
        cx: &BuildCx<'_>,
        model: &Model,
        owners: &BTreeSet<TermKey>,
        totals: &[u128],
    ) -> Result<Self> {
        let coverage = Coverage::new(cx, owners)?;
        let counts = coverage.outside(cx);
        let mixed: BTreeSet<_> = owners
            .iter()
            .copied()
            .filter(|term| counts[term.index()] != 0 && counts[term.index()] < totals[term.index()])
            .collect();
        let contexts = if mixed.is_empty() {
            None
        } else {
            let out = context_paths(cx, model, &coverage)?;
            for &term in &mixed {
                let selected: u128 = out.terms[term.index()]
                    .iter()
                    .step_by(2)
                    .map(|ctx| ctx.weight)
                    .sum();
                ensure!(
                    selected == counts[term.index()],
                    "island owner contexts have different weights at {}",
                    cx.ids().name(term)
                );
            }
            Some(Arc::new(out))
        };
        Ok(Self {
            counts,
            mixed,
            contexts,
        })
    }

    pub(super) fn contains(&self, term: TermKey) -> bool {
        self.counts[term.index()] != 0
    }

    pub(super) fn select(
        &self,
        model: &Model,
        base: TermKey,
        effective: TermKey,
        context: Option<u32>,
    ) -> Option<SelectedPlacements> {
        if !self.mixed.contains(&base) {
            return None;
        }
        let table = Arc::clone(self.contexts.as_ref().expect("mixed owner contexts"));
        let contexts = &table.terms[base.index()];
        let ordinals = if let Some(context) = context {
            vec![context]
        } else if let Some(selected) = model.variant_contexts.get(&effective) {
            selected.clone()
        } else {
            let assigned: BTreeSet<u32> = model
                .variant_contexts
                .iter()
                .filter(|(variant, _)| base_of(model, **variant) == base)
                .flat_map(|(_, assigned)| assigned.iter().copied())
                .collect();
            contexts
                .iter()
                .step_by(2)
                .map(|context| context.key.ordinal / 2)
                .filter(|ordinal| !assigned.contains(ordinal))
                .collect()
        };
        let ordinals: Vec<_> = ordinals
            .into_iter()
            .map(|ordinal| ordinal * 2)
            .filter(|&ordinal| contexts[ordinal as usize].weight != 0)
            .collect();
        Some(SelectedPlacements {
            table,
            base,
            ordinals,
        })
    }
}

/// Intersect existing context edges with the coverage state. An inside
/// placement can lead to an outside child at a physical descent boundary, so
/// retain both states in the temporary table. The even ordinal is the
/// outside part of the original context. Empty parts are never traversed.
fn context_paths(cx: &BuildCx<'_>, model: &Model, coverage: &Coverage) -> Result<VariantTable> {
    let ids = cx.ids();
    let plain = if model.contexts.terms.is_empty() {
        Some(cx.get::<ScopedParents>(Whole)?)
    } else {
        None
    };
    let mut out = VariantTable {
        terms: vec![Vec::new(); ids.len()],
    };
    for level in ids.levels().iter().rev() {
        for &term in level {
            let split = |ordinal: u32, source: &[ContextEdge]| -> Result<[Variant; 2]> {
                let mut weights = [u128::from(term == ids.root()), 0];
                let mut selected = [Vec::new(), Vec::new()];
                for edge in source {
                    let parent = TermKey(edge.parent_term);
                    for state in [OUTSIDE, INSIDE] {
                        let parent_context = edge.parent_context as usize * 2 + state;
                        let count = out.terms[parent.index()][parent_context].weight;
                        if count == 0 {
                            continue;
                        }
                        let child_state = coverage.child(parent, term, state);
                        weights[child_state] += count * u128::from(edge.cells.len());
                        selected[child_state].push(ContextEdge {
                            parent_context: parent_context.try_into()?,
                            ..edge.clone()
                        });
                    }
                }
                let outside = u32::try_from(u64::from(ordinal) * 2)?;
                Ok([OUTSIDE, INSIDE].map(|state| {
                    let mut variant = Variant::new(
                        term.0,
                        Vec::new(),
                        weights[state],
                        Vec::new(),
                        std::mem::take(&mut selected[state]),
                    );
                    variant.key.ordinal = outside + state as u32;
                    variant
                }))
            };
            out.terms[term.index()] = if let Some(parents) = &plain {
                let edges: Vec<_> = parents[term.index()]
                    .iter()
                    .flat_map(|(p, cells)| {
                        runs_of(cells.iter().map(|cell| cell.0).collect())
                            .into_iter()
                            .map(|cells| ContextEdge {
                                parent_term: p.0,
                                parent_context: 0,
                                cells,
                            })
                    })
                    .collect();
                split(0, &edges)?.into()
            } else {
                let mut contexts = Vec::new();
                for context in &model.contexts.terms[term.index()] {
                    contexts.extend(split(context.key.ordinal, &context.edges)?);
                }
                contexts
            };
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SelectedPlacements {
    table: Arc<VariantTable>,
    base: TermKey,
    ordinals: Vec<u32>,
}

impl SelectedPlacements {
    pub(super) fn count(&self) -> u128 {
        self.ordinals
            .iter()
            .map(|&ordinal| self.table.terms[self.base.index()][ordinal as usize].weight)
            .sum()
    }

    pub(super) fn paths(&self, model: &Model, limit: usize) -> Result<Vec<String>> {
        let streams = self
            .ordinals
            .iter()
            .map(|&ordinal| self.table.chains(self.base.0, ordinal))
            .collect();
        merge_chains(streams)
            .take(limit)
            .map(|chain| model.chain_path(&chain))
            .collect()
    }
}
