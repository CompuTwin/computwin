//! Power budgets on the term track (RT-ARCH-1019, T8): `RT_POWER_MEMBERS` and
//! `RT_MAX_POWER_MILLIWATTS` over the scoped clauses, folded over the member sets, never listed.
//!
//! A budget is a scope cell, its members (cells of parts below it, named or a set) and a cap. The
//! members a set holds are walked as the set is stored: a node of the member DAG at one term, the
//! part at the node when it is a member itself, and runs of consecutive cells whose child node is
//! the same (a hall of 181 racks is one run). Members that share a specification and a power fact
//! are one group with a count and the first path in depth-first order; the sum is
//! [`super::power::fold_members`] in checked u128. The flat rules are kept: members lie strictly
//! below the scope, none holds another, one basis per budget, a stated power fact, the cap is the
//! least of the caps, and a budget over its cap is the fault.
use super::parts::Bound;
use super::power::{fold_members, MemberGroup};
use super::power_membership::Membership;
use super::set_nodes::SetArena;
use super::BuildCx;
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::TermKey;
use fabric_model::power::{PowerBasis, PowerBudgetAssessment};
use fabric_verilog::specification::{Scalar, Unit};
use std::collections::HashMap;

pub(super) mod saved_sets;

/// One kind of member of a budget: a specification and the power it states, with how many members
/// are of it and the first of them (a path below the set's term, in depth-first order).
#[derive(Debug, Clone)]
pub(super) struct Kind {
    pub(super) specification: String,
    pub(super) power_milliwatts: u64,
    pub(super) basis: PowerBasis,
    pub(super) count: u128,
    pub(super) first: String,
}

/// The kinds of the members a set holds below its node, in the order their first member appears.
pub(super) type Kinds = Vec<Kind>;

pub(super) fn merge(into: &mut Kinds, from: &Kinds, times: u128, prefix: &str) -> Result<()> {
    for kind in from {
        let first = if kind.first.is_empty() {
            prefix.to_owned()
        } else {
            format!("{prefix}/{}", kind.first)
        };
        let count = kind
            .count
            .checked_mul(times)
            .context("power budget arithmetic overflow")?;
        match into.iter_mut().find(|known| {
            known.specification == kind.specification
                && known.power_milliwatts == kind.power_milliwatts
        }) {
            Some(known) => {
                known.count = known
                    .count
                    .checked_add(count)
                    .context("power budget arithmetic overflow")?;
            }
            None => into.push(Kind {
                count,
                first,
                ..kind.clone()
            }),
        }
    }
    Ok(())
}

pub(super) fn bound_kind(
    bound: &fabric_verilog::specification::BoundSpecification,
    at: &str,
) -> Result<Kind> {
    let basis = bound
        .specification
        .facts
        .power_basis
        .with_context(|| format!("missing power_basis fact at {at}; fix its specification"))?;
    let quantity = bound
        .facts
        .get("power")
        .with_context(|| format!("missing power fact at {at}; fix its specification"))?;
    ensure!(
        quantity.unit == Unit::Milliwatts,
        "power fact at {at} must use integer milliwatts"
    );
    let declared = bound
        .specification
        .facts
        .power
        .as_ref()
        .with_context(|| format!("missing declared power fact at {at}"))?;
    ensure!(
        declared.unit == Unit::Milliwatts,
        "declared power fact at {at} must use milliwatts"
    );
    match &declared.value {
        Scalar::Literal { literal } => ensure!(
            quantity.value == Some(*literal),
            "captured power fact disagrees with declared literal at {at}"
        ),
        Scalar::Unknown { .. } => ensure!(
            quantity.value.is_none(),
            "captured power fact replaces an explicit unknown at {at}"
        ),
        Scalar::Parameter { .. } => {}
    }
    let power_milliwatts = quantity
        .value
        .with_context(|| format!("unknown power fact at {at}; fix its specification"))?;
    Ok(Kind {
        specification: bound.specification.id.clone(),
        power_milliwatts,
        basis,
        count: 1,
        first: String::new(),
    })
}

/// The kinds of the members of the set node `digest`, over its runs; `memo` keeps one answer per
/// node, so a run of equal cells is entered once.
pub(super) fn fold_set(
    arena: &SetArena,
    digest: &str,
    memo: &mut HashMap<String, Kinds>,
    part: &impl Fn(TermKey) -> Result<Kind>,
    name_of: &impl Fn(TermKey, super::LocalCell) -> String,
) -> Result<Kinds> {
    if let Some(known) = memo.get(digest) {
        return Ok(known.clone());
    }
    let view = arena.view(digest);
    let mut kinds = Kinds::new();
    if view.own {
        ensure!(
            view.runs.is_empty(),
            "overlapping ancestor/descendant power budget members: a member holds another"
        );
        kinds.push(part(view.term)?);
    }
    for (run, below) in &view.runs {
        let child = fold_set(arena, below, memo, part, name_of)?;
        let name = name_of(view.term, super::LocalCell(run.start));
        merge(&mut kinds, &child, u128::from(run.end - run.start), &name)?;
    }
    memo.insert(digest.to_owned(), kinds.clone());
    Ok(kinds)
}

/// Shared model-level power-budget derivation via `constraint_validation::derive_power_budgets`.
/// Handles root and scoped clauses, named and `PathSet` scopes, and cell-run multiplicities.
pub(crate) fn assess_with_membership_for_model(
    cx: &BuildCx<'_>,
    model: &fabric_model::normalized::Model,
) -> Result<(Vec<PowerBudgetAssessment>, Membership)> {
    let Some(evaluated) = cx.scoped() else {
        return Ok((Vec::new(), Membership::default()));
    };
    let clauses =
        super::constraint_validation::AuthoredPowerClause::from_evaluated(model, evaluated);
    let bound_of = |mut term: TermKey| -> Result<
        Option<std::sync::Arc<fabric_verilog::specification::BoundSpecification>>,
    > {
        while let Some(base) = model.terms.get(&term).and_then(|t| t.variant_of) {
            term = base;
        }
        let bound = cx.get::<Bound>(term)?;
        Ok(bound.as_ref().clone())
    };
    super::constraint_validation::derive_power_budgets_with_root(
        model,
        &clauses,
        &bound_of,
        Some(&evaluated.root),
    )
}

pub(super) fn merge_named(kinds: &mut Kinds, one: Kind) -> Result<()> {
    match kinds.iter_mut().find(|known| {
        known.specification == one.specification && known.power_milliwatts == one.power_milliwatts
    }) {
        Some(known) => {
            known.count = known
                .count
                .checked_add(1)
                .context("power budget arithmetic overflow")?;
        }
        None => kinds.push(one),
    }
    Ok(())
}

pub(super) fn join(prefix: &str, rel: &str) -> String {
    match (prefix.is_empty(), rel.is_empty()) {
        (true, _) => rel.to_owned(),
        (_, true) => prefix.to_owned(),
        _ => format!("{prefix}/{rel}"),
    }
}
