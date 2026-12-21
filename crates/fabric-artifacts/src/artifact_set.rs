//! RT-ARCH-038/040/037: one deterministic, versioned manifest for a complete
//! construction-artifact set, binding the exact final bytes of every emitted
//! file to every input that affected them, plus a production verifier.
//!
//! Commit protocol: every artifact is rendered to final bytes and every
//! target path is preflighted before anything is written. Any prior set
//! manifest is then retracted (removed) before the first file is replaced, the
//! files are published, prior manifest-owned files that the new set no longer
//! contains are retired only when their bytes still match the prior manifest,
//! and the new manifest is published last. An interrupted or failed commit
//! therefore leaves no manifest, and [`verify_artifact_set`] rejects the
//! directory: there is never a partial *trusted* set.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result};
use fabric_reconcile::receipt::ValidatedReconcilePlan;
use serde::{Deserialize, Serialize};

use super::{
    bom_bytes, cable_assembly_schedule_bytes, cable_labels_bytes, cable_schedule_bytes,
    costed_bom_bytes, encode_panel_face_sheet_filename, exact_sha256_digest,
    materialized_bom_bytes, normalized_artifact_output_root, preflight_panel_face_sheet_file_name,
    prepare_panel_face_sheets, work_order_bytes, write_prepared_panel_face_sheets, ArtifactOptions,
    BomCoverage, BomLine, CostedBomSummary, PlannedChangeClassification, ResolvedCost,
    ValidatedMaterializedView, PANEL_FACE_SHEET_MANIFEST_FORMAT, PANEL_FACE_SHEET_MANIFEST_NAME,
};

/// File name of the artifact-set manifest at the output root.
pub const ARTIFACT_SET_MANIFEST_NAME: &str = "computwin-artifact-set.v1.json";
/// Format identity of the artifact-set manifest.
pub const ARTIFACT_SET_MANIFEST_FORMAT: &str = "computwin.artifact-set-manifest.v1";
/// Relative-path grammar identity.
pub const ARTIFACT_RELATIVE_PATH_ENCODING: &str = "computwin.artifact-relative-path.v1";

/// RT-ARCH-037: the cable schedule is a declared, non-importable human
/// projection. It carries medium, both end labels and the rack and U of each
/// end; it omits part, endpoint roles/types, polarity, bundle, status and
/// provenance, so it is never an exact round-trip source.
pub const CABLE_SCHEDULE_SCHEMA_KIND: &str = "computwin.cable-schedule.projection.v1";
/// Cable-label schema kind.
pub const CABLE_LABELS_SCHEMA_KIND: &str = "computwin.cable-labels.v1";
/// Cable-assembly schedule schema kind.
pub const CABLE_ASSEMBLY_SCHEDULE_SCHEMA_KIND: &str = "computwin.cable-assembly-schedule.v1";
/// BOM schema kind (RT-ARCH-757: typed procurement columns).
pub const BOM_SCHEMA_KIND: &str = "computwin.bom.v1";
/// Validated materialized BOM schema kind.
pub const VALIDATED_MATERIALIZED_BOM_SCHEMA_KIND: &str = "computwin.validated-materialized-bom.v1";

