//! Exact placement context from typed native inventory, never diagnostic text.
use crate::verilog_constraints::ConstraintRejection;
use fabric_verilog::{
    constraint_diagnostics::{
        obligation_reference, ConstraintDocument, ConstraintFailure, ConstraintFailureClass,
        ConstraintSourceReference, RackDeviceDiagnosticReference, RackDiagnosticReference,
        RackPlacementContext,
    },
    constraints::{ConstraintObligation, ConstraintProperty, ConstraintSet, ConstraintValue},
    elaborate::{ElaboratedDesign, Instance},
    identity::HierarchyPath,
    specification::{BoundSpecification, ComponentKind},
};
use std::path::Path;

pub(crate) fn rack_owner<'a>(
    target: &HierarchyPath,
    design: &'a ElaboratedDesign,
    components: &crate::verilog::BoundComponents,
) -> Option<&'a Instance> {
    design
        .instances
        .iter()
        .filter(|instance| {
            instance.path.0.len() < target.0.len() && target.0.starts_with(&instance.path.0)
        })
        .filter(|instance| {
            components
                .get(&instance.path.canonical())
                .is_some_and(|component| component.specification.kind == ComponentKind::Rack)
        })
        .max_by_key(|instance| instance.path.0.len())
}
pub(crate) fn rack_units(bound: &BoundSpecification) -> Option<u64> {
    bound
        .facts
        .get("rack_units")
        .and_then(|quantity| quantity.value)
}
/// The authored HDL declaration of the instance at `path`: the elaborator's
/// recorded source document as a project-relative path, bound to its captured
/// digest, and the line that opens the declaration. Absent when the
/// elaborator recorded no single source location.
fn declaration(
    design: &ElaboratedDesign,
    root: &Path,
    path: &str,
) -> Option<ConstraintSourceReference> {
    let instance = design
        .instances
        .iter()
        .find(|instance| instance.path.canonical() == path)?;
    declaration_of_source(&instance.source, &design.evidence.inputs, root)
}

/// The declaration a recorded source location (`document:line.column-...`) names, against the
/// captured inputs of the design.
pub(crate) fn declaration_of_source(
    source: &str,
    inputs: &[fabric_verilog::project::InputDigest],
    root: &Path,
) -> Option<ConstraintSourceReference> {
    let (document, range) = source.rsplit_once(':')?;
    let line = range.split_once('.')?.0.parse::<u32>().ok()?;
    let input = inputs
        .iter()
        .find(|input| input.path == Path::new(document))?;
    Some(ConstraintSourceReference {
        document: ConstraintDocument {
            path: fabric_verilog::project::project_relative(root, &input.path)?,
            sha256: Some(input.sha256.clone()),
        },
        line: Some(line).filter(|line| *line > 0),
    })
    .filter(|reference| reference.line.is_some())
}
pub(crate) fn context<'a>(
    rack: Option<&str>,
    devices: impl IntoIterator<Item = (&'a str, Option<u64>)>,
    design: &ElaboratedDesign,
    root: &Path,
    components: &crate::verilog::BoundComponents,
) -> RackPlacementContext {
    RackPlacementContext {
        rack: rack.and_then(|path| {
            components.get(path).map(|bound| RackDiagnosticReference {
                path: path.into(),
                specification_id: bound.specification.id.clone(),
                capacity_u: rack_units(bound),
                declaration: declaration(design, root, path),
            })
        }),
        devices: devices
            .into_iter()
            .map(|(path, start_u)| {
                let bound = components.get(path);
                RackDeviceDiagnosticReference {
                    path: path.into(),
                    specification_id: bound.map(|bound| bound.specification.id.clone()),
                    start_u,
                    height_u: bound.and_then(|bound| rack_units(bound)),
                    declaration: declaration(design, root, path),
                }
            })
            .collect(),
    }
}
pub(crate) fn clause_context(
    clause: &ConstraintObligation,
    design: &ElaboratedDesign,
    root: &Path,
    components: &crate::verilog::BoundComponents,
) -> RackPlacementContext {
    let rack = design
        .instances
        .iter()
        .find(|instance| instance.path.canonical() == clause.target)
        .and_then(|target| rack_owner(&target.path, design, components))
        .map(|instance| instance.path.canonical());
    let start = match clause.value {
        ConstraintValue::Unsigned(value) => Some(value),
        _ => None,
    };
    context(
        rack.as_deref(),
        [(clause.target.as_str(), start)],
        design,
        root,
        components,
    )
}
pub(crate) fn permitted_rejection(
    rejection: &ConstraintRejection,
    target: &str,
    constraints: &ConstraintSet,
) -> ConstraintRejection {
    rejection.clone().with_obligations(
        constraints.obligations.iter().filter(|clause| {
            clause.target == target && clause.property == ConstraintProperty::AllowedRackU
        }),
        constraints,
    )
}

pub(crate) fn annotate<'a>(
    error: anyhow::Error,
    context: RackPlacementContext,
    clauses: impl IntoIterator<Item = &'a ConstraintObligation>,
    constraints: &ConstraintSet,
) -> anyhow::Error {
    let hard = error.downcast_ref::<ConstraintRejection>();
    let mut failure = if let Some(rejection) = hard {
        rejection.0.clone()
    } else if let Some(failure) = error.downcast_ref::<ConstraintFailure>() {
        failure.clone()
    } else {
        ConstraintFailure::message(
            ConstraintFailureClass::InvalidConstraint,
            format!("{error:#}"),
        )
    };
    let diagnostic = &mut failure.diagnostics[0];
    diagnostic.rack_placement = Some(context);
    diagnostic.obligations = clauses
        .into_iter()
        .map(|clause| obligation_reference(clause, &constraints.source_documents))
        .collect();
    if hard.is_some() {
        ConstraintRejection(failure).into()
    } else {
        failure.into()
    }
}
