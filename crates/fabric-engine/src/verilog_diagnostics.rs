//! Diagnostic-only authoring failures. These records never contain a usable model.
use crate::{verilog_constraints::ConstraintRejection, verilog_resolution::ResolutionFailure};
use fabric_verilog::{
    constraint_diagnostics::{
        ConstraintDiagnostic, ConstraintDocument, ConstraintFailure, ConstraintFailureClass,
        ConstraintSourceReference,
    },
    constraints::{ConflictingRequirements, MissingRequiredTarget},
};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct AuthoringError {
    pub format: &'static str,
    pub outcome: &'static str,
    pub class: &'static str,
    pub authority: DiagnosticAuthority,
    pub diagnostics: Vec<ConstraintDiagnostic>,
}
#[derive(Debug, Serialize)]
pub struct DiagnosticAuthority {
    pub evidence_level: &'static str,
}
/// The compile-failure document format. Every environment document carries an
/// `environment_error` diagnostic; elaborator identity and startup failures are
/// `environment_error`, not `authoring_error` (RT-ARCH-771).
pub const AUTHORING_ERROR_FORMAT: &str = "computwin.authoring-error.v1";

/// The single diagnostic of an environment failure, cause first.
fn environment(error: &anyhow::Error) -> Vec<ConstraintDiagnostic> {
    let mut diagnostics =
        ConstraintFailure::message(ConstraintFailureClass::EnvironmentError, cause_first(error))
            .diagnostics;
    // XIAO w3: an unreadable input is the diagnostic's source, by its
    // project-relative label when known. No bytes were read, so it has no
    // digest.
    if let Some(unreadable) = error
        .chain()
        .find_map(|cause| cause.downcast_ref::<fabric_verilog::project::UnreadableInput>())
    {
        diagnostics[0].source_refs = vec![ConstraintSourceReference {
            document: ConstraintDocument {
                path: unreadable
                    .label
                    .clone()
                    .unwrap_or_else(|| unreadable.path.display().to_string()),
                sha256: None,
            },
            line: None,
        }];
    }
    diagnostics
}

/// Render an error chain root cause first, then its context from the
/// outermost inward: `root (context, outermost first: a; b)`. This is the
/// order the CLI's text errors use, so every surface leads with the reason an
/// operator or agent can act on (RT-ARCH-771).
pub fn cause_first(error: &anyhow::Error) -> String {
    let (cause, context) = cause_and_context(error);
    if context.is_empty() {
        cause
    } else {
        format!("{cause} (context, outermost first: {})", context.join("; "))
    }
}

