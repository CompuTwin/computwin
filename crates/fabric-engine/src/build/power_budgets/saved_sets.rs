//! Replay a root budget's cell selector against the archived module tree.
use super::{bound_kind, fold_members, fold_set, join, MemberGroup};
use crate::build::{
    power_membership::{Membership, Scope},
    scoped::evaluation_capture::Capture,
    set_nodes::{saved_cell_inventory, SetArena},
    LocalCell,
};
use crate::model_store::StoredModel;
use anyhow::{ensure, Context, Result};
use fabric_model::power::{PowerBudgetAssessment, PowerMemberAssessment};
use std::collections::HashMap;

pub(in crate::build) fn check(
    stored: &StoredModel,
    selection: &Membership,
    address: &Scope,
    budget: PowerBudgetAssessment,
) -> Result<Option<PowerBudgetAssessment>> {
    let model = &stored.model;
    if !model.variant_contexts.is_empty()
        || !model.context_overrides.is_empty()
        || !model.placement_overrides.is_empty()
        || !address.explicit.is_empty()
    {
        return Ok(None);
    }
    let Some(capture) = Capture::read(stored)? else {
        return Ok(None);
    };
    let Some((selector, cap)) = capture.root_power_set(model.root.0, &budget.scope) else {
        return Ok(None);
    };
    ensure!(
        budget.effective_cap_milliwatts == cap,
        "stored power budget differs from its captured cap"
    );
    ensure!(
        model.chain_path(&address.chain)? == budget.scope,
        "stored power-budget scope path differs from its address"
    );
    let (inventory, slots) = saved_cell_inventory(model)?;
    let mut arena = SetArena::new();
    // The captured selector is a cell query and visits no bus members.
    let selected = arena
        .add_ref(&inventory, selector, 0, &slots)?
        .context("captured power-budget selector has no members")?;
    let mut digest = selected.digest.as_str();
    for &cell in &address.chain {
        digest = arena
            .only_below(digest, LocalCell(cell))
            .context("captured power-budget selector falls outside its scope")?;
    }
    ensure!(
        address.sets.len() == 1 && address.sets[0] == digest && !arena.view(digest).own,
        "stored power-budget selection differs from its captured selector"
    );
    let mut expected = Membership::default();
    expected.record_set(&arena, digest);
    ensure!(
        expected
            .nodes
            .iter()
            .all(|(key, node)| selection.nodes.get(key) == Some(node)),
        "stored power-budget member runs differ from their captured selector"
    );
    let kinds = fold_set(
        &arena,
        digest,
        &mut HashMap::new(),
        &|term| {
            let binding = stored
                .bindings
                .terms
                .get(&term)
                .context("unbound power-budget member")?;
            let bound = crate::verilog_persistence::bound_from_tables(
                &stored.bindings.specifications,
                &stored.bindings.bindings,
                binding,
            )?;
            bound_kind(&bound, &model.terms[&term].label)
        },
        &|term, cell| model.cells_of(term)[cell.0 as usize].name.clone(),
    )?;
    let mut groups = Vec::new();
    let mut members = Vec::new();
    for kind in kinds {
        let cell = join(&budget.scope, &kind.first);
        groups.push(MemberGroup {
            first: cell.clone(),
            count: kind.count,
            power_milliwatts: kind.power_milliwatts,
            basis: kind.basis,
        });
        members.push(PowerMemberAssessment {
            cell,
            specification: kind.specification,
            count: u64::try_from(kind.count)?,
            power_milliwatts: kind.power_milliwatts,
        });
    }
    let (basis, used) = fold_members(&budget.scope, &groups)?;
    let proved = PowerBudgetAssessment {
        scope: budget.scope.clone(),
        basis,
        members,
        used_milliwatts: u64::try_from(used)?,
        effective_cap_milliwatts: cap,
        placements: 1,
    };
    ensure!(
        proved == budget && used <= u128::from(cap),
        "stored power-budget assessment differs from its selected parts"
    );
    Ok(Some(proved))
}
