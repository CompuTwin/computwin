//! The stored hierarchy for default inspection. All keys below a definition are local to it.
use crate::build::{hierarchy_order, scoped::hierarchy_clauses};
use crate::model_store::StoredModel;
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::{Table, TermKey};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn hierarchy_row(table: Table) -> bool {
    matches!(
        table,
        Table::GraphHierarchy
            | Table::PlacementFrames
            | Table::DeviceRackPlacements
            | Table::ReferenceDesignators
    )
}

/// Project only the board facts borne by the topology's components.
fn board_constraints(row: &Value) -> Option<Value> {
    let components: Vec<_> = row["topology"]["components"]
        .as_array()?
        .iter()
        .filter(|part| {
            part["placement"].is_object()
                || part["no_connect"]
                    .as_array()
                    .is_some_and(|pads| !pads.is_empty())
        })
        .map(|part| {
            let visible = ["id", "parent_component", "placement", "no_connect"]
                .into_iter()
                .filter_map(|key| part.get(key).map(|value| (key.to_owned(), value.clone())))
                .collect();
            Value::Object(visible)
        })
        .collect();
    (!components.is_empty())
        .then(|| json!({"owner_path": row["owner_path"], "topology": {"components": components}}))
}

/// Describe the cell DAG, overrides and authored hierarchy facts directly from the sealed tables.
/// Cell ordinals are significant to the variant context edges. Variants inherit their base's body.
pub fn hierarchy_definitions(stored: &StoredModel) -> Result<Value> {
    Ok(hierarchy_inspection(stored)?.0)
}

/// The catalog and its independently checked hierarchy provenance. Other catalog rows are
/// available even when the source evidence does not prove the hierarchy reference.
pub fn hierarchy_inspection(stored: &StoredModel) -> Result<(Value, Result<()>)> {
    let (authored, check) = match hierarchy_clauses::classes(stored) {
        Ok(authored) => {
            let check = super::inspect_checks::check_with_classes(stored, authored.as_ref());
            (authored.filter(|_| check.is_ok()), check)
        }
        Err(error) => (None, Err(error)),
    };
    Ok((definitions(stored, authored.as_ref())?, check))
}

fn definitions(
    stored: &StoredModel,
    authored: Option<&hierarchy_clauses::Classes>,
) -> Result<Value> {
    let model = &stored.model;
    let census = model
        .placement_counts
        .values()
        .try_fold(0u128, |n, weight| n.checked_add(*weight))
        .context("saved hierarchy census overflow")?;
    ensure!(
        census.checked_sub(1) == Some(stored.instances),
        "saved hierarchy placement census differs"
    );

    let mut recovered: BTreeMap<TermKey, Vec<Value>> = BTreeMap::new();
    if !hierarchy_clauses::has_receipt(stored) {
        for (&order, (term, clause)) in authored.into_iter().flat_map(BTreeMap::iter) {
            recovered
                .entry(*term)
                .or_default()
                .push(json!({"order": order, "clause": clause}));
        }
    }
    let mut definitions = BTreeMap::<TermKey, Value>::new();
    for (&id, term) in &model.terms {
        let count = model
            .placement_counts
            .get(&id)
            .context("missing saved term placement count")?;
        let mut definition = json!({"label": term.label, "placements": count.to_string()});
        if let Some(base) = term.variant_of {
            definition["variant_of"] = base.0.into();
            definition["reason"] = json!(term.reason);
            definition["context_ordinals"] = json!(model.variant_contexts.get(&id));
        } else {
            definition["cells"] = Value::Array(
                model
                    .cells_of(id)
                    .iter()
                    .map(|cell| {
                        json!({
                            "name": cell.name,
                            "term": cell.child.0,
                            "module": cell.original_module,
                            "source": cell.source,
                            "specification": cell.specification,
                        })
                    })
                    .collect(),
            );
            if let Some(contexts) = model
                .contexts
                .terms
                .get(id.0 as usize)
                .filter(|v| !v.is_empty())
            {
                definition["contexts"] =
                    Value::Array(contexts.iter().map(context_definition).collect());
            }
        }
        if let Some(text) = stored
            .graph
            .term_fact(i64::from(id.0), hierarchy_clauses::FACT)
        {
            definition[hierarchy_clauses::FACT] = serde_json::from_str(text)?;
        } else if let Some(entries) = recovered.remove(&id) {
            definition[hierarchy_clauses::FACT] = Value::Array(entries);
        }
        definitions.insert(id, definition);
    }
    for (key, value) in &model.rows {
        let row = if key.table == Table::TopoInstances {
            let Some(board) = board_constraints(value) else {
                continue;
            };
            board
        } else if hierarchy_row(key.table) {
            value.clone()
        } else if key.table == Table::Racks && value.get("row").is_some_and(Value::is_string) {
            json!({"id": value["id"], "row": value["row"]})
        } else if key.table == Table::Switches {
            json!({"path": value["path"], "tier": value["tier"]})
        } else {
            continue;
        };
        let definition = definitions
            .get_mut(&key.term)
            .context("unknown hierarchy row owner")?;
        definition["rows"][key.table.name()][&key.key] = row;
    }
    if let Some(racks) = crate::build::rack_hierarchy::RackHierarchy::from_model(model)? {
        let definition = definitions
            .get_mut(&racks.owner())
            .context("unknown rack hierarchy owner")?;
        if racks
            .frontier_terms()
            .all(|(_, kind)| *kind == fabric_model::schema::NodeKind::Rack)
        {
            definition["ranked_rack_children"] = json!({
                "count": racks.len().to_string(),
                "rack_terms": racks.rack_terms().collect::<Vec<_>>(),
            });
        } else {
            definition["ranked_physical_children"] = json!({
                "count": racks.len().to_string(),
                "terms": racks.frontier_terms().map(|(term, kind)| json!({"term": term, "kind": kind})).collect::<Vec<_>>(),
            });
        }
    }
    for change in model
        .context_overrides
        .iter()
        .filter(|c| hierarchy_row(c.table) || c.table == Table::Racks && c.pointer == "/row")
    {
        let definition = definitions
            .get_mut(&change.term)
            .context("unknown hierarchy override owner")?;
        let overrides = definition
            .as_object_mut()
            .expect("term definition")
            .entry("context_overrides")
            .or_insert_with(|| Value::Array(Vec::new()));
        overrides
            .as_array_mut()
            .expect("override array")
            .push(json!({
                "context": change.context, "table": change.table.name(), "key": change.key,
                "pointer": change.pointer, "kind": change.kind.label(), "value": change.value
            }));
    }
    let definitions: BTreeMap<_, _> = definitions
        .into_iter()
        .map(|(id, definition)| (id.0, definition))
        .collect();
    let root = model
        .terms
        .get(&model.root)
        .context("missing root definition")?;
    let mut summary = json!({
        "count": definitions.len(), "root": root.label, "root_term": model.root.0,
        "definitions": definitions,
    });
    if let Some(pins) = model.root_facts.get(hierarchy_order::FACT) {
        summary[hierarchy_order::FACT] = pins.clone();
    }
    Ok(summary)
}

fn context_definition(context: &fabric_model::variants::Variant) -> Value {
    let edges: Vec<_> = context
        .edges
        .iter()
        .map(|edge| {
            json!({
                "parent_term": edge.parent_term,
                "parent_context": edge.parent_context,
                "start": edge.cells.start,
                "end": edge.cells.end,
            })
        })
        .collect();
    json!({
        "ordinal": context.key.ordinal,
        "placements": context.weight.to_string(),
        "facts_sha256": context.key.facts,
        "edges": edges,
    })
}
