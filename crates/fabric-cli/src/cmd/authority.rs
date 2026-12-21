use super::*;

const AUTHORITY_METADATA_SCHEMA_VERSION: u32 = 1;
// Trust metadata is excluded from the stable GraphIR digest and is verified
// independently. Keeping this sidecar there avoids changing the graph payload
// after the checked digest is minted.
pub(super) const GRAPH_AUTHORITY_METADATA_PATH: &str = crate::term_certificate::AUTHORITY_MARKER;
const WORKSPACE_AUTHORITY_METADATA_PATH: &str = "desired/authority.json";

/// Caller-selected authority contract for validation and artifact publication.
///
/// This is deliberately independent of finding severity: a diagnostic run can
/// have no Error findings while still lacking a complete checked predecessor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AuthorityPolicy {
    DiagnosticReview,
    RequireChecked,
}

impl AuthorityPolicy {
    pub(crate) fn from_require_checked(require_checked: bool) -> Self {
        if require_checked {
            Self::RequireChecked
        } else {
            Self::DiagnosticReview
        }
    }

    fn accepts(self, evidence_level: EvidenceLevel) -> bool {
        match self {
            Self::DiagnosticReview => true,
            Self::RequireChecked => evidence_level == EvidenceLevel::Checked,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::DiagnosticReview => "diagnostic_review",
            Self::RequireChecked => "require_checked",
        }
    }
}

/// Strongest evidence actually produced by a validation/publication path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EvidenceLevel {
    Checked,
    DiagnosticOnly,
    Unchecked,
    /// Legacy GraphIR with no typed authority metadata. It may be reviewed,
    /// but absence of metadata is never upgraded by inspecting directory shape.
    Unclassified,
}

impl EvidenceLevel {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Checked => "checked",
            Self::DiagnosticOnly => "diagnostic_only",
            Self::Unchecked => "unchecked",
            Self::Unclassified => "unclassified",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct AuthorityOutcome {
    pub(super) policy: AuthorityPolicy,
    pub(super) evidence_level: EvidenceLevel,
    pub(super) policy_satisfied: bool,
}

impl AuthorityOutcome {
    pub(super) fn new(policy: AuthorityPolicy, evidence_level: EvidenceLevel) -> Self {
        Self {
            policy,
            evidence_level,
            policy_satisfied: policy.accepts(evidence_level),
        }
    }

    pub(super) fn require(self, context: &str) -> Result<Self> {
        anyhow::ensure!(
            self.policy_satisfied,
            "{context} requires checked authority, but validation produced {} evidence",
            self.evidence_level.as_str()
        );
        Ok(self)
    }
}

/// Shared typed format marker; it grants no source-refinement authority.

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PersistedAuthorityMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) system_model_format: Option<PersistedModelFormat>,
    schema_version: u32,
    pub(super) policy: AuthorityPolicy,
    pub(super) evidence_level: EvidenceLevel,
    pub(super) policy_satisfied: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
struct WorkspaceAuthorityMetadata {
    schema_version: u32,
    pub(super) policy: AuthorityPolicy,
    source_validation_evidence_level: EvidenceLevel,
    persisted_evidence_level: EvidenceLevel,
    persisted_policy_satisfied: bool,
    checked_lineage_persisted: bool,
}

impl From<AuthorityOutcome> for PersistedAuthorityMetadata {
    fn from(outcome: AuthorityOutcome) -> Self {
        Self {
            schema_version: AUTHORITY_METADATA_SCHEMA_VERSION,
            system_model_format: None,
            policy: outcome.policy,
            evidence_level: outcome.evidence_level,
            policy_satisfied: outcome.policy_satisfied,
        }
    }
}

