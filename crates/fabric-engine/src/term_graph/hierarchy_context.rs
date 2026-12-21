//! The existing native hierarchy context, projected from the placed hierarchy classes.
pub(super) mod definitions;
pub(super) mod inspect_checks;
pub(super) mod stream;
use crate::model_store::StoredModel;
use crate::verilog_placement::{HierarchyContext, ModeledScope};
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::{absolutize_str, Model, RowKey, Table, TermKey};
use fabric_model::{schema::NodeKind, GraphHierarchyNodeDef};
use fabric_verilog::constraints::{ConstraintProperty, ConstraintValue};
use fabric_verilog::hierarchy::HierarchyOrderProvenance;
use fabric_verilog::identity::{cell_segments, elaborated_local_name, HierarchyPath};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

pub(super) fn disclosure(stored: &StoredModel) -> Result<Option<Value>> {
    let model = &stored.model;
    if !model.present.contains(&Table::GraphHierarchy) || model.placement_counts.is_empty() {
        return Ok(None);
    }
    let authored = crate::build::scoped::hierarchy_clauses::placed(stored)?;
    ensure!(
        authored.is_some()
            || !model
                .root_facts
                .contains_key(crate::build::hierarchy_order::FACT),
        "This seal retains sibling slots without the original authored obligation identities."
    );
    ensure!(
        model.context_overrides.iter().all(|change| {
            !matches!(change.table, Table::GraphHierarchy | Table::PlacementFrames)
                && !(change.table == Table::Racks
                    && authored.is_some()
                    && change.pointer != "/position_3d")
        }),
        "This seal has placement-specific hierarchy context overrides."
    );
    let mut classes = BTreeMap::<_, Class>::new();
    for (key, value) in &model.rows {
        match key.table {
            Table::GraphHierarchy => {
                let node = hierarchy_node(value)?;
                ensure!(
                    node.kind != NodeKind::Row || authored.is_some(),
                    "This seal has physical rows without the authored RT_ROW target identities."
                );
                let projected_id = has_projected_local_id(model, key.term, &node)?;
                classes
                    .entry(key.term)
                    .or_default()
                    .nodes
                    .push((node, projected_id));
            }
            Table::PlacementFrames => classes.entry(key.term).or_default().frames.push(&key.key),
            Table::DeviceRackPlacements => classes
                .entry(key.term)
                .or_default()
                .equipment
                .push(&key.key),
            Table::Racks if authored.is_some() => {
                let path = value["id"]
                    .as_str()
                    .context("saved rack row has no identity")?;
                if let Some(row) = value["row"].as_str() {
                    classes
                        .entry(key.term)
                        .or_default()
                        .rack_rows
                        .push((path, row));
                }
            }
            _ => {}
        }
    }
    if let Some(racks) = crate::build::rack_hierarchy::RackHierarchy::from_model(model)? {
        let class = classes.entry(racks.owner()).or_default();
        for rank in 0..racks.len() {
            class
                .nodes
                .push((hierarchy_node(&racks.relative(racks.at(rank)?)?)?, false));
        }
    }
    let mut nodes = Vec::new();
    let mut scopes = Vec::new();
    let mut node_kinds = BTreeMap::new();
    let mut frames = Vec::new();
    let mut equipment = Vec::new();
    let mut rack_rows = BTreeMap::new();
    for (term, class) in classes {
        ensure!(
            model.terms[&term].variant_of.is_none(),
            "This seal has context-specific hierarchy classes."
        );
        for n in 0..model.placement_counts[&term] {
            let owner = model
                .family_path_at(term, n)?
                .context("saved hierarchy class has fewer placements than declared")?;
            for (row, projected_id) in &class.nodes {
                let mut node = row.clone();
                node.path = absolutize_str(&node.path, &owner);
                node.parent_path = node.parent_path.map(|path| absolutize_str(&path, &owner));
                let path = identity(model, &node.path)?;
                let local_id =
                    elaborated_local_name(&path.0).context("empty hierarchy identity")?;
                ensure!(
                    *projected_id || local_id == node.local_id,
                    "saved hierarchy local identity differs at {}",
                    node.path
                );
                ensure!(
                    node_kinds
                        .insert(node.path.clone(), node.kind.clone())
                        .is_none(),
                    "duplicate saved hierarchy node {}",
                    node.path
                );
                scopes.push(ModeledScope { path, local_id });
                nodes.push(node);
            }
            frames.extend(class.frames.iter().map(|key| absolutize_str(key, &owner)));
            equipment.extend(
                class
                    .equipment
                    .iter()
                    .map(|key| absolutize_str(key, &owner)),
            );
            for (rack, row) in &class.rack_rows {
                let rack = absolutize_str(rack, &owner);
                let row = absolutize_str(row, &owner);
                ensure!(
                    rack_rows.insert(rack, row).is_none(),
                    "duplicate saved rack row"
                );
            }
        }
    }
    ensure!(equipment.iter().all(|path| node_kinds.contains_key(path)),
        "This seal has supplemental rack-unit placements without complete authored target identities.");
    for node in &nodes {
        if let Some(parent) = &node.parent_path {
            ensure!(
                node.path
                    .strip_prefix(parent)
                    .is_some_and(|tail| tail.starts_with('/'))
                    && node_kinds.contains_key(parent),
                "invalid saved hierarchy parent for {}",
                node.path
            );
        }
    }
    let mut hierarchy = BTreeMap::new();
    for frame in frames {
        // The normalized row exists for an authored frame, including an identity frame.
        // A frame on an ordinary enclosing scope contributes poses, but no flat selector record.
        let path = identity(model, &frame)?;
        if node_kinds.get(&frame) == Some(&NodeKind::Rack) {
            hierarchy.insert(frame, path);
        }
    }
    let obligations = authored
        .as_ref()
        .map_or(&[][..], |set| set.obligations.as_slice());
    let mut row_scopes = BTreeMap::new();
    for clause in obligations
        .iter()
        .filter(|clause| clause.property == ConstraintProperty::Row)
    {
        let ConstraintValue::CellReferences { cells } = &clause.value else {
            anyhow::bail!("saved RT_ROW has no cell reference");
        };
        let [row] = cells.as_slice() else {
            anyhow::bail!("saved RT_ROW requires one row reference");
        };
        ensure!(
            node_kinds.get(row) == Some(&NodeKind::Row)
                && node_kinds.get(&clause.target) == Some(&NodeKind::Rack)
                && rack_rows.get(&clause.target) == Some(row),
            "authored RT_ROW on {} disagrees with the saved rack row",
            clause.target
        );
        let scope = identity(model, row)?;
        let rack = identity(model, &clause.target)?;
        ensure!(
            rack.0.len() > scope.0.len() && rack.0.starts_with(&scope.0),
            "saved rack row is not the typed ancestor of {}",
            clause.target
        );
        row_scopes.insert(row.clone(), scope);
        hierarchy.insert(clause.target.clone(), rack);
    }
    let sibling_order = crate::verilog_hierarchy_order::select(&nodes, &scopes, obligations)?;
    if authored.is_some() {
        let mut captured = HashMap::<_, BTreeMap<_, _>>::new();
        for node in &nodes {
            let decision = &sibling_order[&node.path];
            if matches!(
                decision.provenance,
                HierarchyOrderProvenance::Authored { .. }
            ) {
                captured
                    .entry(node.parent_path.clone().unwrap_or_default())
                    .or_default()
                    .insert(node.path.clone(), decision.sibling_order);
            }
        }
        ensure!(
            captured == crate::build::hierarchy_order::saved_pin_groups(model)?,
            "authored hierarchy targets disagree with the saved sibling slots"
        );
    }
    scopes.sort_by_cached_key(ModeledScope::source_order);
    Ok(Some(serde_json::to_value(HierarchyContext {
        hierarchy,
        modeled_scopes: scopes,
        sibling_order,
        row_scopes,
        ..Default::default()
    })?))
}