/// The producer version a set manifest records (XIAO w3, RT-ARCH-771): the
/// release package version when the build sets `COMPUTWIN_RELEASE_VERSION`
/// (release packaging does), otherwise the crate version. This is the same
/// rule as the `computwin --version` constant, so a release set names the
/// release that wrote it.
pub const PRODUCER_VERSION: &str = match option_env!("COMPUTWIN_RELEASE_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

/// Work-order schema kind (RT-ARCH-767): the `reason` and `change_id` columns
/// and the REMOVE action, and the diffs the HEAD-desired change explains are
/// kept.
pub const WORK_ORDERS_SCHEMA_KIND: &str = "computwin.work-orders.v1";
/// Costed-BOM schema kind.
pub const COSTED_BOM_SCHEMA_KIND: &str = "computwin.costed-bom.v1";
/// Panel face-sheet schema kind.
pub const PANEL_FACE_SHEET_SCHEMA_KIND: &str = "computwin.panel-face-sheet.v1";
/// Construction-egress authority schema kind.
pub const EGRESS_AUTHORITY_SCHEMA_KIND: &str = "computwin.egress-authority-metadata.v1";

const INPUT_MATERIALIZED_VIEW: &str = "materialized_view";
const MATERIALIZED_VIEW_INPUT_KIND: &str = "computwin.validated-materialized-view-receipt.v1";
const INPUT_ARTIFACT_OPTIONS: &str = "artifact_options";
/// Artifact-options input kind.
pub const ARTIFACT_OPTIONS_INPUT_KIND: &str = "computwin.artifact-options.v1";
const INPUT_RECONCILE_PLAN: &str = "reconcile_plan";
/// Digest of the exact canonical `computwin.reconcile-plan` document.
const RECONCILE_PLAN_INPUT_KIND: &str = "computwin.reconcile-plan-document.v1";
const INPUT_DRIFT_CLASSIFICATION: &str = "drift_classification";
/// Drift-classification input kind.
///
/// It binds the canonical JSON of `{change_id, classification}` (RT-ARCH-767),
/// because work orders print the HEAD-desired change id.
pub const DRIFT_CLASSIFICATION_INPUT_KIND: &str =
    "computwin.drift-lifecycle-classification.canonical-json.v1";

/// Digest the artifact set binds for the HEAD-desired change and its drift
/// classification: SHA-256 of the key-sorted canonical JSON of
/// `{change_id, classification}` (RT-ARCH-767).
pub fn drift_classification_digest(planned: &PlannedChangeClassification) -> Result<String> {
    canonical_json_digest(&serde_json::to_value(planned)?)
}
const INPUT_PRICING_CATALOG: &str = "pricing_catalog";
/// Price-catalog input kind.
pub const PRICE_CATALOG_INPUT_KIND: &str = "computwin.price-catalog-bytes.v1";
const INPUT_CURRENCY_SEMANTICS: &str = "currency_semantics";
/// Currency-semantics input kind.
pub const CURRENCY_SEMANTICS_INPUT_KIND: &str = "computwin.currency-semantics.v1";
const INPUT_CALLER_METADATA: &str = "caller_metadata";
/// Caller-rendered file input kind.
pub const CALLER_RENDERED_FILE_INPUT_KIND: &str = "computwin.caller-rendered-file.v1";

/// Reject `found` unless it is the one accepted format `accepted`, with the
/// common message (`unsupported {what} format: found ..., accepted ...`).
pub(crate) fn admit(what: &str, found: &str, accepted: &str) -> Result<()> {
    fabric_model::format_id::admit_format(what, found, accepted).map_err(anyhow::Error::msg)
}

/// Closed registry of artifact families: schema kind, media type, whether the
/// file is an exact-import source, and its path rule.
struct Family {
    schema_kind: &'static str,
    media_type: &'static str,
    exact_import: bool,
    path: FamilyPath,
    /// Name the workspace audit records for a set that wrote this family
    /// (RT-ARCH-767).
    audit_name: &'static str,
}

enum FamilyPath {
    Fixed(&'static str),
    PanelSheet,
}

const FAMILIES: &[Family] = &[
    Family {
        schema_kind: crate::manufacturing::COMPANION_FORMAT,
        media_type: "application/json",
        exact_import: true,
        path: FamilyPath::Fixed(crate::manufacturing::COMPANION_NAME),
        audit_name: "manufacturing_companion",
    },
    Family {
        schema_kind: crate::manufacturing::MODEL_KIND,
        media_type: "application/vnd.sqlite3",
        exact_import: false,
        path: FamilyPath::Fixed(crate::manufacturing::MODEL_NAME),
        audit_name: "manufacturing_model",
    },
    Family {
        schema_kind: crate::manufacturing::SEAL_KIND,
        media_type: "application/json",
        exact_import: false,
        path: FamilyPath::Fixed(crate::manufacturing::SEAL_NAME),
        audit_name: "manufacturing_model_integrity",
    },
    Family {
        schema_kind: crate::manufacturing::SCHEDULE_KIND,
        media_type: "text/csv",
        exact_import: false,
        path: FamilyPath::Fixed("cable_schedule.csv"),
        audit_name: "cable_schedule",
    },
    Family {
        schema_kind: CABLE_SCHEDULE_SCHEMA_KIND,
        media_type: "text/csv",
        exact_import: false,
        path: FamilyPath::Fixed("cable_schedule.csv"),
        audit_name: "cable_schedule",
    },
    Family {
        schema_kind: CABLE_ASSEMBLY_SCHEDULE_SCHEMA_KIND,
        media_type: "text/csv",
        exact_import: false,
        path: FamilyPath::Fixed("cable_assembly_schedule.csv"),
        audit_name: "cable_assembly_schedule",
    },
    Family {
        schema_kind: BOM_SCHEMA_KIND,
        media_type: "text/csv",
        exact_import: false,
        path: FamilyPath::Fixed("bom.csv"),
        audit_name: "bom",
    },
    Family {
        schema_kind: VALIDATED_MATERIALIZED_BOM_SCHEMA_KIND,
        media_type: "text/csv",
        exact_import: false,
        path: FamilyPath::Fixed("validated_materialized_bom.csv"),
        audit_name: "validated_materialized_bom",
    },
    Family {
        schema_kind: crate::MATERIALIZED_BOM_RECEIPT_FORMAT,
        media_type: "application/json",
        exact_import: false,
        path: FamilyPath::Fixed("validated_materialized_bom.receipt.json"),
        audit_name: "validated_materialized_bom_receipt",
    },
    Family {
        schema_kind: CABLE_LABELS_SCHEMA_KIND,
        media_type: "text/csv",
        exact_import: false,
        path: FamilyPath::Fixed("cable_labels.csv"),
        audit_name: "labels",
    },
    Family {
        schema_kind: PANEL_FACE_SHEET_SCHEMA_KIND,
        media_type: "text/csv",
        exact_import: false,
        path: FamilyPath::PanelSheet,
        audit_name: "face_sheets",
    },
    Family {
        schema_kind: PANEL_FACE_SHEET_MANIFEST_FORMAT,
        media_type: "application/json",
        exact_import: false,
        path: FamilyPath::Fixed("panels/manifest.v1.json"),
        audit_name: "face_sheets",
    },
    Family {
        schema_kind: WORK_ORDERS_SCHEMA_KIND,
        media_type: "text/csv",
        exact_import: false,
        path: FamilyPath::Fixed("work_orders.csv"),
        audit_name: "work_orders",
    },
    Family {
        schema_kind: COSTED_BOM_SCHEMA_KIND,
        media_type: "text/csv",
        exact_import: false,
        path: FamilyPath::Fixed("costed_bom.csv"),
        audit_name: "costed_bom",
    },
    Family {
        schema_kind: EGRESS_AUTHORITY_SCHEMA_KIND,
        media_type: "application/json",
        exact_import: false,
        path: FamilyPath::Fixed("authority.json"),
        audit_name: "authority_metadata",
    },
];

fn family(schema_kind: &str) -> Option<&'static Family> {
    FAMILIES
        .iter()
        .find(|family| family.schema_kind == schema_kind)
}

/// External pricing input: the resolver plus the exact catalog bytes digest.
pub struct PricingInput<'a> {
    /// Resolver applied to each costed BOM line.
    pub resolve: &'a dyn Fn(&BomLine) -> Result<ResolvedCost>,
    /// `sha256:<hex>` of the exact catalog file bytes the resolver was built from.
    pub catalog_digest: String,
    /// Media type of the catalog file (for example `text/csv`).
    pub catalog_media_type: String,
}

/// A caller-rendered file (for example `authority.json`) included in the set.
#[derive(Debug, Clone)]
pub struct CallerArtifactFile {
    pub relative_path: String,
    pub schema_kind: String,
    pub bytes: Vec<u8>,
}

/// Everything that determines one artifact set.
pub struct ArtifactSetRequest<'a> {
    pub view: &'a ValidatedMaterializedView,
    /// Only an approved, freshness-checked plan can drive work orders.
    pub plan: Option<&'a ValidatedReconcilePlan>,
    /// The HEAD-desired change and its drift classification; it labels the
    /// work orders and never removes one (RT-ARCH-767).
    pub classification: Option<&'a PlannedChangeClassification>,
    pub options: &'a ArtifactOptions,
    pub pricing: Option<PricingInput<'a>>,
    pub caller_files: Vec<CallerArtifactFile>,
}

/// Result of committing an artifact set.
#[derive(Debug, Clone)]
pub struct ArtifactSetOutcome {
    /// Every published file, in manifest order, followed by the manifest.
    pub paths: Vec<PathBuf>,
    pub manifest_path: PathBuf,
    /// `sha256:<hex>` of the exact manifest bytes.
    pub manifest_digest: String,
    /// Digest of the approved plan the set bound, also when that plan
    /// produced no work orders.
    pub plan_digest: Option<String>,
    pub costed: Option<CostedBomSummary>,
    /// Part coverage of the validated BOM in component lines, when rendered.
    pub bom_coverage: Option<BomCoverage>,
    /// Audit names of the families the set wrote, in registry order, each
    /// once (RT-ARCH-767). The manifest itself is not a family.
    pub formats: Vec<&'static str>,
    /// Why requested work orders were not written:
    /// [`WORK_ORDERS_NOT_WRITTEN_NO_PLAN`] or
    /// [`WORK_ORDERS_NOT_WRITTEN_NO_DIFFS`]; `None` when they were written or
    /// not requested.
    pub work_orders_not_written: Option<&'static str>,
}

