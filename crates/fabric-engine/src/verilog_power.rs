//! Explicit source-bound power accounting, independent of workload estimates.
use anyhow::{ensure, Context, Result};
use fabric_verilog::{
    constraints::{ConstraintProperty, ConstraintSet, ConstraintValue, ObjectKind},
    elaborate::ElaboratedDesign,
    identity::HierarchyPath,
    specification::Unit,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub use fabric_model::power::{
    PowerBudgetAssessment, PowerBudgetDisclosure, PowerMemberAssessment,
};

/// Captured typed identities plus recomputable assessments, never checked authority.
/// Only budget scopes and their explicit members are retained, not all HDL cells.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PowerBudgets {
    pub hierarchy: BTreeMap<String, HierarchyPath>,
    pub assessments: Vec<PowerBudgetAssessment>,
}

impl PowerBudgets {
    /// Every assessed budget with its one near-cap verdict, in assessment order.
    pub fn disclosures(&self) -> Result<Vec<PowerBudgetDisclosure>> {
        self.assessments
            .iter()
            .map(PowerBudgetDisclosure::assess)
            .collect()
    }
}

pub(crate) fn is_power(property: ConstraintProperty) -> bool {
    matches!(
        property,
        ConstraintProperty::PowerMembers | ConstraintProperty::MaxPowerMilliwatts
    )
}

pub(crate) fn evaluate(
    design: &ElaboratedDesign,
    components: &crate::verilog::BoundComponents,
    constraints: &ConstraintSet,
) -> Result<PowerBudgets> {
    let required = targets(constraints);
    if required.is_empty() {
        return Ok(PowerBudgets::default());
    }
    let mut hierarchy = BTreeMap::new();
    for instance in &design.instances {
        let id = instance.path.canonical();
        if required.contains(id.as_str()) {
            ensure!(
                hierarchy.insert(id, instance.path.clone()).is_none(),
                "duplicate power accounting identity"
            );
        }
    }
    assess_hierarchy(hierarchy, components, constraints)
}

pub(crate) fn targets(constraints: &ConstraintSet) -> BTreeSet<&str> {
    let mut required = BTreeSet::new();
    for clause in constraints
        .obligations
        .iter()
        .filter(|clause| is_power(clause.property))
    {
        required.insert(clause.target.as_str());
        if let ConstraintValue::CellReferences { cells } = &clause.value {
            required.extend(cells.iter().map(String::as_str));
        }
    }
    required
}

pub(crate) fn assess_hierarchy(
    hierarchy: BTreeMap<String, HierarchyPath>,
    components: &crate::verilog::BoundComponents,
    constraints: &ConstraintSet,
) -> Result<PowerBudgets> {
    let assessments = reassess(&hierarchy, components, constraints)?;
    Ok(PowerBudgets {
        hierarchy,
        assessments,
    })
}

