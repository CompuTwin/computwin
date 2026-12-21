//! A shared passive circuit within each placement of one enclosing term.
use super::{
    named_net_ends, ranked_choices_in_with_failure, Attached, BlockChoices, CableChoices,
    ModeFailureSite, ModeSource,
};
use crate::build::{least, parts::Bound, placement_runs, BuildCx, LocalCell};
use anyhow::{Context, Result};
use fabric_model::normalized::TermKey;
use fabric_verilog::{
    constraints::{ConstraintSet, ObjectKind},
    specification::ComponentKind,
};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) struct ClosingTerm {
    pub(crate) term: TermKey,
    branches: BTreeMap<TermKey, LocalCell>,
}

impl ClosingTerm {
    /// Every declaring type must have exactly one child occurrence for
    /// every placing occurrence of this term. The joint selection then
    /// has one physical scope and no inherited root cable clauses.
    pub(crate) fn find<'a>(
        source: &impl ModeSource,
        terms: impl Iterator<Item = TermKey>,
        count_of: impl Fn(TermKey) -> u128,
        root: &ConstraintSet,
        blocks: &BTreeMap<TermKey, &'a ConstraintSet>,
    ) -> Option<Self> {
        if blocks.len() < 2
            || root
                .obligations
                .iter()
                .any(|clause| clause.kind == ObjectKind::Net)
        {
            return None;
        }
        let mut found = None;
        for term in terms {
            let placements = count_of(term);
            if placements < 2 {
                continue;
            }
            let mut branches = BTreeMap::new();
            let mut complete = true;
            for index in 0..source.cell_count(term) {
                let cell = LocalCell(index as u32);
                let child = source.child(term, cell);
                if blocks.contains_key(&child)
                    && (count_of(child) != placements || branches.insert(child, cell).is_some())
                {
                    complete = false;
                    break;
                }
            }
            if complete && branches.len() == blocks.len() {
                if found.is_some() {
                    return None;
                }
                found = Some(Self { term, branches });
            }
        }
        found
    }

    /// At least two different authored child scopes must actually apply a
    /// hard requirement to the same cable outside those children. Old
    /// independent declaring classes keep their previous replay.
    pub(crate) fn shares_hard_cable(
        &self,
        source: &impl ModeSource,
        blocks: &BTreeMap<TermKey, &ConstraintSet>,
        mut attached: impl FnMut(&str) -> Result<Option<Vec<Attached>>>,
    ) -> Result<bool> {
        let mut by_cable = BTreeMap::new();
        for (&author, &branch) in &self.branches {
            let owner = source.render_cell(self.term, branch);
            for clause in &blocks[&author].obligations {
                if !super::hard_requirement(clause.property) {
                    continue;
                }
                let name = least::join(&owner, &clause.target);
                let Some(ends) = attached(&name)? else {
                    return Ok(false);
                };
                let cables: BTreeSet<_> = ends
                    .iter()
                    .filter(|end| end.kind == ComponentKind::Cable)
                    .map(|end| end.leaf.chain.as_slice())
                    .collect();
                let mut cables = cables.into_iter();
                let (Some(cable), None) = (cables.next(), cables.next()) else {
                    return Ok(false);
                };
                if cable.first() != Some(&branch)
                    && by_cable
                        .insert(cable.to_vec(), author)
                        .is_some_and(|earlier| earlier != author)
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub(crate) fn constraints(
        &self,
        source: &impl ModeSource,
        root: &ConstraintSet,
        blocks: &BTreeMap<TermKey, &ConstraintSet>,
        prefix: &str,
    ) -> Result<ConstraintSet> {
        let scopes: Vec<_> = self
            .branches
            .iter()
            .map(|(&author, &branch)| {
                (
                    least::join(prefix, &source.render_cell(self.term, branch)),
                    blocks[&author],
                )
            })
            .collect();
        super::merge_shared_path_constraints(root, &scopes)
    }
}

pub(super) fn select(
    cx: &BuildCx<'_>,
    root: &ConstraintSet,
    declarations: &BTreeMap<TermKey, ConstraintSet>,
    objectives: &[String],
) -> Result<Option<BlockChoices>> {
    let blocks = declarations
        .iter()
        .map(|(&term, clauses)| (term, clauses))
        .collect();
    let Some(closing) = ClosingTerm::find(
        cx,
        cx.ids().keys(),
        |term| cx.ids().block(term).placements,
        root,
        &blocks,
    ) else {
        return Ok(None);
    };
    let attached = |name: &str| named_net_ends(cx, closing.term, name);
    if !closing.shares_hard_cable(cx, &blocks, attached)? {
        return Ok(None);
    }
    let prefix =
        least::natural_prefix(cx, closing.term).context("joint passive path has no placement")?;
    let solve =
        |prefix: &str, failure: &mut Option<ModeFailureSite>| -> Result<Option<CableChoices>> {
            let constraints = closing.constraints(cx, root, &blocks, prefix)?;
            ranked_choices_in_with_failure(
                cx,
                closing.term,
                prefix,
                &constraints,
                objectives,
                attached,
                |term| Ok(cx.get::<Bound>(term)?.as_ref().clone()),
                Some(failure),
            )
        };
    let mut failure = None;
    let modes = match solve(&prefix, &mut failure) {
        Err(error) if matches!(failure, Some(ModeFailureSite::Cable(_))) => {
            let lexical = super::repeated::first_lexical_placement(
                cx,
                &placement_runs::contexts_of(cx, closing.term),
            )?;
            if lexical == prefix {
                return Err(error);
            }
            solve(&lexical, &mut failure)?
        }
        other => other?,
    };
    Ok(modes.map(|modes| BlockChoices::Joint {
        authors: blocks
            .keys()
            .map(|&term| (term, cx.ids().name(term).to_owned()))
            .collect(),
        owner: closing.term,
        definition: cx.ids().name(closing.term).to_owned(),
        modes,
    }))
}