/// Work orders were requested without an approved, current plan.
pub const WORK_ORDERS_NOT_WRITTEN_NO_PLAN: &str = "no approved reconciliation plan was supplied";
/// Work orders were requested, but the bound plan has no diff.
pub const WORK_ORDERS_NOT_WRITTEN_NO_DIFFS: &str = "the reconciliation plan has no diffs";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Producer {
    name: String,
    version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct InputBinding {
    kind: String,
    digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    media_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    value: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManifestEntry {
    relative_path: String,
    schema_kind: String,
    media_type: String,
    exact_import: bool,
    size_bytes: u64,
    digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    subject_id: Option<String>,
    inputs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SetManifest {
    manifest_format: String,
    producer: Producer,
    path_encoding: String,
    inputs: BTreeMap<String, InputBinding>,
    entries: Vec<ManifestEntry>,
}

struct PreparedFile {
    entry: ManifestEntry,
    bytes: Vec<u8>,
    /// A file too large to hold is written to a staging file as it is made (RT-ARCH-1030): its
    /// bytes are there, `bytes` is empty, and commit moves it into place.
    staged: Option<PathBuf>,
    family: &'static Family,
}

mod term_set;
pub use term_set::{PanelSheetRow, StreamedFile, TermSetBuilder};

fn canonical_json_digest(value: &serde_json::Value) -> Result<String> {
    // serde_json::Value objects are BTreeMap-backed (no preserve_order), so
    // this serialization is key-sorted and deterministic.
    Ok(exact_sha256_digest(&serde_json::to_vec(value)?))
}

fn options_value(options: &ArtifactOptions) -> serde_json::Value {
    serde_json::json!({
        "cable_schedule": options.cable_schedule,
        "bom": options.bom,
        "labels": options.labels,
        "face_sheets": options.face_sheets,
        "work_orders": options.work_orders,
    })
}

fn upstream_receipt_value(view: &ValidatedMaterializedView) -> serde_json::Value {
    let receipt = view.receipt();
    serde_json::json!({
        "semantics_version": receipt.semantics_version(),
        "schema_version": receipt.schema_version(),
        "tool_version": receipt.tool_version(),
        "links": receipt.links().iter().map(|link| serde_json::json!({
            "obligation": link.obligation,
            "validator": link.validator,
            "in_hash": link.in_hash.as_str(),
            "out_hash": link.out_hash.as_str(),
        })).collect::<Vec<_>>(),
    })
}

/// `sha256:<hex>` digest of the canonical upstream validation receipt that a
/// set manifest binds as its `materialized_view` input.
pub fn upstream_receipt_digest(view: &ValidatedMaterializedView) -> Result<String> {
    canonical_json_digest(&upstream_receipt_value(view))
}

/// `sha256:<hex>` digest of the canonical `computwin.reconcile-plan`
/// document bytes (plan, receipt and approval) bound by a set manifest's
/// `reconcile_plan` input.
pub fn reconcile_plan_digest(plan: &ValidatedReconcilePlan) -> Result<String> {
    Ok(plan
        .document()
        .digest()
        .context("Failed to digest the validated reconciliation plan document")?
        .to_string())
}

/// Validate a manifest relative path: `/`-separated portable components with
/// no empty, dot, hidden, absolute, drive or backslash forms.
fn preflight_relative_path(path: &str) -> Result<()> {
    anyhow::ensure!(
        !path.is_empty() && path.len() <= 255,
        "artifact path '{path}' has invalid length"
    );
    let components = path.split('/').collect::<Vec<_>>();
    anyhow::ensure!(
        components.len() <= 2,
        "artifact path '{path}' is nested too deeply"
    );
    for component in &components {
        anyhow::ensure!(
            !component.is_empty()
                && !component.starts_with('.')
                && component.bytes().all(|byte| {
                    byte.is_ascii_lowercase()
                        || byte.is_ascii_digit()
                        || matches!(byte, b'_' | b'-' | b'.')
                }),
            "artifact path '{path}' violates {ARTIFACT_RELATIVE_PATH_ENCODING}"
        );
    }
    let mut parsed = Path::new(path).components();
    anyhow::ensure!(
        parsed.all(|component| matches!(component, Component::Normal(_))),
        "artifact path '{path}' is not a normal relative path"
    );
    anyhow::ensure!(
        path != ARTIFACT_SET_MANIFEST_NAME,
        "artifact path '{path}' collides with the set manifest"
    );
    Ok(())
}

/// Check one entry's path, kind, media type and subject against the closed
/// family registry.
fn check_entry_contract(entry: &ManifestEntry) -> Result<()> {
    preflight_relative_path(&entry.relative_path)?;
    let Some(family) = family(&entry.schema_kind) else {
        // The path names the family; report the schema kinds it accepts (a
        // manufacturing set and a plain set both write `cable_schedule.csv`).
        let mut accepted: Vec<&str> = FAMILIES
            .iter()
            .filter(|family| {
                matches!(family.path, FamilyPath::Fixed(path) if path == entry.relative_path)
            })
            .map(|family| family.schema_kind)
            .collect();
        if accepted.is_empty() && entry.relative_path.starts_with("panels/") {
            accepted.push(PANEL_FACE_SHEET_SCHEMA_KIND);
        }
        anyhow::ensure!(
            !accepted.is_empty(),
            "artifact '{}' has unknown schema_kind '{}'",
            entry.relative_path,
            entry.schema_kind
        );
        return Err(anyhow::Error::msg(
            fabric_model::format_id::unsupported_format(
                &format!("artifact {}", entry.relative_path),
                &entry.schema_kind,
                &accepted
                    .iter()
                    .fold(String::new(), |names, kind| match names.as_str() {
                        "" => (*kind).to_owned(),
                        _ => format!("{names} or {kind}"),
                    }),
            ),
        ));
    };
    anyhow::ensure!(
        entry.media_type == family.media_type,
        "artifact '{}' media_type '{}' does not match {}",
        entry.relative_path,
        entry.media_type,
        entry.schema_kind
    );
    anyhow::ensure!(
        entry.exact_import == family.exact_import,
        "artifact '{}' falsely declares exact_import",
        entry.relative_path
    );
    match family.path {
        FamilyPath::Fixed(path) => {
            anyhow::ensure!(
                entry.relative_path == path && entry.subject_id.is_none(),
                "artifact '{}' does not match fixed path for {}",
                entry.relative_path,
                entry.schema_kind
            );
        }
        FamilyPath::PanelSheet => {
            let file_name = entry
                .relative_path
                .strip_prefix("panels/")
                .with_context(|| {
                    format!("panel sheet '{}' not under panels/", entry.relative_path)
                })?;
            preflight_panel_face_sheet_file_name(file_name)?;
            let subject = entry.subject_id.as_deref().with_context(|| {
                format!("panel sheet '{}' has no subject_id", entry.relative_path)
            })?;
            anyhow::ensure!(
                encode_panel_face_sheet_filename(subject)? == file_name,
                "panel sheet '{}' does not encode subject_id '{}'",
                entry.relative_path,
                subject
            );
        }
    }
    let digest = entry
        .digest
        .strip_prefix("sha256:")
        .context("artifact digest must use sha256")?;
    anyhow::ensure!(
        digest.len() == 64
            && digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "artifact '{}' has malformed digest",
        entry.relative_path
    );
    Ok(())
}

fn prepared(
    relative_path: &str,
    schema_kind: &str,
    bytes: Vec<u8>,
    subject_id: Option<String>,
    inputs: &[&str],
) -> Result<PreparedFile> {
    let family = family(schema_kind)
        .with_context(|| format!("unregistered artifact schema kind '{schema_kind}'"))?;
    let entry = ManifestEntry {
        relative_path: relative_path.to_string(),
        schema_kind: schema_kind.to_string(),
        media_type: family.media_type.to_string(),
        exact_import: family.exact_import,
        size_bytes: u64::try_from(bytes.len()).context("artifact too large")?,
        digest: exact_sha256_digest(&bytes),
        subject_id,
        inputs: inputs.iter().map(|input| input.to_string()).collect(),
    };
    check_entry_contract(&entry)?;
    Ok(PreparedFile {
        entry,
        bytes,
        staged: None,
        family,
    })
}

/// Render, bind and atomically commit a complete artifact set.
pub fn generate_artifact_set(
    request: ArtifactSetRequest<'_>,
    output: &Path,
) -> Result<ArtifactSetOutcome> {
    prepare_artifact_set(request)?.commit(output)
}

/// Render and bind a complete artifact set in memory without writing
/// anything (RT-ARCH-771). [`PreparedArtifactSet::commit`] writes exactly
/// [`PreparedArtifactSet::relative_paths`]; [`PreparedArtifactSet::preflight`]
/// runs commit's read-only checks, so a dry-run refuses what a run refuses.
pub fn prepare_artifact_set(request: ArtifactSetRequest<'_>) -> Result<PreparedArtifactSet> {
    prepare_artifact_set_plain(request)
}

/// A rendered artifact set that has not been written.
pub struct PreparedArtifactSet {
    /// The directory of the staged files, removed with the set.
    _stage: Option<tempfile::TempDir>,
    files: Vec<PreparedFile>,
    panel_sheets: Option<Vec<super::PreparedPanelArtifact>>,
    manifest_bytes: Vec<u8>,
    plan_digest: Option<String>,
    costed: Option<CostedBomSummary>,
    bom_coverage: Option<BomCoverage>,
    work_orders_not_written: Option<&'static str>,
}

impl PreparedArtifactSet {
    /// Every file commit writes, `/`-separated and relative to the output
    /// root, in manifest order, followed by the manifest.
    pub fn relative_paths(&self) -> Vec<String> {
        self.files
            .iter()
            .map(|file| file.entry.relative_path.clone())
            .chain([ARTIFACT_SET_MANIFEST_NAME.to_string()])
            .collect()
    }

    /// `sha256:<hex>` of the exact manifest bytes commit writes.
    pub fn manifest_digest(&self) -> String {
        exact_sha256_digest(&self.manifest_bytes)
    }

    /// Digest of the approved plan the set binds, also when that plan
    /// produces no work orders.
    pub fn plan_digest(&self) -> Option<&str> {
        self.plan_digest.as_deref()
    }

    /// Why requested work orders will not be written; see
    /// [`ArtifactSetOutcome::work_orders_not_written`].
    pub fn work_orders_not_written(&self) -> Option<&'static str> {
        self.work_orders_not_written
    }

    /// Count actions and reasons in the exact work-order data that commit writes.
    pub fn work_order_counts(&self) -> Result<BTreeMap<(String, String), usize>> {
        let mut counts = BTreeMap::new();
        let Some(file) = self
            .files
            .iter()
            .find(|file| file.entry.schema_kind == WORK_ORDERS_SCHEMA_KIND)
        else {
            return Ok(counts);
        };
        let input: Box<dyn std::io::Read + '_> = match &file.staged {
            Some(path) => Box::new(std::fs::File::open(path)?),
            None => Box::new(file.bytes.as_slice()),
        };
        let mut csv = csv::Reader::from_reader(input);
        let headers = csv.headers()?;
        let action = headers
            .iter()
            .position(|header| header == "action")
            .context("work orders have no action column")?;
        let reason = headers
            .iter()
            .position(|header| header == "reason")
            .context("work orders have no reason column")?;
        for row in csv.records() {
            let row = row?;
            *counts
                .entry((row[action].to_owned(), row[reason].to_owned()))
                .or_default() += 1;
        }
        Ok(counts)
    }

    /// Audit names of the families the set writes, in registry order.
    pub fn formats(&self) -> Vec<&'static str> {
        FAMILIES
            .iter()
            .filter(|family| {
                self.files
                    .iter()
                    .any(|file| std::ptr::eq(file.family, *family))
            })
            .map(|family| family.audit_name)
            .fold(Vec::new(), |mut formats, name| {
                if !formats.contains(&name) {
                    formats.push(name);
                }
                formats
            })
    }

    /// Commit's read-only checks against `output`: every refusal commit
    /// would give before its first write, with the same message. Nothing is
    /// created, written or removed.
    pub fn preflight(&self, output: &Path) -> Result<()> {
        preflight_publication(output, &self.files, self.panel_sheets.is_some()).map(|_| ())
    }

    /// Write the set: [`Self::preflight`], then publication.
    pub fn commit(self, output: &Path) -> Result<ArtifactSetOutcome> {
        let formats = self.formats();
        commit(
            output,
            &self.files,
            self.panel_sheets.as_deref(),
            &self.manifest_bytes,
        )?;
        let output = normalized_artifact_output_root(output);
        let mut paths = self
            .files
            .iter()
            .map(|file| output.join(&file.entry.relative_path))
            .collect::<Vec<_>>();
        let manifest_path = output.join(ARTIFACT_SET_MANIFEST_NAME);
        paths.push(manifest_path.clone());
        Ok(ArtifactSetOutcome {
            paths,
            manifest_path,
            manifest_digest: exact_sha256_digest(&self.manifest_bytes),
            plan_digest: self.plan_digest,
            costed: self.costed,
            bom_coverage: self.bom_coverage,
            formats,
            work_orders_not_written: self.work_orders_not_written,
        })
    }
}