fn reassess(
    hierarchy: &BTreeMap<String, HierarchyPath>,
    components: &crate::verilog::BoundComponents,
    constraints: &ConstraintSet,
) -> Result<Vec<PowerBudgetAssessment>> {
    let mut groups = BTreeMap::<String, Vec<_>>::new();
    for clause in constraints
        .obligations
        .iter()
        .filter(|clause| is_power(clause.property))
    {
        ensure!(
            clause.kind == ObjectKind::Cell,
            "{}: {} requires a cell scope",
            clause.source_description(),
            clause.property.name()
        );
        groups
            .entry(clause.target.clone())
            .or_default()
            .push(clause);
    }
    let mut witnessed = BTreeSet::new();
    let mut assessments = Vec::new();
    for (scope, clauses) in groups {
        let origins = clauses
            .iter()
            .map(|clause| format!("{} {}", clause.source_description(), clause.property.name()))
            .collect::<Vec<_>>()
            .join("; ");
        let assessment = (|| -> Result<PowerBudgetAssessment> {
            let scope_path = hierarchy
                .get(&scope)
                .context("missing typed power budget scope")?;
            ensure!(
                scope_path.canonical() == scope && !scope_path.0.is_empty(),
                "power budget scope identity mismatch"
            );
            witnessed.insert(scope.clone());
            let mut members = None;
            let mut cap = None;
            for clause in &clauses {
                match (&clause.property, &clause.value) {
                    (
                        ConstraintProperty::PowerMembers,
                        ConstraintValue::CellReferences { cells },
                    ) => {
                        ensure!(
                            !cells.is_empty(),
                            "power budget requires explicit nonempty membership"
                        );
                        let unique: BTreeSet<_> = cells.iter().cloned().collect();
                        ensure!(unique.len() == cells.len(), "duplicate power budget member");
                        if let Some(previous) = &members {
                            ensure!(
                                *previous == unique,
                                "conflicting exact power budget membership"
                            );
                        } else {
                            members = Some(unique);
                        }
                    }
                    (
                        ConstraintProperty::MaxPowerMilliwatts,
                        ConstraintValue::Unsigned(value),
                    ) => {
                        cap = Some(cap.map_or(*value, |old: u64| old.min(*value)));
                    }
                    _ => anyhow::bail!(
                        "invalid typed power budget clause {}",
                        clause.property.name()
                    ),
                }
            }
            let members = members.context("power budget cap requires explicit RT_POWER_MEMBERS")?;
            let effective_cap_milliwatts =
                cap.context("power budget membership requires RT_MAX_POWER_MILLIWATTS")?;
            let mut paths = Vec::new();
            for cell in &members {
                let path = hierarchy
                    .get(cell)
                    .with_context(|| format!("missing typed member identity {cell}"))?;
                ensure!(
                    path.canonical() == *cell,
                    "power budget member identity mismatch at {cell}"
                );
                ensure!(
                    path.0.len() > scope_path.0.len() && path.0.starts_with(&scope_path.0),
                    "power budget member {cell} is outside scope {scope}"
                );
                witnessed.insert(cell.clone());
                paths.push((path, cell));
            }
            paths.sort();
            for pair in paths.windows(2) {
                ensure!(
                    !pair[1].0.0.starts_with(&pair[0].0.0),
                    "overlapping ancestor/descendant power budget members {} and {}",
                    pair[0].1,
                    pair[1].1
                );
            }
            let mut basis = None;
            // The members that share a specification and a power fact are one group, first member
            // in path order (RT-ARCH-1019); members are visited in canonical order.
            let mut groups: Vec<(crate::build::power::MemberGroup, String)> = Vec::new();
            for cell in members {
                let bound = components
                    .get(&cell)
                    .with_context(|| format!("missing physical specification for power member {cell}"))?;
                let declared_basis = bound
                    .specification
                    .facts
                    .power_basis
                    .with_context(|| format!("missing power_basis fact at {cell}; fix its specification"))?;
                if let Some(previous) = basis {
                    ensure!(
                        previous == declared_basis,
                        "mixed configured/rated power bases in budget {scope} at {cell}"
                    );
                } else {
                    basis = Some(declared_basis);
                }
                let quantity = bound
                    .facts
                    .get("power")
                    .with_context(|| format!("missing power fact at {cell}; fix its specification"))?;
                ensure!(
                    quantity.unit == Unit::Milliwatts,
                    "power fact at {cell} must use integer milliwatts"
                );
                let declared = bound
                    .specification
                    .facts
                    .power
                    .as_ref()
                    .with_context(|| format!("missing declared power fact at {cell}"))?;
                ensure!(
                    declared.unit == Unit::Milliwatts,
                    "declared power fact at {cell} must use milliwatts"
                );
                match &declared.value {
                    fabric_verilog::specification::Scalar::Literal { literal } => ensure!(
                        quantity.value == Some(*literal),
                        "captured power fact disagrees with declared literal at {cell}"
                    ),
                    fabric_verilog::specification::Scalar::Unknown { .. } => ensure!(
                        quantity.value.is_none(),
                        "captured power fact replaces an explicit unknown at {cell}"
                    ),
                    fabric_verilog::specification::Scalar::Parameter { .. } => {}
                }
                let power_milliwatts = quantity
                    .value
                    .with_context(|| format!("unknown power fact at {cell}; fix its specification"))?;
                let specification = bound.specification.id.clone();
                match groups
                    .iter_mut()
                    .find(|(g, s)| *s == specification && g.power_milliwatts == power_milliwatts)
                {
                    Some((group, _)) => group.count += 1,
                    None => groups.push((
                        crate::build::power::MemberGroup {
                            first: cell,
                            count: 1,
                            power_milliwatts,
                            basis: declared_basis,
                        },
                        specification,
                    )),
                }
            }
            let folded: Vec<_> = groups.iter().map(|(group, _)| group.clone()).collect();
            let (_, used) = crate::build::power::fold_members(&scope, &folded)?;
            let used_milliwatts =
                u64::try_from(used).ok().context("power budget arithmetic overflow")?;
            let assessed: Vec<PowerMemberAssessment> = groups
                .into_iter()
                .map(|(group, specification)| PowerMemberAssessment {
                    cell: group.first,
                    specification,
                    count: u64::try_from(group.count).expect("a count of members fits u64"),
                    power_milliwatts: group.power_milliwatts,
                })
                .collect();
            if used_milliwatts > effective_cap_milliwatts {
                return Err(crate::verilog_constraints::ConstraintRejection::new(
                    format!(
                        "power budget {scope} uses {used_milliwatts} mW, exceeding {effective_cap_milliwatts} mW"
                    ),
                )
                .with_obligations(clauses.iter().copied(), constraints)
                .into());
            }
            Ok(PowerBudgetAssessment {
                scope: scope.clone(),
                basis: basis.context("missing power basis")?,
                members: assessed,
                used_milliwatts,
                effective_cap_milliwatts,
                placements: 1,
            })
        })()
        .with_context(|| format!("power budget {scope}: {origins}"))?;
        assessments.push(assessment);
    }
    ensure!(
        witnessed.len() == hierarchy.len(),
        "unreferenced typed power budget hierarchy context"
    );
    Ok(assessments)
}
