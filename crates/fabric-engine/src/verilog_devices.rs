//! Explicit device specification membership and preference evidence.
pub(crate) mod scoped;
use crate::verilog_constraints::ConstraintRejection;
use anyhow::{bail, ensure, Context, Result};
use fabric_verilog::{
    constraints::{ConstraintProperty, ConstraintSet, ConstraintValue, ObjectKind},
    specification::{ComponentKind, SpecificationRegistry},
};
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, collections::BTreeSet};

/// A ranked actual device choice, separate from cable-mode/stock assessments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DevicePreferenceAssessment {
    pub device: String,
    pub specification: String,
    pub rank: u64,
    /// Producer origin of the one `RT_PREFERRED_DEVICE` clause that ranked it
    /// (RT-ARCH-124); rechecked on reload.
    pub sources: Vec<fabric_verilog::constraints::ConstraintOrigin>,
}

/// One ranked specification for a disjoint range of placements. Each hop names its
/// parent term and the half-open range of child-cell ordinals.
#[derive(Serialize)]
pub struct DevicePreferenceClass {
    pub placement: Vec<(u32, u32, u32)>,
    pub assessment: DevicePreferenceAssessment,
}

pub(crate) fn is_device_choice(property: ConstraintProperty) -> bool {
    matches!(
        property,
        ConstraintProperty::AllowedDevices | ConstraintProperty::PreferredDevice
    )
}

#[derive(Debug, Clone)]
pub(crate) enum Choices {
    Absolute(Vec<DevicePreferenceAssessment>),
    Scoped(Vec<u64>),
}
impl Default for Choices {
    fn default() -> Self {
        Self::Absolute(Vec::new())
    }
}
impl Choices {
    pub(crate) fn ranks(&self) -> Vec<u64> {
        match self {
            Self::Absolute(a) => a.iter().map(|a| a.rank).collect(),
            Self::Scoped(r) => r.clone(),
        }
    }
    pub(crate) fn is_empty(&self) -> bool {
        match self {
            Self::Absolute(a) => a.is_empty(),
            Self::Scoped(r) => r.is_empty(),
        }
    }
}

pub(crate) fn saved_fold(stored: &crate::model_store::StoredModel) -> Result<Option<scoped::Fold>> {
    use crate::build::scoped::evaluation_capture::Capture;
    let Some(capture) = Capture::read(stored)? else {
        return Ok(None);
    };
    let Some((root, blocks)) = capture.device_choice_blocks(&stored.model)? else {
        return Ok(None);
    };
    let folded = scoped::fold_saved(&stored.model, root, &blocks, |term| {
        let base = stored
            .model
            .terms
            .get(&term)
            .context("device choice term missing")?
            .variant_of
            .unwrap_or(term);
        let Some(binding) = stored.bindings.terms.get(&base) else {
            return Ok(None);
        };
        let record = stored
            .bindings
            .bindings
            .get(binding)
            .context("device choice binding missing")?;
        let id = record["specification_id"]
            .as_str()
            .context("device binding has no specification")?;
        let spec = stored
            .bindings
            .specifications
            .get(id)
            .context("device choice specification missing")?;
        ensure!(
            spec["id"].as_str() == Some(id),
            "device choice specification ID differs from its binding"
        );
        Ok(Some((
            serde_json::from_value(spec["kind"].clone())?,
            id.to_owned(),
        )))
    })?
    .context("saved scoped device choices could not be resolved")?;
    Ok(Some(folded))
}

/// Resolve each exact authored device through its cell chain and assess its
/// selected term binding. Scoped rules share one assessment for each class
/// of placements with the same applicable declarations and specification.
pub(crate) fn assess_terms(
    cx: &crate::build::BuildCx<'_>,
    constraints: &fabric_verilog::constraints::Evaluated,
) -> Result<Option<Choices>> {
    use crate::build::{constraints as paths, parts::Bound};

    if constraints
        .scoped
        .iter()
        .any(|clause| is_device_choice(clause.obligation.property))
    {
        let fold = scoped::fold_source(cx, constraints)?;
        return fold.map(|f| f.ranks(cx).map(Choices::Scoped)).transpose();
    }
    let mut components = crate::verilog::BoundComponents::new();
    for clause in &constraints.root.obligations {
        if !is_device_choice(clause.property) || clause.kind != ObjectKind::Cell {
            continue;
        }
        let Some(cell) = paths::resolve(cx, &clause.target)?.filter(|cell| cell.tail.is_empty())
        else {
            continue;
        };
        let term = paths::term_of(cx.ids(), &cell.chain);
        if let Some(binding) = cx.get::<Bound>(term)?.as_ref() {
            components.insert(clause.target.clone(), binding.clone());
        }
    }
    assess(&constraints.root, &components, Some(cx.registry()))
        .map(Choices::Absolute)
        .map(Some)
}