fn prepare_artifact_set_plain(request: ArtifactSetRequest<'_>) -> Result<PreparedArtifactSet> {
    let view = request.view;
    // The one ArtifactFacts validation and BOM enumeration of this set,
    // shared by every writer below (RT-ARCH-762).
    let input = crate::ArtifactInput::new(view)?;

    // 1. Inputs.
    let mut inputs = BTreeMap::new();
    let receipt_value = upstream_receipt_value(view);
    inputs.insert(
        INPUT_MATERIALIZED_VIEW.to_string(),
        InputBinding {
            kind: MATERIALIZED_VIEW_INPUT_KIND.into(),
            digest: canonical_json_digest(&receipt_value)?,
            media_type: None,
            value: None,
        },
    );
    let options = options_value(request.options);
    inputs.insert(
        INPUT_ARTIFACT_OPTIONS.to_string(),
        InputBinding {
            kind: ARTIFACT_OPTIONS_INPUT_KIND.into(),
            digest: canonical_json_digest(&options)?,
            media_type: None,
            value: Some(options),
        },
    );

    // 2. Render every requested artifact to final bytes.
    let view_inputs = [INPUT_MATERIALIZED_VIEW, INPUT_ARTIFACT_OPTIONS];
    let mut files = Vec::new();
    let mut panel_sheets = None;
    let mut plan_digest = None;
    let mut work_orders_not_written = None;
    let mut costed = None;
    let mut bom_coverage = None;
    if request.options.cable_schedule {
        files.push(prepared(
            "cable_schedule.csv",
            CABLE_SCHEDULE_SCHEMA_KIND,
            cable_schedule_bytes(&input)?,
            None,
            &view_inputs,
        )?);
        // RT-ARCH-105: each assembly keeps one identity in its own schedule;
        // cable_schedule.csv lists only its mated legs (RT-ARCH-767).
        if !view.get().cable_assemblies.is_empty() {
            files.push(prepared(
                "cable_assembly_schedule.csv",
                CABLE_ASSEMBLY_SCHEDULE_SCHEMA_KIND,
                cable_assembly_schedule_bytes(&input)?,
                None,
                &view_inputs,
            )?);
        }
    }
    if request.options.bom {
        files.push(prepared(
            "bom.csv",
            BOM_SCHEMA_KIND,
            bom_bytes(&input)?,
            None,
            &view_inputs,
        )?);
        let (bom, receipt, coverage) = materialized_bom_bytes(&input)?;
        bom_coverage = Some(coverage);
        files.push(prepared(
            "validated_materialized_bom.csv",
            VALIDATED_MATERIALIZED_BOM_SCHEMA_KIND,
            bom,
            None,
            &view_inputs,
        )?);
        files.push(prepared(
            "validated_materialized_bom.receipt.json",
            crate::MATERIALIZED_BOM_RECEIPT_FORMAT,
            receipt,
            None,
            &view_inputs,
        )?);
    }
    if request.options.labels {
        files.push(prepared(
            "cable_labels.csv",
            CABLE_LABELS_SCHEMA_KIND,
            cable_labels_bytes(&input)?,
            None,
            &view_inputs,
        )?);
    }
    if request.options.face_sheets {
        let sheets = prepare_panel_face_sheets(&input)?;
        for sheet in &sheets {
            let (relative_path, kind) = match &sheet.panel_id {
                Some(_) => (
                    format!("panels/{}", sheet.file_name),
                    PANEL_FACE_SHEET_SCHEMA_KIND,
                ),
                None => (
                    format!("panels/{PANEL_FACE_SHEET_MANIFEST_NAME}"),
                    PANEL_FACE_SHEET_MANIFEST_FORMAT,
                ),
            };
            files.push(prepared(
                &relative_path,
                kind,
                sheet.bytes.clone(),
                sheet.panel_id.clone(),
                &view_inputs,
            )?);
        }
        panel_sheets = Some(sheets);
    }
    if request.options.work_orders {
        if let Some(validated) = request.plan {
            let digest = reconcile_plan_digest(validated)?;
            let plan = validated.plan();
            inputs.insert(
                INPUT_RECONCILE_PLAN.to_string(),
                InputBinding {
                    kind: RECONCILE_PLAN_INPUT_KIND.into(),
                    digest: digest.clone(),
                    media_type: None,
                    value: None,
                },
            );
            plan_digest = Some(digest);
            let mut work_inputs = vec![
                INPUT_RECONCILE_PLAN,
                INPUT_MATERIALIZED_VIEW,
                INPUT_ARTIFACT_OPTIONS,
            ];
            if let Some(planned) = request.classification {
                inputs.insert(
                    INPUT_DRIFT_CLASSIFICATION.to_string(),
                    InputBinding {
                        kind: DRIFT_CLASSIFICATION_INPUT_KIND.into(),
                        digest: drift_classification_digest(planned)?,
                        media_type: None,
                        value: None,
                    },
                );
                work_inputs.push(INPUT_DRIFT_CLASSIFICATION);
            }
            // RT-ARCH-767: every diff is work; the classification only
            // labels it.
            if plan.diffs.is_empty() {
                work_orders_not_written = Some(WORK_ORDERS_NOT_WRITTEN_NO_DIFFS);
            } else {
                files.push(prepared(
                    "work_orders.csv",
                    WORK_ORDERS_SCHEMA_KIND,
                    work_order_bytes(plan, request.classification, Some(&input))?,
                    None,
                    &work_inputs,
                )?);
            }
        } else {
            work_orders_not_written = Some(WORK_ORDERS_NOT_WRITTEN_NO_PLAN);
        }
    }
    if let Some(pricing) = &request.pricing {
        let catalog_digest = pricing.catalog_digest.clone();
        anyhow::ensure!(
            catalog_digest.starts_with("sha256:") && catalog_digest.len() == 71,
            "pricing catalog digest must be sha256:<64 hex>"
        );
        inputs.insert(
            INPUT_PRICING_CATALOG.to_string(),
            InputBinding {
                kind: PRICE_CATALOG_INPUT_KIND.into(),
                digest: catalog_digest,
                media_type: Some(pricing.catalog_media_type.clone()),
                value: None,
            },
        );
        let currency = serde_json::json!({
            "registry": fabric_model::money::CURRENCY_REGISTRY_VERSION,
            "rounding": fabric_model::money::MONEY_ROUNDING_POLICY,
            "text_format": fabric_model::money::MONEY_TEXT_FORMAT,
        });
        inputs.insert(
            INPUT_CURRENCY_SEMANTICS.to_string(),
            InputBinding {
                kind: CURRENCY_SEMANTICS_INPUT_KIND.into(),
                digest: canonical_json_digest(&currency)?,
                media_type: None,
                value: Some(currency),
            },
        );
        let (bytes, summary) = costed_bom_bytes(&input, pricing.resolve)?;
        files.push(prepared(
            "costed_bom.csv",
            COSTED_BOM_SCHEMA_KIND,
            bytes,
            None,
            &[
                INPUT_MATERIALIZED_VIEW,
                INPUT_PRICING_CATALOG,
                INPUT_CURRENCY_SEMANTICS,
            ],
        )?);
        costed = Some(summary);
    }
    if !request.caller_files.is_empty() {
        inputs.insert(
            INPUT_CALLER_METADATA.to_string(),
            InputBinding {
                kind: CALLER_RENDERED_FILE_INPUT_KIND.into(),
                digest: canonical_json_digest(&serde_json::json!(request
                    .caller_files
                    .iter()
                    .map(|file| (file.relative_path.clone(), exact_sha256_digest(&file.bytes)))
                    .collect::<BTreeMap<_, _>>()))?,
                media_type: None,
                value: None,
            },
        );
    }
    for file in &request.caller_files {
        anyhow::ensure!(
            matches!(family(&file.schema_kind), Some(Family { path: FamilyPath::Fixed(path), .. }) if *path == file.relative_path)
                && file.schema_kind == EGRESS_AUTHORITY_SCHEMA_KIND,
            "caller artifact '{}' is not a registered caller-rendered family",
            file.relative_path
        );
        files.push(prepared(
            &file.relative_path,
            &file.schema_kind,
            file.bytes.clone(),
            None,
            &[INPUT_CALLER_METADATA],
        )?);
    }

    files.sort_by(|left, right| left.entry.relative_path.cmp(&right.entry.relative_path));
    for pair in files.windows(2) {
        anyhow::ensure!(
            pair[0].entry.relative_path != pair[1].entry.relative_path,
            "artifact set names '{}' twice",
            pair[0].entry.relative_path
        );
    }
    let manifest = SetManifest {
        manifest_format: ARTIFACT_SET_MANIFEST_FORMAT.into(),
        producer: Producer {
            name: env!("CARGO_PKG_NAME").into(),
            version: PRODUCER_VERSION.into(),
        },
        path_encoding: ARTIFACT_RELATIVE_PATH_ENCODING.into(),
        inputs,
        entries: files.iter().map(|file| file.entry.clone()).collect(),
    };
    let mut manifest_bytes = serde_json::to_vec_pretty(&manifest)
        .context("Failed to serialize artifact set manifest")?;
    manifest_bytes.push(b'\n');

    Ok(PreparedArtifactSet {
        _stage: None,
        files,
        panel_sheets,
        manifest_bytes,
        plan_digest,
        costed,
        bom_coverage,
        work_orders_not_written,
    })
}