/// The lead line of an error and its remaining context, outermost first.
///
/// The lead is the root cause, except that a bare operating-system error
/// (`std::io::Error`, which never names its path) is prefixed with the
/// innermost context that does not just repeat it, so the first line names the
/// file: `missing project input design.json: No such file or directory (os
/// error 2)` (XIAO w3, RT-ARCH-771). The merged context is not repeated.
pub fn cause_and_context(error: &anyhow::Error) -> (String, Vec<String>) {
    let chain: Vec<&(dyn std::error::Error + 'static)> = error.chain().collect();
    let Some((root, outer)) = chain.split_last() else {
        return (String::new(), Vec::new());
    };
    let root_text = root.to_string();
    let mut context: Vec<String> = outer.iter().map(|cause| cause.to_string()).collect();
    if root.downcast_ref::<std::io::Error>().is_some() {
        if let Some(index) = context.iter().rposition(|text| !text.contains(&root_text)) {
            let named = context.remove(index);
            return (format!("{named}: {root_text}"), context);
        }
    }
    (root_text, context)
}

/// Preserve typed failures; an unclassified authoring error never proves infeasibility.
pub fn authoring_error(error: &anyhow::Error) -> AuthoringError {
    let (class, diagnostics) = if let Some(failure) = error.downcast_ref::<ResolutionFailure>() {
        match failure {
            ResolutionFailure::Infeasible(candidates) => {
                // RT-ARCH-771: a candidate rejected without a typed constraint
                // failure (a library precondition guard) contributes its
                // rejection text, which names the cause, so no infeasible
                // document is empty.
                // XIAO w2: in a search, each diagnostic ends with the
                // candidate it rejects, as `(candidate NAME=value)`.
                let labels = crate::verilog_resolution::searched_candidate_labels(candidates);
                let mut diagnostics: Vec<ConstraintDiagnostic> = candidates
                    .iter()
                    .zip(labels)
                    .flat_map(|(candidate, label)| {
                        let mut diagnostics =
                            match (&candidate.constraint_failure, &candidate.rejection) {
                                (Some(failure), _) => failure.diagnostics.clone(),
                                (None, Some(rejection)) => {
                                    ConstraintFailure::message(
                                        ConstraintFailureClass::HardRequirement,
                                        rejection.clone(),
                                    )
                                    .diagnostics
                                }
                                (None, None) => Vec::new(),
                            };
                        if let Some(label) = label {
                            for diagnostic in &mut diagnostics {
                                if !diagnostic.message.contains(&format!("candidate {label}")) {
                                    diagnostic
                                        .message
                                        .push_str(&format!(" (candidate {label})"));
                                }
                            }
                        }
                        diagnostics
                    })
                    .collect();
                if diagnostics.is_empty() {
                    diagnostics = ConstraintFailure::message(
                        ConstraintFailureClass::HardRequirement,
                        cause_first(error),
                    )
                    .diagnostics;
                }
                ("infeasible", diagnostics)
            }
            ResolutionFailure::Watchdog(_) => ("environment_error", environment(error)),
            ResolutionFailure::ResourceLimit(_) => (
                "resource_limit",
                ConstraintFailure::message(
                    ConstraintFailureClass::ResourceLimit,
                    cause_first(error),
                )
                .diagnostics,
            ),
        }
    } else if error.is::<fabric_verilog::watchdog::WatchdogExpired>()
        || error.is::<fabric_verilog::elaborate::ToolchainError>()
        || error
            .chain()
            .any(|cause| cause.is::<fabric_verilog::project::UnreadableInput>())
    {
        // XIAO w2: an unreadable declared input is a host or permission
        // problem, not a design defect.
        // RT-ARCH-771: fix the toolchain or host, not the design.
        ("environment_error", environment(error))
    } else {
        let failure = error
            .downcast_ref::<ConstraintRejection>()
            .map(|item| &item.0)
            .or_else(|| {
                error
                    .downcast_ref::<ConflictingRequirements>()
                    .map(|item| &item.0)
            })
            .or_else(|| {
                error
                    .downcast_ref::<MissingRequiredTarget>()
                    .map(|item| &item.0)
            })
            .or_else(|| error.downcast_ref::<ConstraintFailure>());
        if let Some(read) = error.downcast_ref::<crate::verilog::SpecificationReadError>() {
            // RT-ARCH-771: the declared specification file, as the manifest
            // lists it, with the line the JSON reader located.
            let mut failure = ConstraintFailure::message(
                ConstraintFailureClass::AuthoringError,
                cause_first(error),
            );
            if let Some(sha256) = &read.sha256 {
                failure.diagnostics[0].source_refs = vec![ConstraintSourceReference {
                    document: ConstraintDocument {
                        path: read.path.clone(),
                        sha256: Some(sha256.clone()),
                    },
                    line: read.line.and_then(|line| u32::try_from(line).ok()),
                }];
            }
            ("authoring_error", failure.diagnostics)
        } else if let Some(source) =
            error.downcast_ref::<fabric_verilog::elaborate::SourceDiagnostic>()
        {
            // RT-ARCH-340: the located frontend diagnostic, with the document
            // reference in the same project-relative form as Tcl sources.
            let mut failure = ConstraintFailure::message(
                ConstraintFailureClass::AuthoringError,
                source.to_string(),
            );
            failure.diagnostics[0].source_refs = vec![ConstraintSourceReference {
                document: ConstraintDocument {
                    path: source.path.clone(),
                    sha256: Some(source.sha256.clone()),
                },
                line: Some(source.line),
            }];
            ("authoring_error", failure.diagnostics)
        } else if let Some(failure) = failure {
            let class = match failure.class {
                ConstraintFailureClass::HardRequirement
                | ConstraintFailureClass::MissingRequiredTarget
                | ConstraintFailureClass::ConflictingRequirements => "infeasible",
                ConstraintFailureClass::ResourceLimit => "resource_limit",
                ConstraintFailureClass::InvalidConstraint => "invalid_constraint",
                ConstraintFailureClass::IncompleteFacts => "incomplete_facts",
                ConstraintFailureClass::AuthoringError => "authoring_error",
                ConstraintFailureClass::EnvironmentError => "environment_error",
            };
            (class, failure.diagnostics.clone())
        } else {
            (
                "authoring_error",
                ConstraintFailure::message(
                    ConstraintFailureClass::AuthoringError,
                    cause_first(error),
                )
                .diagnostics,
            )
        }
    };
    AuthoringError {
        format: AUTHORING_ERROR_FORMAT,
        outcome: if class == "infeasible" {
            "rejected"
        } else {
            "failed"
        },
        class,
        authority: DiagnosticAuthority {
            evidence_level: "diagnostic_only",
        },
        diagnostics,
    }
}

/// Attach the authored rack placement clauses, selected specifications and declaration locations
/// captured by physical lowering when it rejected the installation.
pub fn with_rack_placement(
    cx: &crate::build::BuildCx<'_>,
    project: &fabric_verilog::project::Project,
    rack_selection: Option<&fabric_verilog::constraints::ConstraintSet>,
    error: anyhow::Error,
) -> anyhow::Error {
    use crate::build;
    use fabric_verilog::constraint_diagnostics::{
        RackDeviceDiagnosticReference, RackDiagnosticReference, RackPlacementContext,
    };
    let (Some(detail), Some(evaluated)) = (cx.take_overlap(), cx.scoped()) else {
        return error;
    };
    if let (Some(selection), [side], Some(rejection)) = (
        rack_selection,
        detail.sides.as_slice(),
        error.downcast_ref::<crate::verilog_constraints::ConstraintRejection>(),
    ) {
        if cx
            .placement_choices()
            .iter()
            .any(|choice| !choice.pinned && choice.target == side.target)
        {
            let rejection = crate::verilog_rack_diagnostics::permitted_rejection(
                rejection,
                &side.target,
                selection,
            );
            return anyhow::Error::new(rejection)
                .context(format!("permitted rack placement on {}", side.target));
        }
    }
    // The normalized rack check already attached the authored location.
    // Rebuilding the typed failure below must retain that outer context.
    let literal_context = (matches!(detail.sides.as_slice(), [side] if side.source.is_some())
        && error.is::<crate::verilog_constraints::ConstraintRejection>()
        && error.chain().nth(1).is_some())
    .then(|| error.to_string());
    let ids = cx.ids();
    let at = |path: &str| {
        let resolved = build::constraints::resolve(cx, path).ok().flatten()?;
        let (parent, cell) = *resolved.chain.last()?;
        let bound = cx
            .get::<build::parts::Bound>(build::constraints::term_of(ids, &resolved.chain))
            .ok()?;
        let source = ids.block(parent).cells.get(cell.0 as usize)?.source.clone();
        let declaration = crate::verilog_rack_diagnostics::declaration_of_source(
            &source,
            &cx.design().evidence.inputs,
            &project.root,
        );
        Some((build::parts::bound_of(&bound).cloned(), declaration))
    };
    let rack_path = detail.rack.clone().unwrap_or_default();
    let rack =
        detail
            .rack
            .as_ref()
            .and_then(|_| at(&rack_path))
            .and_then(|(bound, declaration)| {
                bound
                    .filter(|bound| {
                        bound.specification.kind
                            == fabric_verilog::specification::ComponentKind::Rack
                    })
                    .map(|bound| RackDiagnosticReference {
                        path: rack_path.clone(),
                        specification_id: bound.specification.id.clone(),
                        capacity_u: crate::verilog_rack_diagnostics::rack_units(&bound),
                        declaration,
                    })
            });
    let devices = detail
        .sides
        .iter()
        .map(|side| {
            let found = at(&side.target);
            let (bound, declaration) = match found {
                Some((bound, declaration)) => (bound, declaration),
                None => (None, None),
            };
            RackDeviceDiagnosticReference {
                path: side.target.clone(),
                specification_id: bound.as_ref().map(|b| b.specification.id.clone()),
                start_u: Some(side.start_u),
                height_u: bound
                    .as_ref()
                    .and_then(crate::verilog_rack_diagnostics::rack_units),
                declaration,
            }
        })
        .collect();
    let context = RackPlacementContext { rack, devices };
    let annotated = if let Some(selection) = rack_selection {
        use fabric_verilog::constraints::ConstraintProperty::{AllowedRackU, RackU};
        // Candidate obligations are already projected into the same placement scopes as flat.
        let clauses = selection.obligations.iter().filter(|clause| {
            matches!(clause.property, RackU | AllowedRackU)
                && detail.sides.iter().any(|side| side.target == clause.target)
        });
        crate::verilog_rack_diagnostics::annotate(error, context, clauses, selection)
    } else {
        let clauses: Vec<_> = detail
            .sides
            .iter()
            .filter_map(|side| build::scoped::obligation_of_source(cx, side.source?))
            .collect();
        crate::verilog_rack_diagnostics::annotate(error, context, clauses.iter(), &evaluated.root)
    };
    match literal_context {
        Some(context) => annotated.context(context),
        None => annotated,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RT-ARCH-771: watchdog stops reach JSON as environment errors with a
    /// diagnostic that carries the cause.
    #[test]
    fn environment_documents_carry_a_diagnostic() {
        let errors = [
            anyhow::anyhow!("elapsed-time limit").context(ResolutionFailure::Watchdog(
                "elaboration interrupted".into(),
            )),
            anyhow::Error::new(fabric_verilog::watchdog::WatchdogExpired {
                stage: "elaboration during elaborate".into(),
                elapsed: std::time::Duration::from_secs(2),
                configured: std::time::Duration::from_secs(1),
            }),
        ];
        for error in errors {
            let document = authoring_error(&error);
            assert_eq!(document.class, "environment_error");
            assert_eq!(document.format, "computwin.authoring-error.v1");
            assert_eq!(document.diagnostics.len(), 1, "{error:#}");
            let diagnostic = &document.diagnostics[0];
            assert_eq!(
                serde_json::to_value(diagnostic).unwrap()["code"],
                "environment_error"
            );
            let root = error.root_cause().to_string();
            assert!(
                diagnostic.message.starts_with(&root),
                "{}",
                diagnostic.message
            );
        }
    }

    /// RT-ARCH-771: an infeasible search whose candidates were rejected
    /// without a typed constraint failure (a library guard) still carries one
    /// cause-first diagnostic per rejected candidate.
    #[test]
    fn guard_rejected_candidates_carry_a_diagnostic() {
        let rejection = "library precondition rt_error_outside_hall rejects candidate GPU_TARGET=640: ERROR: Module `\\rt_error_outside_hall' referenced in module `top' in cell `\\invalid.fail' is not part of the design.";
        let candidate = crate::verilog_resolution::CandidateOutcome {
            parameters: Default::default(),
            feasible: false,
            rejection: Some(rejection.into()),
            constraint_failure: None,
            objective_ranks: None,
            isolation_findings: 0,
            constraint_warnings: 0,
            ports: Vec::new(),
            placements: Vec::new(),
            routes: Vec::new(),
        };
        let error = anyhow::Error::new(ResolutionFailure::Infeasible(vec![candidate]));
        let document = authoring_error(&error);
        assert_eq!(document.class, "infeasible");
        assert_eq!(document.diagnostics.len(), 1, "{:?}", document.diagnostics);
        let diagnostic = serde_json::to_value(&document.diagnostics[0]).unwrap();
        assert_eq!(diagnostic["code"], "hard_requirement");
        let message = diagnostic["message"].as_str().unwrap();
        assert!(
            message.starts_with(
                "library precondition rt_error_outside_hall rejects candidate GPU_TARGET=640"
            ),
            "{message}"
        );
    }

    /// RT-ARCH-771: a resource-limit document leads with the stop reason,
    /// not with the resolver's outer context.
    #[test]
    fn resource_limit_message_leads_with_the_cause() {
        let error = anyhow::anyhow!("elaboration instance budget exceeded: configured=2 instances")
            .context(ResolutionFailure::ResourceLimit(
                "resolution budget exceeded".into(),
            ));
        let document = authoring_error(&error);
        assert_eq!(document.class, "resource_limit");
        let message = &document.diagnostics[0].message;
        assert!(
            message.starts_with("elaboration instance budget exceeded"),
            "{message}"
        );
    }
}
