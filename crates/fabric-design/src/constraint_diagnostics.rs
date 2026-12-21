//! Typed producer-attributed constraint diagnostics, independent of display text.
use crate::constraints::{ConstraintObligation, ConstraintOrigin, ObjectKind};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConstraintFailureClass {
    AuthoringError,
    IncompleteFacts,
    InvalidConstraint,
    MissingRequiredTarget,
    ConflictingRequirements,
    ResourceLimit,
    HardRequirement,
    /// The toolchain or host stopped the run (a missing or non-pinned
    /// elaborator, a watchdog expiry): fix the environment, not the design.
    /// Never valid as persisted candidate evidence (RT-ARCH-771).
    EnvironmentError,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConstraintDocument {
    pub path: String,
    /// Digest of the bytes the diagnostic was derived from. Absent only on an
    /// environment error for a file that could not be read (XIAO w3), so no
    /// bytes exist to digest; persisted evidence always carries it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConstraintSourceReference {
    pub document: ConstraintDocument,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConstraintObligationReference {
    pub id: String,
    pub is_default: bool,
    pub kind: ObjectKind,
    pub target: String,
    pub property: String,
    pub value: crate::constraints::ConstraintValue,
    pub source_refs: Vec<ConstraintSourceReference>,
    /// The authoring placement of a clause written inside `current_block`; absent for a root clause.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConstraintOperation {
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub property: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_kind: Option<ObjectKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConstraintDiagnostic {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub declarations: Vec<DomainDeclarationReference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rack_placement: Option<RackPlacementContext>,
    pub code: ConstraintFailureClass,
    pub message: String,
    pub source_refs: Vec<ConstraintSourceReference>,
    pub obligations: Vec<ConstraintObligationReference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<ConstraintOperation>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConstraintFailure {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    pub class: ConstraintFailureClass,
    pub diagnostics: Vec<ConstraintDiagnostic>,
}
impl ConstraintFailure {
    /// Check semantic identities and the shape of attributed source references.
    pub fn validate(&self) -> anyhow::Result<()> {
        for diagnostic in &self.diagnostics {
            let mut declaration_ids = std::collections::BTreeSet::new();
            for declaration in &diagnostic.declarations {
                let domain = crate::constraint_domains::NetworkDomain {
                    name: declaration.name.clone(),
                    origins: declaration
                        .source_refs
                        .iter()
                        .map(|source| ConstraintOrigin {
                            file: source.document.path.clone(),
                            line: source.line,
                        })
                        .collect(),
                };
                domain.validate()?;
                anyhow::ensure!(
                    domain.id() == declaration.id && declaration_ids.insert(&declaration.id),
                    "diagnostic domain declaration identity mismatch or duplicate"
                );
            }
            for reference in &diagnostic.obligations {
                anyhow::ensure!(
                    reference.is_default == reference.source_refs.is_empty(),
                    "diagnostic clause has inconsistent default/source attribution"
                );
                if reference.kind == ObjectKind::Domain {
                    anyhow::ensure!(
                        diagnostic
                            .declarations
                            .iter()
                            .any(|declaration| declaration.name == reference.target),
                        "diagnostic domain clause lacks declaration identity"
                    );
                }
                let clause = ConstraintObligation {
                    target: reference.target.clone(),
                    kind: reference.kind,
                    property: crate::constraints::ConstraintProperty::parse(&reference.property)?,
                    value: reference.value.clone(),
                    is_default: reference.is_default,
                    origins: reference
                        .source_refs
                        .iter()
                        .map(|source| ConstraintOrigin {
                            file: source.document.path.clone(),
                            line: source.line,
                        })
                        .collect(),
                    scope: reference.scope.clone(),
                };
                anyhow::ensure!(
                    clause.id() == reference.id,
                    "diagnostic obligation identity mismatch"
                );
            }
            for source in diagnostic.sources().chain(
                diagnostic
                    .rack_placement
                    .iter()
                    .flat_map(RackPlacementContext::declarations),
            ) {
                let digest_valid = match &source.document.sha256 {
                    Some(sha256) => {
                        sha256.len() == 64
                            && sha256
                                .bytes()
                                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
                    }
                    // Only an unreadable input has no bytes to digest.
                    None => {
                        diagnostic.code == ConstraintFailureClass::EnvironmentError
                            && source.line.is_none()
                    }
                };
                anyhow::ensure!(
                    !source.document.path.is_empty() && source.line != Some(0) && digest_valid,
                    "invalid diagnostic source reference"
                );
            }
            if let Some(context) = &diagnostic.rack_placement {
                anyhow::ensure!(
                    context
                        .declarations()
                        .all(|declaration| declaration.line.is_some()),
                    "HDL instance declaration reference has no line"
                );
            }
        }
        Ok(())
    }
    /// Attach actual authored clauses and their declared domain identities.
    pub fn with_obligations<'a>(
        mut self,
        clauses: impl IntoIterator<Item = &'a ConstraintObligation>,
        constraints: &crate::constraints::ConstraintSet,
    ) -> Self {
        self.diagnostics[0].obligations = clauses
            .into_iter()
            .map(|clause| obligation_reference(clause, &constraints.source_documents))
            .collect();
        self.attach_domain_declarations(constraints);
        self
    }
    pub fn attach_domain_declarations(&mut self, constraints: &crate::constraints::ConstraintSet) {
        for diagnostic in &mut self.diagnostics {
            let mut names: std::collections::BTreeSet<_> = diagnostic
                .obligations
                .iter()
                .filter(|clause| clause.kind == ObjectKind::Domain)
                .map(|clause| clause.target.clone())
                .collect();
            if let Some(operation) = &diagnostic.operation {
                if operation.command == "create_network_domain" {
                    names.extend(operation.selector.iter().cloned());
                }
            }
            for name in names {
                if let Some(domain) = constraints.domains.get(&name) {
                    if !diagnostic
                        .declarations
                        .iter()
                        .any(|declaration| declaration.id == domain.id())
                    {
                        diagnostic
                            .declarations
                            .push(domain_reference(domain, &constraints.source_documents));
                    }
                }
            }
        }
    }
    pub fn message(class: ConstraintFailureClass, message: impl Into<String>) -> Self {
        Self {
            context: None,
            class,
            diagnostics: vec![ConstraintDiagnostic {
                declarations: vec![],
                rack_placement: None,
                code: class,
                message: message.into(),
                source_refs: vec![],
                obligations: vec![],
                operation: None,
            }],
        }
    }
}
impl std::fmt::Display for ConstraintFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(context) = &self.context {
            write!(f, "{context}: ")?;
        }
        for (index, diagnostic) in self.diagnostics.iter().enumerate() {
            if index > 0 {
                f.write_str("; ")?;
            }
            if let Some(source) = diagnostic.source_refs.first() {
                f.write_str(&source.document.path)?;
                if let Some(line) = source.line {
                    write!(f, ":{line}")?;
                }
                f.write_str(": ")?;
            }
            f.write_str(&diagnostic.message)?;
        }
        Ok(())
    }
}
impl std::error::Error for ConstraintFailure {}
pub fn source_reference(
    origin: &ConstraintOrigin,
    documents: &BTreeMap<String, String>,
) -> Option<ConstraintSourceReference> {
    documents
        .get(&origin.file)
        .map(|hash| ConstraintSourceReference {
            document: ConstraintDocument {
                path: origin.file.clone(),
                sha256: Some(hash.clone()),
            },
            line: origin.line,
        })
}
pub fn obligation_reference(
    obligation: &ConstraintObligation,
    documents: &BTreeMap<String, String>,
) -> ConstraintObligationReference {
    ConstraintObligationReference {
        id: obligation.id(),
        is_default: obligation.is_default,
        kind: obligation.kind,
        target: obligation.target.clone(),
        property: obligation.property.name().into(),
        value: obligation.value.clone(),
        source_refs: obligation
            .origins
            .iter()
            .filter_map(|origin| source_reference(origin, documents))
            .collect(),
        scope: obligation.scope.clone(),
    }
}

/// Captured placement facts for diagnostics; absent quantities remain unknown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RackPlacementContext {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rack: Option<RackDiagnosticReference>,
    pub devices: Vec<RackDeviceDiagnosticReference>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RackDiagnosticReference {
    pub path: String,
    pub specification_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capacity_u: Option<u64>,
    /// Authored HDL instance declaration: captured design document and line.
    /// Absent when the producer recorded no source location for the instance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declaration: Option<ConstraintSourceReference>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RackDeviceDiagnosticReference {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub specification_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_u: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_u: Option<u64>,
    /// Authored HDL instance declaration: captured design document and line.
    /// Absent when the producer recorded no source location for the instance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declaration: Option<ConstraintSourceReference>,
}

/// A captured named-domain declaration, separate from an assigned obligation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomainDeclarationReference {
    pub id: String,
    pub name: String,
    pub source_refs: Vec<ConstraintSourceReference>,
}
pub fn domain_reference(
    domain: &crate::constraint_domains::NetworkDomain,
    documents: &BTreeMap<String, String>,
) -> DomainDeclarationReference {
    DomainDeclarationReference {
        id: domain.id(),
        name: domain.name.clone(),
        source_refs: domain
            .origins
            .iter()
            .filter_map(|origin| source_reference(origin, documents))
            .collect(),
    }
}
impl RackPlacementContext {
    /// Authored HDL instance declarations cited by this context. These are
    /// design documents, not constraint documents, so they are checked
    /// against captured producer inputs rather than constraint sources.
    pub fn declarations(&self) -> impl Iterator<Item = &ConstraintSourceReference> {
        self.rack
            .iter()
            .filter_map(|rack| rack.declaration.as_ref())
            .chain(
                self.devices
                    .iter()
                    .filter_map(|device| device.declaration.as_ref()),
            )
    }
}
impl ConstraintDiagnostic {
    /// All attributed sources, including declarations, for persistence integrity checks.
    pub fn sources(&self) -> impl Iterator<Item = &ConstraintSourceReference> {
        self.source_refs
            .iter()
            .chain(
                self.obligations
                    .iter()
                    .flat_map(|clause| &clause.source_refs),
            )
            .chain(
                self.declarations
                    .iter()
                    .flat_map(|declaration| &declaration.source_refs),
            )
    }
}