fn preflight_regular_or_missing(path: &Path) -> Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() => Ok(true),
        Ok(_) => anyhow::bail!(
            "artifact publication target '{}' is not a regular file",
            path.display()
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).with_context(|| format!("Failed to preflight {}", path.display())),
    }
}

fn publish_file(root: &Path, relative_path: &str, bytes: &[u8]) -> Result<()> {
    let target = root.join(relative_path);
    let temp = root.join(format!(".{relative_path}.computwin-set-v1.tmp"));
    preflight_regular_or_missing(&target)?;
    anyhow::ensure!(
        !preflight_regular_or_missing(&temp)?,
        "artifact publication found stale staging file '{}'",
        temp.display()
    );
    let staged = (|| -> Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .with_context(|| format!("Failed to stage {}", temp.display()))?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp, &target)
            .with_context(|| format!("Failed to publish {}", target.display()))
    })();
    if staged.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    staged
}

/// Move a staged file into place: a rename, or a copy through a temporary name where the staging
/// directory is on another filesystem.
fn publish_staged(root: &Path, relative_path: &str, staged: &Path) -> Result<()> {
    let target = root.join(relative_path);
    preflight_regular_or_missing(&target)?;
    if std::fs::rename(staged, &target).is_err() {
        let temp = root.join(format!(".{relative_path}.computwin-set-v1.tmp"));
        anyhow::ensure!(
            !preflight_regular_or_missing(&temp)?,
            "artifact publication found stale staging file '{}'",
            temp.display()
        );
        let copied = std::fs::copy(staged, &temp)
            .with_context(|| format!("Failed to stage {}", temp.display()))
            .and_then(|_| {
                std::fs::rename(&temp, &target)
                    .with_context(|| format!("Failed to publish {}", target.display()))
            });
        if copied.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        copied?;
    }
    std::fs::File::open(&target)
        .and_then(|file| file.sync_all())
        .with_context(|| format!("Failed to sync {}", target.display()))
}

