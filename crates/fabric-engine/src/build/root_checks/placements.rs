use super::{BuildCx, Chain, LocalCell, TermKey};
use crate::build::{
    constraints::{CellIndex, CellOrdinals},
    wiring::Structure,
};
use anyhow::Result;
use fabric_model::normalized::Model;
use std::{cell::RefCell, collections::HashMap};

/// Locate an exact path using the build's per-definition cell-name index.
pub(crate) fn find_chain(cx: &BuildCx<'_>, target: &str) -> Result<Option<Chain>> {
    exact_chain(cx, target, |term, rest| matching_children(cx, term, rest))
}

/// All child cells that match a complete prefix of the requested path.
pub(super) fn matching_children(
    cx: &BuildCx<'_>,
    term: TermKey,
    path: &str,
) -> Result<Vec<(LocalCell, usize)>> {
    let names = cx.get::<CellIndex>(term)?;
    Ok(matching_cells(path, |name| names.cells.matching(name)))
}

/// A saved cell borrows its name from its immutable definition. A variant
/// uses the same cell table and name index as its base.
pub(crate) struct PlacementNames<'a> {
    model: &'a Model,
    terms: RefCell<HashMap<TermKey, CellOrdinals<&'a str>>>,
}

impl<'a> PlacementNames<'a> {
    pub(crate) fn new(model: &'a Model) -> Self {
        Self {
            model,
            terms: RefCell::default(),
        }
    }

    pub(crate) fn find(&self, target: &str) -> Result<Option<Chain>> {
        exact_chain(self.model, target, |term, rest| {
            Ok(self.matching(term, rest))
        })
    }

    pub(super) fn matching(&self, term: TermKey, path: &str) -> Vec<(LocalCell, usize)> {
        let base = self
            .model
            .terms
            .get(&term)
            .and_then(|t| t.variant_of)
            .unwrap_or(term);
        let mut indices = self.terms.borrow_mut();
        let names = indices.entry(base).or_insert_with(|| {
            CellOrdinals::new(
                self.model
                    .cells_of(term)
                    .iter()
                    .map(|cell| cell.name.as_str()),
            )
        });
        matching_cells(path, |name| names.matching(name))
    }
}

fn matching_cells<I: IntoIterator<Item = LocalCell>>(
    rest: &str,
    mut named: impl FnMut(&str) -> I,
) -> Vec<(LocalCell, usize)> {
    // One generated cell name may contain several slash-separated scopes.
    let mut matches: Vec<_> = rest
        .match_indices('/')
        .map(|(at, _)| at)
        .chain(std::iter::once(rest.len()))
        .flat_map(|end| {
            super::count(|trips| trips.placement_name_probes += 1);
            named(&rest[..end]).into_iter().map(move |cell| (cell, end))
        })
        .collect();
    matches.sort_unstable_by_key(|&(cell, _)| cell);
    matches
}

fn exact_chain(
    structure: &dyn Structure,
    target: &str,
    mut matching: impl FnMut(TermKey, &str) -> Result<Vec<(LocalCell, usize)>>,
) -> Result<Option<Chain>> {
    fn descend(
        structure: &dyn Structure,
        term: TermKey,
        rest: &str,
        chain: &mut Chain,
        matching: &mut impl FnMut(TermKey, &str) -> Result<Vec<(LocalCell, usize)>>,
    ) -> Result<bool> {
        if rest.is_empty() || structure.cell_count(term) == 0 {
            return Ok(false);
        }
        for (cell, end) in matching(term, rest)? {
            chain.push((term, cell));
            if end == rest.len()
                || descend(
                    structure,
                    structure.child(term, cell),
                    &rest[end + 1..],
                    chain,
                    matching,
                )?
            {
                return Ok(true);
            }
            chain.pop();
        }
        Ok(false)
    }

    let mut chain = Vec::new();
    Ok(descend(
        structure,
        structure.root(),
        target,
        &mut chain,
        &mut matching,
    )?
    .then_some(chain))
}