fn hierarchy_node(value: &Value) -> Result<GraphHierarchyNodeDef> {
    let mut value = value.clone();
    // The native decisions are selected from the typed identities of the group.
    value["sibling_order"] = 0.into();
    value["traversal_order"] = 0.into();
    Ok(serde_json::from_value(value)?)
}

#[derive(Default)]
struct Class<'a> {
    nodes: Vec<(GraphHierarchyNodeDef, bool)>,
    frames: Vec<&'a str>,
    rack_rows: Vec<(&'a str, &'a str)>,
    equipment: Vec<&'a str>,
}

/// A projected NVLink chip uses its component ID in the physical hierarchy. Its source-facing
/// scope still uses the elaborated local cell name. Prove the alias once per saved row class.
fn has_projected_local_id(
    model: &Model,
    term: TermKey,
    node: &GraphHierarchyNodeDef,
) -> Result<bool> {
    let kind = match node.kind {
        NodeKind::Gpu => "gpu_package",
        NodeKind::NvSwitch => "network_asic",
        _ => return Ok(false),
    };
    let mut instance_rows = model
        .rows
        .range(
            RowKey {
                term,
                table: Table::TopoInstances,
                key: String::new(),
            }..,
        )
        .take_while(|(key, _)| key.term == term && key.table == Table::TopoInstances);
    let parent = node.parent_path.as_deref().unwrap_or_default();
    let alias = node
        .path
        .strip_prefix(parent)
        .and_then(|tail| tail.strip_prefix('/'));
    let projected = alias.filter(|alias| {
        instance_rows.any(|(_, instance)| {
            instance["owner_path"] == parent && instance_has_nvlink_chip(instance, alias, kind)
        })
    });
    if let Some(expected) = projected {
        ensure!(
            node.local_id == expected,
            "saved projected component identity differs at {}",
            node.path
        );
    } else {
        ensure!(
            node.kind != NodeKind::Gpu,
            "saved GPU hierarchy node {} lacks its projected component",
            node.path
        );
    }
    Ok(projected.is_some())
}

fn instance_has_nvlink_chip(instance: &Value, alias: &str, kind: &str) -> bool {
    let Some(component) = instance["topology"]["components"]
        .as_array()
        .and_then(|components| {
            components
                .iter()
                .find(|part| part["id"] == alias && part["kind"] == kind)
        })
    else {
        return false;
    };
    instance["bindings"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|binding| {
            let endpoint = &binding["endpoint"];
            endpoint["component"] == alias
                && endpoint["port"].as_str().is_some_and(|port| {
                    component["port_modes"][port]
                        .as_array()
                        .is_some_and(|modes| {
                            !modes.is_empty()
                                && modes.iter().all(|mode| mode["protocol"] == "nvlink")
                        })
                })
        })
}

fn identity(model: &Model, target: &str) -> Result<HierarchyPath> {
    let chain = model
        .chain_of_path(target)
        .with_context(|| format!("saved hierarchy target has no cell identity: {target}"))?;
    let mut path = HierarchyPath::default();
    let mut term: TermKey = model.root;
    for cell in chain {
        let cell = &model.cells_of(term)[cell as usize];
        path.0.extend(cell_segments(&cell.name)?);
        term = cell.child;
    }
    ensure!(
        !path.0.is_empty() && path.canonical() == target,
        "invalid saved hierarchy cell path {target}"
    );
    Ok(path)
}
