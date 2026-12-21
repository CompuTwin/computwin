//! Physical Row ownership across logical scopes, proved from local child placements.
use anyhow::{Context, Result};
use fabric_engine::model_store::StoredModel;
use fabric_model::normalized::{Model, RowKey, Table, TermKey, REL};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn has_bound_scope(stored: &StoredModel) -> bool {
    stored.bindings.terms.values().any(|binding| {
        specification(stored, binding).is_some_and(|spec| spec["kind"] == "topology_scope")
    })
}

fn specification<'a>(stored: &'a StoredModel, binding: &str) -> Option<&'a Value> {
    let binding = stored.bindings.bindings.get(binding)?;
    let id = binding["specification_id"].as_str()?;
    stored.bindings.specifications.get(id)
}

/// Prove the normalized layout where the Row stores its Rack records. Each
/// record names a typed Rack child through zero or more typed logical scopes.
pub(super) fn hold(stored: &StoredModel) -> Result<bool> {
    let model = &stored.model;
    if !model.placement_overrides.is_empty() {
        return Ok(false);
    }
    let owner = REL.to_string();
    let mut kinds = BTreeMap::new();
    for (&term, binding) in &stored.bindings.terms {
        let spec = specification(stored, binding)
            .context("a stored hierarchy binding has no specification")?;
        let Some(kind @ ("row" | "topology_scope" | "rack")) = spec["kind"].as_str() else {
            continue;
        };
        kinds.insert(term, kind);
        if kind == "topology_scope" {
            let Some(role) = spec.get("topology_scope").filter(|role| role.is_string()) else {
                return Ok(false);
            };
            if model.rows.get(&RowKey {
                term,
                table: Table::TopologyScopes,
                key: owner.clone(),
            }) != Some(role)
            {
                return Ok(false);
            }
        }
    }
    if !kinds.values().any(|kind| *kind == "row") {
        return Ok(model.rows.iter().all(|(key, value)| match key.table {
            Table::Racks => value["row"].is_null(),
            Table::GraphHierarchy => value["kind"] != "row",
            _ => true,
        }));
    }
    if !unique_rows(model, &kinds) {
        return Ok(false);
    }

    // Check both directions of the hierarchy-to-cell relation, once per
    // definition. The physical rows remain distinct from the logical scopes.
    let mut typed_cells = BTreeMap::new();
    for (&term, cells) in &model.cells {
        for cell in cells {
            if let Some(&kind) = kinds.get(&cell.child) {
                if typed_cells
                    .insert((term, cell.name.as_str()), kind)
                    .is_some()
                {
                    return Ok(false);
                }
            }
        }
    }
    let mut declared = BTreeMap::new();
    let mut racks = BTreeMap::<_, u128>::new();
    let mut rack_ids = BTreeSet::new();
    for (key, value) in &model.rows {
        if key.table == Table::GraphHierarchy {
            let Some(kind @ ("row" | "topology_scope" | "rack")) = value["kind"].as_str() else {
                continue;
            };
            let Some(path) = value["path"].as_str() else {
                return Ok(false);
            };
            let name = if key.term == model.root {
                if !value["parent_path"].is_null() {
                    return Ok(false);
                }
                path
            } else if value["parent_path"] == owner {
                let Some(name) = below_owner(path) else {
                    return Ok(false);
                };
                name
            } else {
                return Ok(false);
            };
            if declared.insert((key.term, name), kind).is_some() {
                return Ok(false);
            }
        } else if key.table == Table::Racks {
            if kinds.get(&key.term) != Some(&"row") || value["row"] != owner {
                return Ok(false);
            }
            let Some(path) = value["id"].as_str().and_then(below_owner) else {
                return Ok(false);
            };
            if !rack_ids.insert((key.term, path)) {
                return Ok(false);
            }
            let Some(chain) = model.chain_of_path_from(key.term, path) else {
                return Ok(false);
            };
            let Some((&last, scopes)) = chain.split_last() else {
                return Ok(false);
            };
            let mut term = key.term;
            for &local in scopes {
                term = model.cells_of(term)[local as usize].child;
                if kinds.get(&term) != Some(&"topology_scope") {
                    return Ok(false);
                }
            }
            let rack = model.cells_of(term)[last as usize].child;
            if kinds.get(&rack) != Some(&"rack") {
                return Ok(false);
            }
            let Some(&count) = model.placement_counts.get(&key.term) else {
                return Ok(false);
            };
            let copies = racks.entry(rack).or_default();
            *copies = copies
                .checked_add(count)
                .context("saved rack placement count overflow")?;
        }
    }
    Ok(typed_cells == declared
        && !racks.is_empty()
        && kinds
            .into_iter()
            .filter(|(_, kind)| *kind == "rack")
            .all(|(term, _)| racks.get(&term) == model.placement_counts.get(&term)))
}

fn below_owner(path: &str) -> Option<&str> {
    let relative = path.strip_prefix(REL)?.strip_prefix('/')?;
    relative
        .split('/')
        .all(|part| !part.is_empty())
        .then_some(relative)
}

/// A term has at most two incoming states, regardless of how many placements
/// it has. Encountering a second physical Row makes ownership ambiguous.
fn unique_rows(model: &Model, kinds: &BTreeMap<TermKey, &str>) -> bool {
    let mut seen = BTreeSet::from([(model.root, false)]);
    let mut pending = vec![(model.root, false)];
    while let Some((term, under_row)) = pending.pop() {
        let row = kinds.get(&term) == Some(&"row");
        if row && under_row {
            return false;
        }
        for cell in model.cells_of(term) {
            let state = (cell.child, under_row || row);
            if seen.insert(state) {
                pending.push(state);
            }
        }
    }
    true
}
