//! Expand scoped physical names at the current placed isolation judge's boundary.
//!
//! A clause and its origin remain owned by the declaring term. Before resolving the
//! judge's individual members we represent its placements by the same typed ranges as
//! the domain reader, so neither the evaluator nor SQLite stores a list of scope paths.

use crate::build::{
    ids::{LocalCell, TermIds},
    placement_runs::{chain_at, contexts_of, count, first_chain, Context as PlacementRange},
    wiring::Structure,
};
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::{Model, TermKey};
use fabric_verilog::{
    constraints::{ConstraintObligation, ConstraintProperty, Evaluated, ObjectKind},
    elaborate::BlockDesign,
};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, BinaryHeap},
};

pub(crate) fn is_plane_members(kind: ObjectKind, property: ConstraintProperty) -> bool {
    kind == ObjectKind::Plane && property == ConstraintProperty::PlaneElements
}

/// One authored clause, with every effective type that places its declaring block.
pub(crate) type ScopedClause = (Vec<TermKey>, ConstraintObligation);

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Binding {
    pub(crate) term: u32,
    pub(crate) definition: String,
}

#[derive(Default)]
pub(crate) struct Plan {
    pub(crate) clauses: Vec<ScopedClause>,
    pub(crate) bindings: BTreeMap<u32, Vec<Binding>>,
}

pub(crate) fn prepare(
    design: &BlockDesign,
    evaluated: &Evaluated,
    model: &Model,
) -> Result<Option<Plan>> {
    let mut selected = Vec::new();
    for entry in &evaluated.scoped {
        let clause = &entry.obligation;
        if !matches!(clause.kind, ObjectKind::Plane | ObjectKind::Contract) {
            continue;
        }
        if !is_plane_members(clause.kind, clause.property) || entry.has_set() {
            return Ok(None);
        }
        selected.push((entry.term, clause.as_obligation()?));
    }
    if selected.is_empty() {
        return Ok(Some(Plan::default()));
    }
    let ids = TermIds::new(&design.tree, &design.top)?;
    let needed: BTreeSet<_> = selected.iter().map(|(term, _)| TermKey(*term)).collect();
    let mut owners = owners_of(&ids, model, &needed)?;
    let mut bindings = BTreeMap::new();
    for author in needed {
        let effective = owners
            .get_mut(&author)
            .context("scoped plane has no effective terms")?;
        effective.sort_unstable();
        let weight = effective.iter().try_fold(0u128, |n, term| {
            n.checked_add(*model.placement_counts.get(term)?)
        });
        ensure!(
            weight == Some(ids.block(author).placements),
            "scoped plane member placements differ for {}",
            ids.name(author)
        );
        if effective.len() == 1 && model.terms[&effective[0]].label == ids.name(author) {
            continue;
        }
        bindings.insert(
            author.0,
            effective
                .iter()
                .map(|term| Binding {
                    term: term.0,
                    definition: model.terms[term].label.clone(),
                })
                .collect(),
        );
    }
    let clauses = selected
        .into_iter()
        .map(|(author, clause)| (owners[&TermKey(author)].clone(), clause))
        .collect();
    Ok(Some(Plan { clauses, bindings }))
}

/// Source specialization preserves cell identities. Pair the two trees once per type,
/// following the actual ordered cells even if a use of an authored term is now a new type.
fn owners_of(
    ids: &TermIds<'_>,
    model: &Model,
    needed: &BTreeSet<TermKey>,
) -> Result<BTreeMap<TermKey, Vec<TermKey>>> {
    let mut owners = BTreeMap::<_, Vec<_>>::new();
    let mut seen = BTreeMap::new();
    let mut pending = vec![(ids.root(), model.root)];
    while let Some((author, term)) = pending.pop() {
        if let Some(&previous) = seen.get(&term) {
            ensure!(
                previous == author,
                "a scoped isolation term has two authored definitions"
            );
            continue;
        }
        seen.insert(term, author);
        if needed.contains(&author) {
            owners.entry(author).or_default().push(term);
        }
        let children = model.cells_of(term);
        ensure!(
            children.len() == ids.block(author).cells.len(),
            "scoped isolation specialization changes the children of {}",
            ids.name(author)
        );
        let paths = ids.paths(author);
        for (slot, child) in children.iter().enumerate() {
            let cell = LocalCell(slot as u32);
            ensure!(
                paths.render(cell) == child.name,
                "scoped isolation specialization changes the cell identity of {}",
                ids.name(author)
            );
            pending.push((ids.child(author, cell), child.child));
        }
    }
    Ok(owners)
}

pub(super) fn ranges(model: &Model, owner: TermKey) -> Result<Vec<PlacementRange>> {
    let ranges = contexts_of(model, owner);
    let weight = ranges
        .iter()
        .try_fold(0u128, |n, range| n.checked_add(count(range)));
    ensure!(
        weight == model.placement_counts.get(&owner).copied() && !ranges.is_empty(),
        "scoped plane member term {} has no complete placement ranges",
        owner.0
    );
    Ok(ranges)
}

/// Keep the declaration order of placements even when separate range products interleave.
/// The heap holds one cursor per range. It never collects all the physical scope paths.
pub(super) fn visit(
    model: &Model,
    ranges: &[&PlacementRange],
    clause: &ConstraintObligation,
    into: &mut Vec<String>,
) -> Result<()> {
    let members = super::list(clause, "RT_PLANE_ELEMENTS")?;
    let counts: Vec<_> = ranges.iter().map(|range| count(range)).collect();
    let mut cursors: BinaryHeap<_> = ranges
        .iter()
        .enumerate()
        .map(|(index, range)| Reverse((first_chain(range), index, 0)))
        .collect();
    while let Some(Reverse((chain, index, rank))) = cursors.pop() {
        let placement = chain
            .into_iter()
            .map(|(parent, cell)| model.render_cell(parent, cell))
            .collect::<Vec<_>>()
            .join("/");
        for member in members {
            into.push(crate::constraint_blocks::placed_plane_member(
                &placement, member,
            )?);
        }
        let next = rank + 1;
        let limit = *counts
            .get(index)
            .context("scoped plane placement range is missing")?;
        if next < limit {
            cursors.push(Reverse((chain_at(ranges[index], next), index, next)));
        }
    }
    Ok(())
}