/// Validate authored alternatives against the declared registry before ranking.
pub fn assess(
    constraints: &ConstraintSet,
    components: &crate::verilog::BoundComponents,
    registry: Option<&SpecificationRegistry>,
) -> Result<Vec<DevicePreferenceAssessment>> {
    assess_bindings(constraints, registry, |target| {
        Ok(components.get(target).map(|bound| {
            let specification = &bound.specification;
            (specification.kind, Cow::Borrowed(specification.id.as_str()))
        }))
    })
}

pub(crate) fn assess_bindings<'a>(
    constraints: &ConstraintSet,
    registry: Option<&SpecificationRegistry>,
    specification_at: impl Fn(&str) -> Result<Option<(ComponentKind, Cow<'a, str>)>>,
) -> Result<Vec<DevicePreferenceAssessment>> {
    let mut assessments = Vec::new();
    let mut rejection = None;
    for obligation in &constraints.obligations {
        if !is_device_choice(obligation.property) {
            continue;
        }
        let result = (|| -> Result<()> {
            ensure!(
                obligation.kind == ObjectKind::Cell,
                "device choice requires an exact cell"
            );
            let (kind, id) = specification_at(&obligation.target)?
                .context("device choice target has no bound specification")?;
            ensure!(
                kind.is_device() || matches!(kind, ComponentKind::Panel),
                "device choice requires a computer, switch or panel specification"
            );
            let ConstraintValue::Alternatives(alternatives) = &obligation.value else {
                bail!("device choices require explicit specification IDs")
            };
            ensure!(
                !alternatives.is_empty()
                    && alternatives.iter().all(|id| !id.is_empty())
                    && alternatives.iter().collect::<BTreeSet<_>>().len() == alternatives.len(),
                "device alternatives must be distinct and nonempty"
            );
            if let Some(registry) = registry {
                for id in alternatives {
                    let alternative = registry
                        .components
                        .get(id)
                        .with_context(|| format!("unknown device specification {id}"))?;
                    ensure!(
                        alternative.kind == kind,
                        "device alternative {id} has incompatible component kind"
                    );
                }
            }
            let rank = alternatives
                .iter()
                .position(|alternative| alternative == id.as_ref());
            if obligation.property == ConstraintProperty::AllowedDevices {
                if rank.is_none() {
                    return Err(ConstraintRejection::new(format!(
                        "device {} specification {} is outside allowed device set {:?}",
                        obligation.target, id, alternatives
                    ))
                    .with_obligations([obligation], constraints)
                    .into());
                }
            } else {
                assessments.push(DevicePreferenceAssessment {
                    device: obligation.target.clone(),
                    specification: id.into_owned(),
                    rank: rank.unwrap_or(alternatives.len()).try_into()?,
                    sources: crate::verilog_route_choice::clause_sources([obligation]),
                });
            }
            Ok(())
        })();
        let result = result.with_context(|| {
            format!(
                "{}: {} on {}",
                obligation.source_description(),
                obligation.property.name(),
                obligation.target
            )
        });
        match result {
            Err(error) if error.downcast_ref::<ConstraintRejection>().is_some() => {
                if rejection.is_none() {
                    rejection = Some(error);
                }
            }
            other => other?,
        }
    }
    if let Some(error) = rejection {
        return Err(error);
    }
    assessments.sort_by(|a, b| (&a.device, &a.specification).cmp(&(&b.device, &b.specification)));
    Ok(assessments)
}

/// Producer evidence must match the selected bound specification and constraints.
pub fn validate_persisted(
    assessments: &[DevicePreferenceAssessment],
    components: &crate::verilog::BoundComponents,
    constraints: &ConstraintSet,
) -> Result<()> {
    ensure!(assessments==assess(constraints,components,None)?,"persisted device preference assessments differ from selected specifications or authored constraints");
    Ok(())
}
