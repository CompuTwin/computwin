//! Exact placements of the cable routes accepted by the physical route fold.
use super::{relative_target, PlacementClass, StoredPositions, StoredRoutes};
use crate::build::constraints::{resolve, resolve_from};
use crate::build::{BuildCx, Chain};
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::Model;
use fabric_model::{CableRouteAssignment, FabricDef};
use fabric_verilog::constraints::ConstraintProperty::RoutePolicy;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const FACT: &str = "fixed_route_assignment_classes";
pub(crate) const DISCLOSURE: &str = "cable_route_assignments";

pub(super) struct PolicyPlacement {
    pub index: usize,
    pub class: PlacementClass,
    pub representative: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StoredAssignmentClass {
    chain: Vec<u32>,
    ranges: Vec<Option<[u32; 2]>>,
    placements: u64,
}

enum Policy {
    Root(String),
    Scoped(usize),
}

pub(super) fn capture(
    cx: &BuildCx<'_>,
    model: &Model,
    policies: Vec<PolicyPlacement>,
    assignments: &[CableRouteAssignment],
) -> Result<Vec<StoredAssignmentClass>> {
    let constraints = cx
        .scoped()
        .context("fixed route assignments lack their constraints")?;
    let mut declarations = BTreeMap::<Chain, Policy>::new();
    for clause in &constraints.root.obligations {
        if clause.property == RoutePolicy {
            let target = resolve(cx, &clause.target)?.context("missing fixed route cable")?;
            declarations.insert(target.chain, Policy::Root(clause.target.clone()));
        }
    }
    for (index, clause) in constraints.scoped.iter().enumerate() {
        if clause.obligation.property == RoutePolicy {
            let target = relative_target(cx, index, clause)?;
            let target = resolve_from(cx, fabric_model::normalized::TermKey(clause.term), &target)?
                .context("missing scoped fixed route cable")?;
            declarations
                .entry(target.chain)
                .or_insert(Policy::Scoped(index));
        }
    }

    let mut by_clause = BTreeMap::<usize, Vec<PolicyPlacement>>::new();
    for policy in policies {
        by_clause.entry(policy.index).or_default().push(policy);
    }
    let mut classes = Vec::new();
    for (chain, policy) in &declarations {
        // A shorter policy suffix selects the same cable in every occurrence of its term.
        // It therefore owns all occurrences of the longer path, including any root duplicate.
        if (1..chain.len()).any(|offset| declarations.contains_key(&chain[offset..])) {
            continue;
        }
        match policy {
            Policy::Root(cable) => classes.push(class_of(cx, cable, None, assignments)?),
            Policy::Scoped(index) => {
                let mut count = 0u128;
                for placed in by_clause.remove(index).unwrap_or_default() {
                    count = count
                        .checked_add(placed.class.placements)
                        .context("fixed route class count overflow")?;
                    classes.push(class_of(
                        cx,
                        &placed.representative,
                        Some(placed.class),
                        assignments,
                    )?);
                }
                ensure!(
                    count == model.placement_counts[&chain[0].0],
                    "fixed route policy classes do not cover their term"
                );
            }
        }
    }
    classes.sort_unstable_by(|a, b| a.chain.cmp(&b.chain));
    ensure!(
        !classes.is_empty(),
        "fixed route assignments have no placement classes"
    );
    Ok(classes)
}

fn class_of(
    cx: &BuildCx<'_>,
    cable: &str,
    scope: Option<PlacementClass>,
    assignments: &[CableRouteAssignment],
) -> Result<StoredAssignmentClass> {
    assignment_of(assignments, cable)?;
    let chain: Vec<_> = resolve(cx, cable)?
        .context("cannot locate a fixed route cable")?
        .chain
        .into_iter()
        .map(|(_, cell)| cell.0)
        .collect();
    let (mut ranges, placements) = match scope {
        Some(scope) => {
            ensure!(
                scope.chain.len() == scope.ranges.len()
                    && scope
                        .chain
                        .iter()
                        .map(|c| c.0)
                        .eq(chain.iter().copied().take(scope.chain.len())),
                "fixed route cable lies outside its policy class"
            );
            (
                scope
                    .ranges
                    .into_iter()
                    .map(|range| range.map(|(start, end)| [start, end]))
                    .collect::<Vec<_>>(),
                u64::try_from(scope.placements)?,
            )
        }
        None => (Vec::new(), 1),
    };
    ranges.extend(
        chain[ranges.len()..]
            .iter()
            .map(|&cell| Some([cell, cell + 1])),
    );
    Ok(StoredAssignmentClass {
        chain,
        ranges,
        placements,
    })
}

fn assignment_of<'a>(
    assignments: &'a [CableRouteAssignment],
    cable: &str,
) -> Result<&'a CableRouteAssignment> {
    let index = assignments
        .binary_search_by(|row| row.cable_id.as_str().cmp(cable))
        .ok()
        .with_context(|| format!("fixed route class has no assignment for {cable}"))?;
    Ok(&assignments[index])
}

