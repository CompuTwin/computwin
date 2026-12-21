//! The effective `RT_RACK_U` clauses, including source scope and origins, by placement class.
use crate::build::constraints::{nearest_ancestor, render_chain, resolve_from};
use crate::build::{BuildCx, Chain};
use crate::model_store::StoredModel;
use crate::term_graph::Val;
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::{Model, RowKey, Table, TermKey, REL};
use fabric_verilog::constraints::{
    ConstraintObligation, ConstraintOrigin, ConstraintProperty::RackU, ConstraintValue, ObjectKind,
};
use fabric_verilog::specification::ComponentKind;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub(crate) use crate::model_store::RACK_UNIT_CONSTRAINTS_FACT as FACT;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Class {
    cells: Vec<u32>,
    instances: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    placement: Option<Placement>,
    sources: Vec<ClauseSource>,
}

/// A published physical-model row whose `start_u` is the clause's value.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Placement {
    term: u32,
    key: String,
}

impl Placement {
    fn start_u(&self, model: &Model) -> Option<u64> {
        model
            .rows
            .get(&RowKey {
                term: TermKey(self.term),
                table: Table::DeviceRackPlacements,
                key: self.key.clone(),
            })?
            .get("start_u")?
            .as_u64()
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClauseSource {
    /// A block's scope relative to one placement of the class's term.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scope: Option<String>,
    origins: Vec<ConstraintOrigin>,
    is_default: bool,
    /// An authored value is stored only where the realized row cannot recover it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    value: Option<u64>,
}

fn first_placement(model: &Model, term: TermKey) -> Result<String> {
    if term == model.root {
        return Ok(String::new());
    }
    model
        .family_path_at(term, 0)?
        .context("rack-unit class term has no placement")
}

fn placed_row(
    cx: &BuildCx<'_>,
    model: &Model,
    chain: &Chain,
) -> Result<Option<(Placement, usize)>> {
    let Some(rack) = nearest_ancestor(cx, chain, ComponentKind::Rack)? else {
        return Ok(None);
    };
    let (parent, cell) = chain[rack];
    let rack_term = cx.ids().child(parent, cell);
    let materialized = if model.variant_contexts.is_empty() {
        rack_term
    } else {
        let path = render_chain(cx.ids(), &chain[..=rack]);
        model.variant_term_at(&path).unwrap_or(rack_term)
    };
    let target = render_chain(cx.ids(), &chain[rack + 1..]);
    Ok(Some((
        Placement {
            term: materialized.0,
            key: format!("{REL}/{target}"),
        },
        rack,
    )))
}

/// Verify that each chosen start is present in the normalized rack geometry of this build.
pub(crate) fn holds_selected(cx: &BuildCx<'_>, model: &Model) -> Result<bool> {
    let folded = cx.folded_placements();
    let choices = cx.placement_choices();
    if folded.is_empty() && choices.is_empty() {
        return Ok(false);
    }
    // A different start in the same rack term is a context override on its base row.
    let starts: BTreeMap<_, _> = model
        .context_overrides
        .iter()
        .filter(|row| row.table == Table::DeviceRackPlacements && row.pointer == "/start_u")
        .map(|row| ((row.term, row.context, row.key.as_str()), &row.value))
        .collect();
    let check_chain = |chain: &Chain, start_u: u64| -> Result<bool> {
        let Some((row, rack)) = placed_row(cx, model, chain)? else {
            return Ok(false);
        };
        let start = row.start_u(model).and_then(|base| {
            if starts.is_empty() {
                return Some(base);
            }
            let cells: Vec<_> = chain[..=rack].iter().map(|(_, cell)| cell.0).collect();
            let (_, context) = model.context_of_chain(&cells)?;
            starts
                .get(&(TermKey(row.term), context, row.key.as_str()))
                .map_or(Some(base), |value| value.as_u64())
        });
        Ok(start == Some(start_u))
    };
    if !folded.is_empty() {
        for pick in folded {
            if !check_chain(&pick.root_chain, pick.start_u)? {
                return Ok(false);
            }
        }
        return Ok(true);
    }
    for choice in choices {
        let Some(target) = resolve_from(cx, model.root, &choice.target)? else {
            return Ok(false);
        };
        if target.chain.is_empty() || !target.tail.is_empty() {
            return Ok(false);
        }
        if !check_chain(&target.chain, choice.start_u)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn relative_path(model: &Model, mut term: TermKey, cells: &[u32]) -> Result<String> {
    let mut parts = Vec::new();
    for &index in cells {
        let cell = model
            .cells_of(term)
            .get(index as usize)
            .context("missing rack-unit target cell")?;
        parts.push(cell.name.as_str());
        term = cell.child;
    }
    Ok(parts.join("/"))
}

pub(crate) fn disclosure(stored: &StoredModel) -> Result<Option<Value>> {
    let mut classes = Vec::new();
    let mut count = 0u128;
    for row in stored.graph.rows("term_fact") {
        let [Val::Int(term), Val::Text(name), Val::Text(text)] = row.as_slice() else {
            continue;
        };
        if name != FACT {
            continue;
        }
        let term = TermKey(u32::try_from(*term)?);
        let first_term_placement = first_placement(&stored.model, term)?;
        for class in serde_json::from_str::<Vec<Class>>(text)? {
            count = count
                .checked_add(class.instances.parse()?)
                .context("rack-unit target count overflow")?;
            let target = relative_path(&stored.model, term, &class.cells)?;
            let start_u = class
                .placement
                .as_ref()
                .and_then(|row| row.start_u(&stored.model));
            let obligations: Vec<_> = class
                .sources
                .into_iter()
                .map(|source| {
                    let value = source
                        .value
                        .or(start_u)
                        .context("missing retained rack-unit placement value")?;
                    Ok(ConstraintObligation {
                        target: target.clone(),
                        kind: ObjectKind::Cell,
                        property: RackU,
                        value: ConstraintValue::Unsigned(value),
                        origins: source.origins,
                        is_default: source.is_default,
                        scope: source.scope,
                    })
                })
                .collect::<Result<_>>()?;
            classes.push(json!({
                "term": term.0,
                "first_term_placement": first_term_placement,
                "cells": class.cells,
                "instances": class.instances,
                "obligations": obligations,
            }));
        }
    }
    Ok((!classes.is_empty()).then(|| {
        json!({
            "coverage": "term_suffix_classes",
            "target_count": count.to_string(),
            "classes": classes,
        })
    }))
}

/// Independently replay the authored literal rack assignments for every
/// affected rack context. Count the stored context populations against the
/// authored targets, and check capacity and overlap once per effective context.
pub fn saved_rack_unit_contexts_hold(stored: &StoredModel) -> Result<bool> {
    use crate::verilog_placement::{is_rack_equipment, rack_placement_of, rack_units_of};
    use fabric_model::RackPlacement;
    use std::collections::BTreeSet;

    let model = &stored.model;
    if model.context_overrides.is_empty() {
        return Ok(true);
    }
    if !model.variant_contexts.is_empty()
        || !model.placement_overrides.is_empty()
        || !crate::build::power_budget::rack_unit_contexts_preserve_wiring(model)
    {
        return Ok(false);
    }
    let Some(capture) = super::evaluation_capture::Capture::read(stored)? else {
        return Ok(false);
    };
    let Some(authored) = capture.literal_root_rack_units() else {
        return Ok(false);
    };
    let mut overrides = BTreeMap::new();
    let mut racks = BTreeSet::new();
    for row in &model.context_overrides {
        racks.insert(row.term);
        ensure!(
            overrides
                .insert((row.term, row.context, row.key.as_str()), &row.value)
                .is_none(),
            "repeated saved rack-unit context override"
        );
    }

    let mut bounds = BTreeMap::new();
    let mut bound_of = |term: TermKey| -> Result<_> {
        use std::collections::btree_map::Entry;
        if let Entry::Vacant(entry) = bounds.entry(term) {
            let bound = stored
                .bindings
                .terms
                .get(&term)
                .map(|id| {
                    crate::verilog_persistence::bound_from_tables(
                        &stored.bindings.specifications,
                        &stored.bindings.bindings,
                        id,
                    )
                })
                .transpose()?
                .map(std::sync::Arc::new);
            entry.insert(bound);
        }
        Ok(bounds[&term].clone())
    };
    let relative_rack = REL.to_string();
    let mut seen = BTreeSet::new();
    let mut occupancy = BTreeMap::<(TermKey, u32), BTreeMap<String, (u64, u64, u128)>>::new();
    for claim in authored {
        let ConstraintValue::Unsigned(start) = claim.value else {
            return Ok(false);
        };
        if claim.kind != ObjectKind::Cell
            || claim.scope.is_some()
            || !seen.insert(claim.target.as_str())
        {
            return Ok(false);
        }
        let chain = model
            .chain_of_path(&claim.target)
            .context("saved rack-unit target does not resolve")?;
        let mut term = model.root;
        let mut rack = None;
        for (depth, &ordinal) in chain.iter().enumerate() {
            if bound_of(term)?.is_some_and(|bound| bound.specification.kind == ComponentKind::Rack)
            {
                rack = Some((term, depth));
            }
            term = model.cells_of(term)[ordinal as usize].child;
        }
        let Some((owner, depth)) = rack else {
            return Ok(false);
        };
        if !racks.contains(&owner) {
            continue;
        }
        let (_, context) = model
            .context_of_chain(&chain[..depth])
            .context("saved rack-unit owner lacks a context")?;
        let prefix = model.chain_path(&chain[..depth])?;
        let relative = claim
            .target
            .strip_prefix(&prefix)
            .and_then(|tail| tail.strip_prefix('/'))
            .context("rack-unit target is outside its declaring rack")?;
        let key = fabric_model::normalized::join(&relative_rack, relative);
        let mut row = model
            .rows
            .get(&RowKey {
                term: owner,
                table: Table::DeviceRackPlacements,
                key: key.clone(),
            })
            .context("saved rack-unit target has no placement row")?
            .clone();
        if let Some(value) = overrides.get(&(owner, context, key.as_str())) {
            row["start_u"] = (*value).clone();
        }
        let placed: RackPlacement = serde_json::from_value(row)?;
        let owner_bound = bound_of(owner)?.context("missing rack-unit owner binding")?;
        let target_bound = bound_of(term)?.context("missing rack-unit equipment binding")?;
        ensure!(
            is_rack_equipment(&target_bound),
            "saved rack-unit target is not rack equipment"
        );
        let height = rack_units_of(&target_bound, &claim.target)?;
        let capacity = rack_units_of(&owner_bound, &prefix)?;
        ensure!(
            placed == rack_placement_of(&relative_rack, start, height, capacity)?,
            "saved rack-unit placement for {} differs from its authored assignment",
            claim.target
        );
        let span = occupancy
            .entry((owner, context))
            .or_default()
            .entry(key)
            .or_insert((start, start + (height - 1), 0));
        span.2 += 1;
    }
    for owner in racks {
        let anchors = model
            .rows
            .range(
                RowKey {
                    term: owner,
                    table: Table::DeviceRackPlacements,
                    key: String::new(),
                }..,
            )
            .take_while(|(row, _)| row.term == owner && row.table == Table::DeviceRackPlacements)
            .count();
        for i in 0..u32::try_from(model.contexts.terms[owner.0 as usize].len())? {
            let population = model.contexts.count(owner.0, i)?;
            let spans = occupancy
                .remove(&(owner, i))
                .context("missing authored rack-unit context assignments")?;
            ensure!(
                spans.len() == anchors && spans.values().all(|&(_, _, count)| count == population),
                "saved rack-unit context population differs from the authored assignments"
            );
            let mut ranges: Vec<_> = spans.into_values().collect();
            ranges.sort_unstable();
            ensure!(
                ranges.windows(2).all(|pair| pair[0].1 < pair[1].0),
                "saved authored rack placements overlap"
            );
        }
    }
    Ok(true)
}
