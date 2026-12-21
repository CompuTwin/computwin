//! Independent containment and authored rack-unit occupancy from captured facts.
use super::NativeInventoryInputs;
use anyhow::{bail, ensure, Context, Result};
use fabric_design::{
    constraints::{ConstraintProperty, ConstraintValue, ObjectKind},
    identity::HierarchyPath,
    root::StructuralRoot,
    specification::{BoundSpecification, ComponentKind, Unit},
};
use fabric_model::RackPlacement;
use std::collections::BTreeMap;

pub(super) fn check_containment(
    root: &StructuralRoot,
    derived: &BTreeMap<String, BoundSpecification>,
) -> Result<()> {
    for instance in &root.design.instances {
        let path = instance.path.canonical();
        let Some(child) = derived.get(&path) else {
            continue;
        };
        let parent = (1..instance.path.0.len()).rev().find_map(|depth| {
            derived.get(&HierarchyPath(instance.path.0[..depth].to_vec()).canonical())
        });
        if let Some(parent) = parent {
            let allowed = &parent.specification.containment.allowed_children;
            ensure!(
                allowed.is_empty() || allowed.contains(&child.specification.kind),
                "captured physical containment forbids child {path}"
            );
            let allowed = &child.specification.containment.allowed_parents;
            ensure!(
                allowed.is_empty() || allowed.contains(&parent.specification.kind),
                "captured physical containment forbids parent of {path}"
            );
        }
    }
    Ok(())
}

fn known_units(derived: &BTreeMap<String, BoundSpecification>, path: &str) -> Result<u64> {
    derived
        .get(path)
        .and_then(|bound| bound.facts.get("rack_units"))
        .filter(|fact| fact.unit == Unit::RackUnits)
        .and_then(|fact| fact.value)
        .filter(|value| *value > 0)
        .with_context(|| format!("rack placement requires known positive rack_units at {path}"))
}

pub(super) fn rack_units(
    inputs: &NativeInventoryInputs<'_>,
    derived: &BTreeMap<String, BoundSpecification>,
) -> Result<BTreeMap<String, RackPlacement>> {
    if !inputs
        .constraints
        .obligations
        .iter()
        .any(|clause| clause.property == ConstraintProperty::RackU)
    {
        return Ok(BTreeMap::new());
    }
    let paths = inputs
        .root
        .design
        .instances
        .iter()
        .map(|instance| (instance.path.canonical(), &instance.path))
        .collect::<BTreeMap<_, _>>();
    let mut placements = BTreeMap::new();
    let mut intervals = BTreeMap::<String, Vec<(u64, u64)>>::new();
    for clause in inputs
        .constraints
        .obligations
        .iter()
        .filter(|clause| clause.property == ConstraintProperty::RackU)
    {
        ensure!(
            clause.kind == ObjectKind::Cell && !clause.is_default && !clause.origins.is_empty(),
            "rack placement requires an authored cell clause"
        );
        let ConstraintValue::Unsigned(start) = clause.value else {
            bail!("rack placement start must be an integer");
        };
        ensure!(start > 0, "rack placement start must be positive");
        let target = derived
            .get(&clause.target)
            .context("rack placement target has no captured specification")?;
        ensure!(
            target.specification.kind.is_device(),
            "rack placement target is not supported rack equipment"
        );
        let path = paths
            .get(&clause.target)
            .context("rack placement target lacks a typed source identity")?;
        let rack = (1..path.0.len())
            .rev()
            .find_map(|depth| {
                let ancestor = HierarchyPath(path.0[..depth].to_vec()).canonical();
                derived
                    .get(&ancestor)
                    .filter(|bound| bound.specification.kind == ComponentKind::Rack)
                    .map(|_| ancestor)
            })
            .context("rack placement requires an explicit physical rack ancestor")?;
        let height = known_units(derived, &clause.target)?;
        let capacity = known_units(derived, &rack)?;
        let end = start
            .checked_add(height - 1)
            .context("rack placement arithmetic overflow")?;
        ensure!(
            end <= capacity,
            "rack placement exceeds captured rack capacity"
        );
        let placement = RackPlacement {
            rack_path: rack.clone(),
            start_u: start.try_into()?,
            height_u: height.try_into()?,
        };
        if let Some(previous) = placements.insert(clause.target.clone(), placement.clone()) {
            ensure!(
                previous == placement,
                "conflicting captured rack placements"
            );
        } else {
            intervals.entry(rack).or_default().push((start, end));
        }
    }
    for intervals in intervals.values_mut() {
        intervals.sort_unstable();
        ensure!(
            intervals.windows(2).all(|pair| pair[0].1 < pair[1].0),
            "captured rack placements overlap"
        );
    }
    Ok(placements)
}