/// Root route policies each name one exact cable. Older seals may omit
/// the class fact. A recorded class must cover precisely that singleton.
pub(crate) fn exact_named_root_classes(
    model: &Model,
    assignments: &[CableRouteAssignment],
    mut resolve: impl FnMut(&str) -> Result<Vec<u32>>,
) -> Result<bool> {
    let Some(value) = model.root_facts.get(FACT) else {
        return Ok(true);
    };
    let Ok(held) = serde_json::from_value::<Vec<StoredAssignmentClass>>(value.clone()) else {
        return Ok(false);
    };
    let mut expected = assignments
        .iter()
        .map(|row| resolve(&row.cable_id))
        .collect::<Result<Vec<_>>>()?;
    expected.sort_unstable();
    Ok(held.len() == expected.len()
        && held.iter().zip(expected).all(|(class, chain)| {
            class.placements == 1
                && class.chain == chain
                && class.ranges.len() == chain.len()
                && class.ranges.iter().zip(chain).all(|(range, cell)| {
                    cell.checked_add(1)
                        .is_some_and(|end| *range == Some([cell, end]))
                })
        }))
}

struct Assignments<'a> {
    rows: Vec<(StoredAssignmentClass, &'a CableRouteAssignment)>,
    count: u128,
}

impl<'a> Assignments<'a> {
    fn read(model: &Model, assignments: &'a [CableRouteAssignment]) -> Result<Option<Self>> {
        let Some(value) = model.root_facts.get(FACT) else {
            return Ok(None);
        };
        let mut count = 0u128;
        let mut rows = Vec::new();
        for class in serde_json::from_value::<Vec<StoredAssignmentClass>>(value.clone())? {
            ensure!(
                !class.chain.is_empty()
                    && class.chain.len() == class.ranges.len()
                    && class.placements > 0,
                "invalid fixed route class shape"
            );
            let cable = model.chain_path(&class.chain)?;
            count = count
                .checked_add(u128::from(class.placements))
                .context("fixed route assignment count overflow")?;
            rows.push((class, assignment_of(assignments, &cable)?));
        }
        ensure!(!rows.is_empty(), "empty fixed route assignment class fact");
        Ok(Some(Self { rows, count }))
    }
}

pub(crate) fn disclosure(model: &Model, routes: &StoredRoutes) -> Result<Option<Value>> {
    let Some(held) = Assignments::read(model, &routes.assignments)? else {
        return Ok(None);
    };
    let classes: Vec<_> = held
        .rows
        .into_iter()
        .map(|(class, assignment)| {
            json!({
                "assignment": assignment,
                "chain": class.chain,
                "ranges": class.ranges,
                "instances": class.placements.to_string(),
            })
        })
        .collect();
    Ok(Some(json!({
        "coverage": "placement_classes",
        "assignment_count": held.count.to_string(),
        "classes": classes,
    })))
}

fn covers(model: &Model, class: &StoredAssignmentClass, cable: &[u32]) -> bool {
    if class.chain.len() != cable.len() {
        return false;
    }
    let mut term = model.root;
    for ((&cell, &first), &range) in cable.iter().zip(&class.chain).zip(&class.ranges) {
        let cells = model.cells_of(term);
        let child = cells[cell as usize].child;
        if child != cells[first as usize].child
            || range.is_some_and(|[start, end]| cell < start || cell >= end)
        {
            return false;
        }
        term = child;
    }
    true
}

/// The requested flat view has already listed all cable endpoints. Populate their exact
/// assignments from the placement classes. Compact consumers use [`disclosure`] directly.
pub(super) fn for_flat_view(
    model: &Model,
    routes: &StoredRoutes,
    fabric: &FabricDef,
) -> Result<Option<Vec<CableRouteAssignment>>> {
    let Some(held) = Assignments::read(model, &routes.assignments)? else {
        return Ok(None);
    };
    if held.count == held.rows.len() as u128 {
        let mut assignments: Vec<_> = held.rows.into_iter().map(|(_, row)| row.clone()).collect();
        assignments.sort_unstable_by(|a, b| a.cable_id.cmp(&b.cable_id));
        return Ok(Some(assignments));
    }
    let cables: BTreeSet<_> = fabric
        .connectors
        .iter()
        .filter_map(|c| c.authored_cable_id.as_deref())
        .collect();
    let paths = StoredPositions::from_rows(model, Vec::new());
    let mut results = Vec::new();
    for cable in cables {
        let Some((chain, tail)) = paths.resolve(cable) else {
            continue;
        };
        if !tail.is_empty() {
            continue;
        }
        let mut matches = held
            .rows
            .iter()
            .filter(|(class, _)| covers(model, class, &chain));
        if let Some((_, assignment)) = matches.next() {
            ensure!(
                matches.next().is_none(),
                "overlapping fixed route classes for {cable}"
            );
            let mut assignment = (*assignment).clone();
            assignment.cable_id = cable.to_owned();
            results.push(assignment);
        }
    }
    ensure!(
        results.len() as u128 == held.count,
        "fixed route classes do not cover the flat cable assignments"
    );
    Ok(Some(results))
}
