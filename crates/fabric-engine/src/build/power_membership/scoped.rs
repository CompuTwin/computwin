//! Replay a declaring block's budget using the archived term hierarchy.
use super::{AuthoredPolicy, Scope};
use crate::build::scoped::evaluation_capture::Capture;
use crate::model_store::StoredModel;
use anyhow::{ensure, Context, Result};
use fabric_model::{
    normalized::{Model, TermKey},
    power::PowerBudgetAssessment,
};
use fabric_verilog::constraints::{ConstraintProperty, ConstraintValue};
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct Family {
    author: TermKey,
    placements: u64,
    relative: Vec<u32>,
    address: Scope,
    caps: Vec<u64>,
}

impl Family {
    pub(super) fn verify(
        &self,
        name: &str,
        policy: &AuthoredPolicy,
        scope: &Scope,
        budget: &PowerBudgetAssessment,
    ) -> Result<()> {
        ensure!(
            policy.declaring_term == self.author.0,
            "stored power budget {name} has the wrong declaring term"
        );
        ensure!(
            budget.placements == self.placements,
            "stored power budget {name} has the wrong placement count"
        );
        ensure!(
            scope.chain == self.address.chain,
            "stored power budget {name} has the wrong representative placement"
        );
        ensure!(
            scope.explicit == self.address.explicit && scope.sets == self.address.sets,
            "stored power budget {name} differs from its authored members"
        );
        ensure!(
            policy.caps_milliwatts == self.caps
                && self.caps.iter().copied().min() == Some(budget.effective_cap_milliwatts),
            "stored power budget {name} disagrees with its authored cap"
        );
        Ok(())
    }

    pub(super) fn contains(&self, model: &Model, chain: &[u32]) -> bool {
        chain
            .strip_suffix(self.relative.as_slice())
            .is_some_and(|prefix| term_at(model, model.root, prefix) == Some(self.author))
    }
}

#[derive(Default)]
struct Clauses<'a> {
    placements: u128,
    members: Option<BTreeSet<&'a str>>,
    caps: Vec<u64>,
}

pub(super) fn read(stored: &StoredModel) -> Result<Option<BTreeMap<String, Family>>> {
    let mut out = BTreeMap::new();
    if !Capture::has_scoped_power(stored) {
        return Ok(Some(out));
    }
    let model = &stored.model;
    let Some(capture) = Capture::read(stored)? else {
        return Ok(Some(out));
    };
    let Some(scoped) = capture.scoped_power_clauses(model)? else {
        return Ok(None);
    };
    if scoped.is_empty() {
        return Ok(Some(out));
    }
    let (first, counts) = placing_terms(model)?;
    let mut clauses: BTreeMap<_, Clauses<'_>> = BTreeMap::new();
    for clause in scoped {
        let selected = clauses
            .entry((clause.term, clause.obligation.target.as_str()))
            .or_default();
        selected.placements = clause.placements;
        match (clause.obligation.property, &clause.obligation.value) {
            (ConstraintProperty::PowerMembers, ConstraintValue::CellReferences { cells }) => {
                let names: BTreeSet<_> = cells.iter().map(String::as_str).collect();
                ensure!(
                    names.len() == cells.len() && !names.is_empty(),
                    "invalid saved scoped power-budget members"
                );
                if let Some(previous) = &selected.members {
                    ensure!(
                        *previous == names,
                        "conflicting saved scoped power-budget members"
                    );
                } else {
                    selected.members = Some(names);
                }
            }
            (ConstraintProperty::MaxPowerMilliwatts, ConstraintValue::Unsigned(cap)) => {
                selected.caps.push(*cap);
            }
            _ => anyhow::bail!("invalid saved scoped power budget"),
        }
    }
    for ((author, target), clauses) in clauses {
        let placements = counts.get(&author).copied().unwrap_or_default();
        ensure!(
            placements > 0
                && clauses.placements == placements
                && model.placement_counts.get(&author) == Some(&placements),
            "saved power-budget declaring term has the wrong placement count"
        );
        let relative = model
            .chain_of_path_from(author, target)
            .filter(|chain| !chain.is_empty())
            .context("invalid saved scoped power-budget target")?;
        let mut chain = first[&author].clone();
        chain.extend_from_slice(&relative);
        let name = model.chain_path(&chain)?;
        let names = clauses
            .members
            .context("missing saved scoped power members")?;
        let mut address = Scope {
            chain,
            explicit: Vec::new(),
            sets: Vec::new(),
        };
        for member in names {
            let path = model
                .chain_of_path_from(author, member)
                .context("invalid saved scoped power-budget member")?;
            let below = path
                .strip_prefix(relative.as_slice())
                .filter(|below| !below.is_empty())
                .context("saved scoped power-budget member is outside its scope")?;
            address.explicit.push(below.to_vec());
        }
        ensure!(
            out.insert(
                name,
                Family {
                    author,
                    placements: u64::try_from(placements)?,
                    relative,
                    address,
                    caps: clauses.caps,
                },
            )
            .is_none(),
            "ambiguous saved scoped power budget"
        );
    }
    Ok(Some(out))
}

fn term_at(model: &Model, mut term: TermKey, chain: &[u32]) -> Option<TermKey> {
    for &cell in chain {
        term = model.cells_of(term).get(cell as usize)?.child;
    }
    Some(term)
}

/// Each parent term is entered once, in the producer's depth-first cell order.
/// Reverse postorder then propagates the placement counts through the same DAG.
fn placing_terms(model: &Model) -> Result<(BTreeMap<TermKey, Vec<u32>>, BTreeMap<TermKey, u128>)> {
    fn visit(
        model: &Model,
        term: TermKey,
        chain: &mut Vec<u32>,
        first: &mut BTreeMap<TermKey, Vec<u32>>,
        finished: &mut Vec<TermKey>,
    ) {
        if first.contains_key(&term) {
            return;
        }
        first.insert(term, chain.clone());
        for (cell, placement) in model.cells_of(term).iter().enumerate() {
            chain.push(cell as u32);
            visit(model, placement.child, chain, first, finished);
            chain.pop();
        }
        finished.push(term);
    }
    let mut first = BTreeMap::new();
    let mut finished = Vec::new();
    visit(
        model,
        model.root,
        &mut Vec::new(),
        &mut first,
        &mut finished,
    );
    let mut counts = BTreeMap::from([(model.root, 1u128)]);
    for term in finished.into_iter().rev() {
        let weight = counts[&term];
        for cell in model.cells_of(term) {
            let count = counts.entry(cell.child).or_default();
            *count = count
                .checked_add(weight)
                .context("power-budget placement count overflow")?;
        }
    }
    Ok((first, counts))
}