/// The size and `sha256:<hex>` digest of a regular file, read in blocks, or `None` if it is
/// missing.
fn hash_regular(path: &Path) -> Result<Option<(u64, String)>> {
    use std::io::Read as _;
    if !preflight_regular_or_missing(path)? {
        return Ok(None);
    }
    let mut file =
        std::fs::File::open(path).with_context(|| format!("Failed to read {}", path.display()))?;
    let mut hasher = <sha2::Sha256 as sha2::Digest>::new();
    let mut block = vec![0u8; 1 << 20];
    let mut size = 0u64;
    loop {
        let read = file
            .read(&mut block)
            .with_context(|| format!("Failed to read {}", path.display()))?;
        if read == 0 {
            break;
        }
        sha2::Digest::update(&mut hasher, &block[..read]);
        size += read as u64;
    }
    Ok(Some((
        size,
        format!("sha256:{:x}", sha2::Digest::finalize(hasher)),
    )))
}

fn sync_dir(path: &Path) -> Result<()> {
    #[cfg(unix)]
    std::fs::File::open(path)
        .and_then(|directory| directory.sync_all())
        .with_context(|| format!("Failed to sync {}", path.display()))?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn read_regular(path: &Path) -> Result<Option<Vec<u8>>> {
    if !preflight_regular_or_missing(path)? {
        return Ok(None);
    }
    Ok(Some(std::fs::read(path).with_context(|| {
        format!("Failed to read {}", path.display())
    })?))
}

/// What commit's read-only preflight found: whether a prior manifest
/// exists, and the prior owned files the new set retires.
struct Publication {
    root: PathBuf,
    manifest_path: PathBuf,
    prior: bool,
    retire: Vec<PathBuf>,
}

/// Every check commit makes before its first write, without writing.
fn preflight_publication(
    output: &Path,
    files: &[PreparedFile],
    panel_sheets: bool,
) -> Result<Publication> {
    let root = normalized_artifact_output_root(output);
    if std::fs::symlink_metadata(&root).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        anyhow::bail!("authorized artifact output may not be a symlink");
    }

    // Preflight before any write: every fixed target is regular-or-missing,
    // and a prior manifest (if any) is strictly valid so that the files it
    // owns can be identified for retirement.
    let prior_bom_receipt = root.join("validated_materialized_bom.receipt.json");
    if let Some(bytes) = read_regular(&prior_bom_receipt)? {
        let prior: serde_json::Value = serde_json::from_slice(&bytes)
            .context("existing validated BOM receipt is invalid; refusing to replace")?;
        super::admit_receipt_format(&prior)
            .context("refusing to replace the validated BOM receipt")?;
    }
    if panel_sheets {
        let panels = root.join("panels");
        match std::fs::symlink_metadata(&panels) {
            Ok(metadata) if metadata.file_type().is_dir() => {}
            Ok(_) => anyhow::bail!("panel artifact path is not a directory"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Failed to preflight {}", panels.display()))
            }
        }
    }
    let manifest_path = root.join(ARTIFACT_SET_MANIFEST_NAME);
    let prior =
        match read_regular(&manifest_path)? {
            Some(bytes) => Some(parse_manifest(&bytes).context(
                "existing artifact set manifest is invalid; refusing to replace the set",
            )?),
            None => None,
        };
    let new_paths = files
        .iter()
        .map(|file| file.entry.relative_path.as_str())
        .collect::<BTreeSet<_>>();
    for file in files {
        if !file.entry.relative_path.starts_with("panels/") {
            preflight_regular_or_missing(&root.join(&file.entry.relative_path))?;
        }
    }
    let mut retire = Vec::new();
    if let Some(prior) = &prior {
        for entry in &prior.entries {
            if new_paths.contains(entry.relative_path.as_str()) {
                continue;
            }
            // Panel sheets are replaced as one directory by the panel writer
            // when face sheets are requested again.
            if panel_sheets && entry.relative_path.starts_with("panels/") {
                continue;
            }
            let path = root.join(&entry.relative_path);
            match hash_regular(&path)? {
                Some((_, digest)) if digest == entry.digest => retire.push(path),
                Some(_) => anyhow::bail!(
                    "prior artifact '{}' was modified after its manifest; refusing to retire it",
                    entry.relative_path
                ),
                None => {}
            }
        }
    }
    for file in files {
        if !file.entry.relative_path.starts_with("panels/") {
            preflight_staging_path(&root, &file.entry.relative_path)?;
        }
    }
    preflight_staging_path(&root, ARTIFACT_SET_MANIFEST_NAME)?;
    if panel_sheets {
        // RT-ARCH-771: the panel writer's ownership checks, read-only, so an
        // edited prior face sheet is refused before any byte is written.
        super::preflight_panel_face_sheets(&root)?;
    }
    Ok(Publication {
        root,
        manifest_path,
        prior: prior.is_some(),
        retire,
    })
}