impl PersistedAuthorityMetadata {
    pub(super) fn into_outcome(self) -> Result<AuthorityOutcome> {
        fabric_model::format_id::admit_format(
            "authority metadata schema",
            &format!("version {}", self.schema_version),
            &format!("version {AUTHORITY_METADATA_SCHEMA_VERSION}"),
        )
        .map_err(anyhow::Error::msg)?;
        let outcome = AuthorityOutcome::new(self.policy, self.evidence_level);
        anyhow::ensure!(
            self.policy_satisfied == outcome.policy_satisfied,
            "authority metadata contradicts its typed policy and evidence level"
        );
        Ok(outcome)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(super) struct DeniedWarningViolation {
    pub(super) check_name: String,
    pub(super) count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(super) struct WarningDenialOutcome {
    pub(super) denied_check_names: Vec<String>,
    pub(super) violations: Vec<DeniedWarningViolation>,
    pub(super) policy_satisfied: bool,
}

impl WarningDenialOutcome {
    fn violation_summary(&self) -> String {
        self.violations
            .iter()
            .map(|violation| {
                format!(
                    "{}: {} failed warning finding(s)",
                    violation.check_name, violation.count
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub(super) fn require(&self, context: &str) -> Result<()> {
        if self.policy_satisfied {
            return Ok(());
        }
        let violations = self.violation_summary();
        anyhow::bail!("{context} denied selected warning(s): {violations}");
    }
}

/// The one verdict of a validate run (RT-ARCH-771): the checks passed (no
/// Error findings), the authority policy is satisfied by the evidence the run
/// produced, and no denied warning failed. The text result line, JSON and
/// wire `passed`, and the exit status all read it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Verdict<'a> {
    checks_passed: bool,
    pub(super) authority: AuthorityOutcome,
    pub(super) warning_denial: Option<&'a WarningDenialOutcome>,
    pub(super) passed: bool,
}

impl<'a> Verdict<'a> {
    pub(super) fn new(
        report: &fabric_validate::ValidationReport,
        authority: AuthorityOutcome,
        warning_denial: Option<&'a WarningDenialOutcome>,
    ) -> Self {
        let checks_passed = report.passed();
        Self {
            checks_passed,
            authority,
            warning_denial,
            passed: checks_passed
                && authority.policy_satisfied
                && warning_denial.is_none_or(|denial| denial.policy_satisfied),
        }
    }

    /// Why the run failed, in plain words; empty when it passed.
    pub(super) fn reasons(&self, report: &fabric_validate::ValidationReport) -> Vec<String> {
        let mut reasons = Vec::new();
        if !self.checks_passed {
            reasons.push(format!(
                "{} error finding(s)",
                report.summary().failed_errors
            ));
        }
        if let Some(denial) = self
            .warning_denial
            .filter(|denial| !denial.policy_satisfied)
        {
            reasons.push(format!("denied warning(s) {}", denial.violation_summary()));
        }
        if !self.authority.policy_satisfied {
            reasons.push(format!(
                "authority policy {} needs checked evidence, but validation produced {} evidence",
                self.authority.policy.as_str(),
                self.authority.evidence_level.as_str()
            ));
        }
        reasons
    }

    /// The exit status: an error naming the first unmet part of the verdict.
    pub(super) fn require(
        &self,
        report: &fabric_validate::ValidationReport,
        checks_context: &str,
        denial_context: &str,
        authority_context: &str,
    ) -> Result<()> {
        anyhow::ensure!(
            self.checks_passed,
            "{checks_context}: {}",
            summarize_failing_rules(report)
        );
        if let Some(denial) = self.warning_denial {
            denial.require(denial_context)?;
        }
        self.authority.require(authority_context)?;
        Ok(())
    }
}

/// Format identity of `validate --format json`, written as its first field.
pub(crate) const VALIDATE_JSON_FORMAT: &str = "computwin.validate-json/v1";

struct ValidationJsonOutput<'a> {
    pub(super) authority: AuthorityOutcome,
    pub(super) warning_denial: Option<&'a WarningDenialOutcome>,
    report: &'a fabric_validate::ValidationReport,
    disclosures: &'a Disclosures,
}

/// What validate reports beyond its checks: authored stand-ins and omissions
/// keyed by component instance path, and the producer's accepted isolation
/// findings and power budget verdicts. Source and built-graph validate build
/// it the same way, so both report the same rows.
#[derive(Default)]
pub(super) struct Disclosures {
    pub(super) authored_replay: Option<fabric_engine::model_store::physical::AuthoredReplay>,
    pub(super) stand_ins: std::collections::BTreeMap<String, Vec<fabric_model::StandInFact>>,
    pub(super) omissions: std::collections::BTreeMap<String, Vec<fabric_model::OmittedPart>>,
    pub(super) stand_in_summary: Option<fabric_model::stand_ins::StandInSummary>,
    pub(super) omission_summary: Option<fabric_model::omissions::OmissionSummary>,
    pub(super) producer: fabric_model::disclosures::ProducerDisclosures,
    /// The over-budget optical path classes of a model built under `--constraints warn`
    /// (RT-ARCH-817); empty otherwise, since `strict` fails the build instead.
    pub(super) optical_findings: Vec<fabric_model::optical::OpticalClass>,
    /// The over-bound latency domains of a model built under `--constraints warn` (RT-ARCH-818).
    pub(super) latency_findings: Vec<fabric_model::latency::LatencyDomain>,
}

impl Disclosures {
    pub(super) fn read_components(
        &mut self,
        persisted: std::sync::Arc<fabric_engine::model_store::StoredModel>,
        format: ValidateFormat,
    ) -> Result<()> {
        let records = fabric_engine::scoped_records::ScopedRecords::new(persisted)?;
        if format == ValidateFormat::Json {
            let maps = records.component_disclosure_maps()?;
            self.stand_ins = maps.stand_ins;
            self.omissions = maps.omissions;
        } else {
            self.stand_in_summary = records.stand_in_summary()?;
            self.omission_summary = records.omission_summary()?;
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn new(
        fabric: &fabric_model::FabricDef,
        producer: fabric_model::disclosures::ProducerDisclosures,
    ) -> Self {
        Self {
            stand_ins: fabric.component_stand_ins.clone(),
            omissions: fabric.component_omissions.clone(),
            producer,
            ..Self::default()
        }
    }
}

impl serde::Serialize for ValidationJsonOutput<'_> {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        // Keep the report's serialized schema explicit while its exact-count
        // ledger and representation invariants remain encapsulated.
        let report = self.report;
        let mut state = serializer.serialize_struct(
            "ValidationJsonOutput",
            10 + usize::from(self.disclosures.authored_replay.is_some())
                + usize::from(self.warning_denial.is_some())
                + usize::from(!self.disclosures.stand_ins.is_empty())
                + usize::from(!self.disclosures.omissions.is_empty())
                + usize::from(!self.disclosures.producer.isolation_findings.is_empty())
                + usize::from(!self.disclosures.producer.power_budgets.is_empty())
                + usize::from(!self.disclosures.optical_findings.is_empty())
                + usize::from(!self.disclosures.latency_findings.is_empty()),
        )?;
        state.serialize_field("format", VALIDATE_JSON_FORMAT)?;
        state.serialize_field("authority", &self.authority)?;
        if let Some(warning_denial) = self.warning_denial {
            state.serialize_field("warning_denial", warning_denial)?;
        }
        if !self.disclosures.stand_ins.is_empty() {
            state.serialize_field("stand_ins", &self.disclosures.stand_ins)?;
        }
        if !self.disclosures.omissions.is_empty() {
            state.serialize_field("omissions", &self.disclosures.omissions)?;
        }
        if let Some(replay) = &self.disclosures.authored_replay {
            state.serialize_field("authored_replay", replay)?;
        }
        let producer = &self.disclosures.producer;
        if !producer.isolation_findings.is_empty() {
            state.serialize_field("isolation_findings", &producer.isolation_findings)?;
        }
        if !producer.power_budgets.is_empty() {
            state.serialize_field("power_budgets", &producer.power_budgets)?;
        }
        if !self.disclosures.optical_findings.is_empty() {
            state.serialize_field("optical_findings", &self.disclosures.optical_findings)?;
        }
        if !self.disclosures.latency_findings.is_empty() {
            state.serialize_field("latency_findings", &self.disclosures.latency_findings)?;
        }
        state.serialize_field("checks", report.checks())?;
        state.serialize_field(
            "passed",
            &Verdict::new(report, self.authority, self.warning_denial).passed,
        )?;
        state.serialize_field("duration_ms", &report.duration_ms())?;
        state.serialize_field("summary", report.summary())?;
        state.serialize_field("display_filter", &report.display_filter())?;
        state.serialize_field("omitted_findings", &report.omitted_findings())?;
        state.serialize_field("finding_groups", report.finding_groups())?;
        state.serialize_field("finding_categories", report.finding_categories())?;
        state.end()
    }
}

pub(super) fn write_graph_authority_metadata_with_model(
    graph_dir: &Path,
    outcome: AuthorityOutcome,
    system_model_format: Option<PersistedModelFormat>,
) -> Result<PathBuf> {
    let metadata = PersistedAuthorityMetadata {
        system_model_format,
        ..PersistedAuthorityMetadata::from(outcome)
    };
    let path = graph_dir.join(GRAPH_AUTHORITY_METADATA_PATH);
    let parent = path
        .parent()
        .context("graph authority metadata path has no parent")?;
    std::fs::create_dir_all(parent)
        .with_context(|| format!("Failed to create {}", parent.display()))?;
    std::fs::write(&path, serde_json::to_vec_pretty(&metadata)?)
        .with_context(|| format!("Failed to write {}", path.display()))?;
    Ok(path)
}

pub(super) fn write_workspace_authority_metadata(
    workspace_root: &Path,
    source_validation: AuthorityOutcome,
) -> Result<PathBuf> {
    let path = workspace_root.join(WORKSPACE_AUTHORITY_METADATA_PATH);
    let parent = path
        .parent()
        .context("workspace authority metadata path has no parent")?;
    std::fs::create_dir_all(parent)
        .with_context(|| format!("Failed to create {}", parent.display()))?;
    std::fs::write(
        &path,
        serde_json::to_vec_pretty(&WorkspaceAuthorityMetadata {
            schema_version: AUTHORITY_METADATA_SCHEMA_VERSION,
            policy: source_validation.policy,
            source_validation_evidence_level: source_validation.evidence_level,
            persisted_evidence_level: EvidenceLevel::DiagnosticOnly,
            persisted_policy_satisfied: source_validation
                .policy
                .accepts(EvidenceLevel::DiagnosticOnly),
            checked_lineage_persisted: false,
        })?,
    )
    .with_context(|| format!("Failed to write {}", path.display()))?;
    Ok(path)
}

pub(super) fn construction_egress_authority(
    authority_policy: AuthorityPolicy,
    command: &str,
) -> Result<AuthorityOutcome> {
    // RT-ARCH-033/034: the current materialized-view witness starts from a
    // digest-only FabricDef root and does not source-bind cables/strands.
    // Keep the default review workflow, but never relabel that capability as
    // complete construction authority.
    AuthorityOutcome::new(authority_policy, EvidenceLevel::DiagnosticOnly).require(command)
}

/// Render `authority.json` as a caller file of the artifact set, so the
/// set manifest binds its exact bytes (RT-ARCH-038).
pub(super) fn egress_authority_metadata_file(
    outcome: AuthorityOutcome,
) -> Result<fabric_artifacts::CallerArtifactFile> {
    Ok(fabric_artifacts::CallerArtifactFile {
        relative_path: "authority.json".into(),
        schema_kind: fabric_artifacts::EGRESS_AUTHORITY_SCHEMA_KIND.into(),
        bytes: serde_json::to_vec_pretty(&PersistedAuthorityMetadata::from(outcome))?,
    })
}

pub(super) fn print_validation_json(
    report: &fabric_validate::ValidationReport,
    outcome: AuthorityOutcome,
    warning_denial: Option<&WarningDenialOutcome>,
    disclosures: &Disclosures,
) -> Result<()> {
    println!(
        "{}",
        serde_json::to_string_pretty(&ValidationJsonOutput {
            authority: outcome,
            warning_denial,
            report,
            disclosures,
        })
        .context("Failed to serialize validation report")?
    );
    Ok(())
}

impl AuthorityOutcome {
    fn to_wire(self) -> fabric_validate::report_wire::AuthorityWire {
        use fabric_validate::report_wire::{AuthorityWire, WireAuthorityPolicy, WireEvidenceLevel};
        AuthorityWire {
            policy: match self.policy {
                AuthorityPolicy::DiagnosticReview => WireAuthorityPolicy::DiagnosticReview,
                AuthorityPolicy::RequireChecked => WireAuthorityPolicy::RequireChecked,
            },
            evidence_level: match self.evidence_level {
                EvidenceLevel::Checked => WireEvidenceLevel::Checked,
                EvidenceLevel::DiagnosticOnly => WireEvidenceLevel::DiagnosticOnly,
                EvidenceLevel::Unchecked => WireEvidenceLevel::Unchecked,
                EvidenceLevel::Unclassified => WireEvidenceLevel::Unclassified,
            },
            policy_satisfied: self.policy_satisfied,
        }
    }
}

impl WarningDenialOutcome {
    fn to_wire(&self) -> fabric_validate::report_wire::WarningDenialWire {
        use fabric_validate::report_wire::{DeniedWarningWire, WarningDenialWire, WireU64};
        WarningDenialWire {
            denied_check_names: self.denied_check_names.clone(),
            violations: self
                .violations
                .iter()
                .map(|violation| DeniedWarningWire {
                    check_name: violation.check_name.clone(),
                    count: WireU64(violation.count),
                })
                .collect(),
            policy_satisfied: self.policy_satisfied,
        }
    }
}

pub(super) fn print_validation_report(
    report: &fabric_validate::ValidationReport,
    authority: AuthorityOutcome,
    warning_denial: Option<&WarningDenialOutcome>,
) -> Result<()> {
    let wire = report
        .to_lossless_wire(
            authority.to_wire(),
            warning_denial.map(WarningDenialOutcome::to_wire),
        )
        .context("validation report cannot be exported as computwin.validation-report/v1")?;
    println!(
        "{}",
        wire.encode_json()
            .context("Failed to serialize computwin.validation-report/v1")?
    );
    Ok(())
}

#[cfg(test)]
mod validation_json_authority_tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn borrowed_authority_json_preserves_report_schema_and_composes_passed() {
        let report = fabric_validate::ValidationReport::from_checks(Vec::new(), 7);
        assert!(
            report.passed(),
            "the raw fixture must pass before policy binding"
        );

        let raw = serde_json::to_value(&report).expect("serialize raw validation report");
        let output = serde_json::to_value(ValidationJsonOutput {
            authority: AuthorityOutcome::new(
                AuthorityPolicy::RequireChecked,
                EvidenceLevel::DiagnosticOnly,
            ),
            warning_denial: None,
            report: &report,
            disclosures: &Disclosures::default(),
        })
        .expect("serialize borrowed authority envelope");
        let raw = raw.as_object().expect("raw report is a JSON object");
        let output = output
            .as_object()
            .expect("authority envelope is a JSON object");

        let mut expected_keys: BTreeSet<&str> = raw.keys().map(String::as_str).collect();
        expected_keys.insert("authority");
        expected_keys.insert("format");
        let output_keys: BTreeSet<&str> = output.keys().map(String::as_str).collect();
        assert_eq!(
            output_keys, expected_keys,
            "the borrowed adapter must forward the complete ValidationReport schema"
        );
        for (key, value) in raw {
            if key != "passed" {
                assert_eq!(
                    output.get(key),
                    Some(value),
                    "the borrowed adapter changed ValidationReport field {key}"
                );
            }
        }
        assert_eq!(output["format"], VALIDATE_JSON_FORMAT);
        assert_eq!(output["passed"], false);
        assert_eq!(output["authority"]["policy_satisfied"], false);
    }

    #[test]
    fn strict_unclassified_graphir_json_composes_policy_failure_into_passed() {
        let report = fabric_validate::ValidationReport::from_checks(Vec::new(), 0);
        assert!(report.passed(), "the raw diagnostic graph checks must pass");

        let output = serde_json::to_value(ValidationJsonOutput {
            authority: AuthorityOutcome::new(
                AuthorityPolicy::RequireChecked,
                EvidenceLevel::Unclassified,
            ),
            warning_denial: None,
            report: &report,
            disclosures: &Disclosures::default(),
        })
        .expect("serialize strict unclassified GraphIR envelope");

        assert_eq!(output["passed"], false);
        assert_eq!(output["authority"]["evidence_level"], "unclassified");
        assert_eq!(output["authority"]["policy_satisfied"], false);
    }
}
