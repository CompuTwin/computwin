//! Check saved local hierarchy identities and authored references without listing a family.
use super::{has_projected_local_id, hierarchy_node, identity};
use crate::build::{hierarchy_order, scoped::hierarchy_clauses};
use crate::model_store::StoredModel;
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::{absolutize_str, join, Model, Table, TermKey};
use fabric_model::schema::NodeKind;
use fabric_verilog::constraints::{ConstraintProperty, ConstraintValue, ScopedClause};
use fabric_verilog::identity::elaborated_local_name;
use std::collections::{BTreeMap, BTreeSet};

/// A single witness path supplies the absolute prefix for a local row. Actual row values are
/// returned as stored, including the separate context overrides; this is a diagnostic read.
fn witness(model: &Model, term: TermKey) -> Result<String> {
    if term == model.root {
        return Ok(String::new());
    }
    let path = if model.terms[&term].variant_of.is_some() {
        model.variant_path_at(term, 0)?
    } else {
        model.family_path_at(term, 0)?
    };
    path.context("saved hierarchy class has no placement")
}

pub fn check_hierarchy_definitions(stored: &StoredModel) -> Result<()> {
    let authored = hierarchy_clauses::classes(stored)?;
    check_with_classes(stored, authored.as_ref())
}

pub(super) fn check_with_classes(
    stored: &StoredModel,
    authored: Option<&hierarchy_clauses::Classes>,
) -> Result<()> {
    let model = &stored.model;
    ensure!(
        authored.is_some() || !model.root_facts.contains_key(hierarchy_order::FACT),
        "This seal retains sibling slots without the original authored obligation identities."
    );
    let mut owners = BTreeMap::new();
    let mut targets = BTreeSet::new();
    let mut racks = BTreeMap::new();
    for (key, row) in &model.rows {
        if key.table == Table::Racks {
            if let (Some(id), Some(placed_row)) = (row["id"].as_str(), row["row"].as_str()) {
                racks.insert((key.term, id), placed_row);
            }
            continue;
        }
        if key.table != Table::GraphHierarchy || model.placement_counts.get(&key.term) == Some(&0) {
            continue;
        }
        let node = hierarchy_node(row)?;
        ensure!(
            targets.insert((key.term, node.path.clone())),
            "duplicate saved hierarchy target in term {}",
            key.term.0
        );
        ensure!(
            authored.is_some() || node.kind != NodeKind::Row,
            "This seal has physical rows without the authored RT_ROW target identities."
        );
        let owner = match owners.entry(key.term) {
            std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::btree_map::Entry::Vacant(e) => e.insert(witness(model, key.term)?),
        };
        let path = absolutize_str(&node.path, owner);
        let typed = identity(model, &path)?;
        ensure!(
            has_projected_local_id(model, key.term, &node)?
                || elaborated_local_name(&typed.0).as_deref() == Some(node.local_id.as_str()),
            "saved hierarchy local identity differs at {path}"
        );
    }
    for (term, clause) in authored.into_iter().flat_map(BTreeMap::values) {
        let mut clause = clause.clone();
        if clause.scope.is_some() {
            clause = crate::constraint_blocks::placed_obligation(
                &ScopedClause::named(clause),
                &witness(model, *term)?,
            )?;
        }
        let chain = model
            .chain_of_path(&clause.target)
            .context("authored hierarchy target is absent")?;
        let mut ancestors = Vec::with_capacity(chain.len() + 1);
        let mut owner = String::new();
        let mut parent = model.root;
        ancestors.push((parent, owner.clone()));
        for ordinal in chain {
            let cell = &model.cells_of(parent)[ordinal as usize];
            owner = join(&owner, &cell.name);
            parent = cell.child;
            ancestors.push((parent, owner.clone()));
        }
        match (clause.property, &clause.value) {
            (ConstraintProperty::SiblingOrder, ConstraintValue::Unsigned(slot)) => {
                let groups = hierarchy_order::at_locations(
                    model,
                    ancestors.iter().map(|(term, path)| (*term, path.as_str())),
                )?;
                ensure!(
                    groups.values().any(|group| group
                        .get(&clause.target)
                        .is_some_and(|&saved| u64::from(saved) == *slot)),
                    "authored hierarchy targets disagree with the saved sibling slots"
                );
            }
            (ConstraintProperty::Row, ConstraintValue::CellReferences { cells }) => {
                let valid = ancestors.iter().any(|(base, owner)| {
                    let term = model.variant_term_at(owner).unwrap_or(*base);
                    let local = fabric_model::normalized::relativize_str(&clause.target, owner)
                        .unwrap_or_else(|| clause.target.clone());
                    racks.get(&(term, local.as_str())).is_some_and(|row| {
                        matches!(cells.as_slice(), [expected] if absolutize_str(row,owner) == *expected)
                    })
                });
                ensure!(
                    valid,
                    "authored RT_ROW on {} disagrees with the saved rack row",
                    clause.target
                );
            }
            _ => anyhow::bail!("invalid saved hierarchy authoring class"),
        }
    }
    Ok(())
}