/// The staging file publish_file creates must not already exist.
fn preflight_staging_path(root: &Path, relative_path: &str) -> Result<()> {
    let temp = root.join(format!(".{relative_path}.computwin-set-v1.tmp"));
    anyhow::ensure!(
        !preflight_regular_or_missing(&temp)?,
        "artifact publication found stale staging file '{}'",
        temp.display()
    );
    Ok(())
}

fn commit(
    output: &Path,
    files: &[PreparedFile],
    panel_sheets: Option<&[super::PreparedPanelArtifact]>,
    manifest_bytes: &[u8],
) -> Result<()> {
    let Publication {
        root,
        manifest_path,
        prior,
        retire,
    } = preflight_publication(output, files, panel_sheets.is_some())?;

    std::fs::create_dir_all(&root)
        .with_context(|| format!("Failed to create {}", root.display()))?;
    // Retract trust in the prior set before replacing any byte.
    if prior || manifest_path.exists() {
        std::fs::remove_file(&manifest_path)
            .with_context(|| format!("Failed to retract {}", manifest_path.display()))?;
        sync_dir(&root)?;
    }

    for file in files {
        if file.entry.relative_path.starts_with("panels/") {
            continue;
        }
        match &file.staged {
            Some(staged) => publish_staged(&root, &file.entry.relative_path, staged)?,
            None => publish_file(&root, &file.entry.relative_path, &file.bytes)?,
        }
    }
    if let Some(sheets) = panel_sheets {
        write_prepared_panel_face_sheets(&root, sheets)?;
    }
    for path in &retire {
        std::fs::remove_file(path)
            .with_context(|| format!("Failed to retire {}", path.display()))?;
    }
    let panels = root.join("panels");
    if panel_sheets.is_none()
        && retire.iter().any(|path| path.starts_with(&panels))
        && std::fs::read_dir(&panels).is_ok_and(|mut entries| entries.next().is_none())
    {
        std::fs::remove_dir(&panels)
            .with_context(|| format!("Failed to retire {}", panels.display()))?;
    }
    sync_dir(&root)?;

    publish_file(&root, ARTIFACT_SET_MANIFEST_NAME, manifest_bytes)?;
    sync_dir(&root)
}

fn parse_manifest(bytes: &[u8]) -> Result<SetManifest> {
    let manifest: SetManifest =
        serde_json::from_slice(bytes).context("Failed to parse artifact set manifest")?;
    admit(
        "artifact set manifest",
        &manifest.manifest_format,
        ARTIFACT_SET_MANIFEST_FORMAT,
    )?;
    admit(
        "artifact set path encoding",
        &manifest.path_encoding,
        ARTIFACT_RELATIVE_PATH_ENCODING,
    )?;
    anyhow::ensure!(
        !manifest.producer.name.is_empty() && !manifest.producer.version.is_empty(),
        "artifact set manifest has no producer identity"
    );
    let known_inputs = [
        INPUT_MATERIALIZED_VIEW,
        INPUT_ARTIFACT_OPTIONS,
        INPUT_RECONCILE_PLAN,
        INPUT_DRIFT_CLASSIFICATION,
        INPUT_PRICING_CATALOG,
        INPUT_CURRENCY_SEMANTICS,
        INPUT_CALLER_METADATA,
    ];
    for (name, input) in &manifest.inputs {
        anyhow::ensure!(
            known_inputs.contains(&name.as_str()),
            "artifact set manifest names unknown input '{name}'"
        );
        anyhow::ensure!(
            input.digest.starts_with("sha256:") && input.digest.len() == 71,
            "artifact set input '{name}' has malformed digest"
        );
        match name.as_str() {
            INPUT_MATERIALIZED_VIEW => admit(
                "materialized-view receipt input",
                &input.kind,
                MATERIALIZED_VIEW_INPUT_KIND,
            )?,
            INPUT_ARTIFACT_OPTIONS => admit(
                "artifact-options input",
                &input.kind,
                ARTIFACT_OPTIONS_INPUT_KIND,
            )?,
            INPUT_RECONCILE_PLAN => admit(
                "reconcile-plan input",
                &input.kind,
                RECONCILE_PLAN_INPUT_KIND,
            )?,
            INPUT_DRIFT_CLASSIFICATION => admit(
                "drift-classification input",
                &input.kind,
                DRIFT_CLASSIFICATION_INPUT_KIND,
            )?,
            INPUT_PRICING_CATALOG => {
                admit("price-catalog input", &input.kind, PRICE_CATALOG_INPUT_KIND)?
            }
            INPUT_CURRENCY_SEMANTICS => {
                admit(
                    "currency-semantics input",
                    &input.kind,
                    CURRENCY_SEMANTICS_INPUT_KIND,
                )?;
                if let Some(value) = &input.value {
                    for (key, what, accepted) in [
                        (
                            "registry",
                            "currency registry",
                            fabric_model::money::CURRENCY_REGISTRY_VERSION,
                        ),
                        (
                            "rounding",
                            "money rounding policy",
                            fabric_model::money::MONEY_ROUNDING_POLICY,
                        ),
                        (
                            "text_format",
                            "money text",
                            fabric_model::money::MONEY_TEXT_FORMAT,
                        ),
                    ] {
                        let found = value.get(key).and_then(|item| item.as_str()).unwrap_or("");
                        admit(what, found, accepted)?;
                    }
                }
            }
            INPUT_CALLER_METADATA => admit(
                "caller-rendered file input",
                &input.kind,
                CALLER_RENDERED_FILE_INPUT_KIND,
            )?,
            _ => {}
        }
        if let Some(value) = &input.value {
            anyhow::ensure!(
                canonical_json_digest(value)? == input.digest,
                "artifact set input '{name}' value does not match its digest"
            );
        }
    }
    anyhow::ensure!(
        manifest.inputs.contains_key(INPUT_MATERIALIZED_VIEW)
            || manifest.entries.iter().all(|entry| entry
                .inputs
                .iter()
                .all(|input| input != INPUT_MATERIALIZED_VIEW)),
        "artifact set manifest omits its upstream materialized-view receipt"
    );
    let mut previous: Option<&str> = None;
    let mut subjects = BTreeSet::new();
    for entry in &manifest.entries {
        if let Some(previous) = previous {
            anyhow::ensure!(
                previous < entry.relative_path.as_str(),
                "artifact set entries must be unique and strictly ordered (at '{}')",
                entry.relative_path
            );
        }
        previous = Some(&entry.relative_path);
        check_entry_contract(entry)?;
        anyhow::ensure!(
            !entry.inputs.is_empty(),
            "artifact '{}' binds no inputs",
            entry.relative_path
        );
        for input in &entry.inputs {
            anyhow::ensure!(
                manifest.inputs.contains_key(input),
                "artifact '{}' references undeclared input '{input}'",
                entry.relative_path
            );
        }
        if let Some(subject) = &entry.subject_id {
            anyhow::ensure!(
                subjects.insert(subject.as_str()),
                "artifact set maps subject_id '{subject}' twice"
            );
        }
    }
    Ok(manifest)
}

/// Inputs the operator expects a set to be bound to. A `None` field skips
/// that check. The verifier checks integrity first and then reports every
/// bound input that differs as a [`StaleArtifactSet`] (RT-ARCH-767).
#[derive(Debug, Clone, Default)]
pub struct ArtifactSetExpectations {
    /// The current materialized view receipt digest.
    pub upstream_receipt_digest: Option<String>,
    /// The current work-order inputs. Compared only for sets whose
    /// `artifact_options` requested work orders, and then exactly: an inner
    /// `None` means the input must be absent.
    pub work_order_inputs: Option<WorkOrderInputs>,
    /// The current price-list bytes digest.
    pub pricing_catalog_digest: Option<String>,
}

/// The current inputs a set that requested work orders must have bound
/// (RT-ARCH-767). `None` means no such input exists now, so the set must not
/// bind one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkOrderInputs {
    /// [`reconcile_plan_digest`] of the current approved plan.
    pub plan_digest: Option<String>,
    /// [`drift_classification_digest`] of the current HEAD-desired change
    /// classification.
    pub drift_classification_digest: Option<String>,
}

/// One bound input that differs from the current input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaleInput {
    pub input: String,
    /// The digest the set bound, or `None` when it bound none.
    pub bound: Option<String>,
    /// The current digest, or `None` when the input is absent now.
    pub expected: Option<String>,
}

impl std::fmt::Display for StaleInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "artifact set input '{}' is stale: bound {} but the current input is {}",
            self.input,
            self.bound.as_deref().unwrap_or("nothing"),
            self.expected.as_deref().unwrap_or("absent")
        )
    }
}

impl std::error::Error for StaleInput {}

/// A set whose files match its manifest but whose bound inputs differ from
/// the current inputs: re-render it. Integrity failures are never reported
/// this way (RT-ARCH-767).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaleArtifactSet {
    pub stale: Vec<StaleInput>,
}

impl std::fmt::Display for StaleArtifactSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "artifact set is stale: its files match the manifest, but {} bound input(s) differ from the current inputs",
            self.stale.len()
        )?;
        for input in &self.stale {
            write!(f, "\n  {input}")?;
        }
        Ok(())
    }
}

impl std::error::Error for StaleArtifactSet {}

/// One verified manifest entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedArtifact {
    pub relative_path: String,
    pub schema_kind: String,
    pub digest: String,
    pub size_bytes: u64,
    pub subject_id: Option<String>,
}

/// Result of a successful [`verify_artifact_set`].
#[derive(Debug, Clone)]
pub struct VerifiedArtifactSet {
    pub manifest_digest: String,
    pub producer_version: String,
    pub entries: Vec<VerifiedArtifact>,
}

fn walk_files(root: &Path, dir: &Path, out: &mut BTreeSet<String>) -> Result<()> {
    for entry in
        std::fs::read_dir(dir).with_context(|| format!("Failed to list {}", dir.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        let file_type = entry.file_type()?;
        let relative = path
            .strip_prefix(root)
            .expect("walked path under root")
            .components()
            .map(|component| component.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        if file_type.is_dir() {
            walk_files(root, &path, out)?;
        } else if file_type.is_file() {
            out.insert(relative);
        } else {
            anyhow::bail!("artifact set contains non-regular entry '{relative}'");
        }
    }
    Ok(())
}

/// Verify a committed artifact set before operational use: strict manifest
/// version and shape, exact bytes and sizes of every entry, completeness (no
/// missing or extra files), duplicate/unsafe paths, input linkage, and the
/// caller's expected input digests.
pub fn verify_artifact_set(
    output: &Path,
    expectations: &ArtifactSetExpectations,
) -> Result<VerifiedArtifactSet> {
    let root = normalized_artifact_output_root(output);
    if std::fs::symlink_metadata(&root).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        anyhow::bail!("artifact set root may not be a symlink");
    }
    let manifest_path = root.join(ARTIFACT_SET_MANIFEST_NAME);
    let manifest_bytes = read_regular(&manifest_path)?.with_context(|| {
        format!(
            "{} has no artifact set manifest; it is not a trusted artifact set",
            root.display()
        )
    })?;
    let manifest = parse_manifest(&manifest_bytes)?;

    let mut on_disk = BTreeSet::new();
    walk_files(&root, &root, &mut on_disk)?;
    on_disk.remove(ARTIFACT_SET_MANIFEST_NAME);
    let named = manifest
        .entries
        .iter()
        .map(|entry| entry.relative_path.clone())
        .collect::<BTreeSet<_>>();
    if let Some(missing) = named.difference(&on_disk).next() {
        anyhow::bail!("artifact set is missing manifest entry '{missing}'");
    }
    if let Some(extra) = on_disk.difference(&named).next() {
        anyhow::bail!("artifact set contains unmanifested file '{extra}'");
    }

    let mut entries = Vec::new();
    for entry in &manifest.entries {
        let path = root.join(&entry.relative_path);
        let (size, digest) = hash_regular(&path)?
            .with_context(|| format!("artifact set is missing '{}'", entry.relative_path))?;
        anyhow::ensure!(
            size == entry.size_bytes,
            "artifact '{}' size {} does not match manifest size {}",
            entry.relative_path,
            size,
            entry.size_bytes
        );
        anyhow::ensure!(
            digest == entry.digest,
            "artifact '{}' bytes do not match manifest digest",
            entry.relative_path
        );
        entries.push(VerifiedArtifact {
            relative_path: entry.relative_path.clone(),
            schema_kind: entry.schema_kind.clone(),
            digest: entry.digest.clone(),
            size_bytes: entry.size_bytes,
            subject_id: entry.subject_id.clone(),
        });
    }

    // RT-ARCH-767: integrity passed; now collect every bound input that
    // differs from the current one.
    let mut stale = Vec::new();
    let mut compare = |name: &str, expected: Option<&String>| {
        let bound = manifest.inputs.get(name).map(|input| &input.digest);
        if bound != expected {
            stale.push(StaleInput {
                input: name.to_owned(),
                bound: bound.cloned(),
                expected: expected.cloned(),
            });
        }
    };
    if let Some(expected) = &expectations.upstream_receipt_digest {
        compare(INPUT_MATERIALIZED_VIEW, Some(expected));
    }
    if let Some(expected) = &expectations.pricing_catalog_digest {
        compare(INPUT_PRICING_CATALOG, Some(expected));
    }
    if let Some(work) = &expectations.work_order_inputs {
        let requested = manifest
            .inputs
            .get(INPUT_ARTIFACT_OPTIONS)
            .and_then(|input| input.value.as_ref())
            .and_then(|value| value.get("work_orders"))
            .and_then(serde_json::Value::as_bool)
            .context("artifact set does not record whether work orders were requested")?;
        if requested {
            compare(INPUT_RECONCILE_PLAN, work.plan_digest.as_ref());
            compare(
                INPUT_DRIFT_CLASSIFICATION,
                work.drift_classification_digest.as_ref(),
            );
        }
    }
    if !stale.is_empty() {
        return Err(anyhow::Error::new(StaleArtifactSet { stale }));
    }

    Ok(VerifiedArtifactSet {
        manifest_digest: crate::exact_sha256_digest(&manifest_bytes),
        producer_version: manifest.producer.version,
        entries,
    })
}
