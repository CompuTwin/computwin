//! Cut-sheet CSV ingestion — parse cable schedules into FabricDef for impact analysis.
//!
//! Exact import requires authored connector geometry and length, preserves opaque
//! `PortDef.path` identities verbatim, and never classifies devices from display names.
//! Imported typed devices/panels are parentless hierarchy roots; the CLI declares
//! global reachability explicitly rather than inferring halls, racks, or isolation.

#[cfg(test)]
use crate::field_mapping::builtin_normalize;
pub use crate::field_mapping::{FieldMapping, CANONICAL_FIELDS};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::path::PathBuf;

use crate::{
    CableMedium, ComputeDef, ConnectionDef, ConnectorDef, FabricDef, GraphHierarchyNodeDef,
    PatchPanelDef, PortDef, PortDirection, SwitchDef,
};
use serde::{Deserialize, Serialize};

use crate::schema::{NodeKind, WiringPattern, WiringPatternName};
use crate::tier_error::{Result, TierError};

// ============================================================================
// Data structures
// ============================================================================

/// One row from the CSV, representing one physical cable segment.
///
/// `R` is the endpoint role: `Option<PortType>` while rows are source
/// observations (absence stays typed absence), and `PortType` only after the
/// role was authored or resolved from an exact authored device class.
#[derive(Debug, Clone)]
pub struct CableRow<R = PortType> {
    pub cable_id: String,
    pub a_end: Endpoint<R>,
    pub b_end: Endpoint<R>,
    pub connector_type: String,
    pub strands: u16,
    pub length_m: Option<f64>,
    pub cable_type: Option<String>,
    pub bundle: Option<String>,
    pub status: Option<CableStatus>,
    /// The row's physical medium: its `medium` cell, or the import-wide
    /// [`CutSheetOptions::medium`] when the cell or column is absent
    /// (RT-ARCH-771). `None` only when neither was authored.
    pub medium: Option<CableMedium>,
    pub row_number: usize,
}

/// One endpoint of a cable.
#[derive(Debug, Clone)]
pub struct Endpoint<R = PortType> {
    pub device: String,
    pub port: String,
    pub port_type: R,
}

/// A source row whose endpoint roles may be jointly absent.
type ObservedRow = CableRow<Option<PortType>>;

/// Port type classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PortType {
    /// Active device port (switch port, NIC)
    Interface,
    /// Front (user-facing) side of a patch panel position
    FrontPort,
    /// Rear (infrastructure) side of a patch panel position
    RearPort,
}

/// Cable status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CableStatus {
    #[default]
    Active,
    Planned,
    Decommissioned,
}

/// A device discovered from the cut-sheet.
#[derive(Debug, Clone)]
struct DiscoveredDevice {
    name: String,
    classification: DeviceClass,
    /// Exact authored physical height from device metadata, when present.
    height_u: Option<u32>,
    /// All ports seen on this device: port_name → set of port_types observed.
    ports: BTreeMap<String, HashSet<PortType>>,
}

/// Device classification.
#[derive(Debug, Clone, PartialEq, Eq)]
enum DeviceClass {
    Switch { tier: String },
    Compute,
    PatchPanel,
    Unknown,
}

/// An end-to-end logical connection traced through zero or more panels.
#[derive(Debug, Clone)]
#[cfg_attr(not(test), allow(dead_code))]
struct TracedLink {
    src_device: String,
    src_port: String,
    dst_device: String,
    dst_port: String,
    segments: Vec<CableSegment>,
    total_length_m: Option<f64>,
}

/// One cable segment within a traced link.
#[derive(Debug, Clone)]
struct CableSegment {
    cable_id: String,
    connector_type: String,
    strands: u16,
    length_m: Option<f64>,
    bundle: Option<String>,
    medium: Option<CableMedium>,
}

fn medium_name(medium: CableMedium) -> &'static str {
    match medium {
        CableMedium::Fiber => "fiber",
        CableMedium::Copper => "copper",
    }
}

/// Options for cut-sheet parsing.
#[derive(Debug, Clone)]
pub struct CutSheetOptions {
    /// Fabric name.
    pub name: String,
    /// Path to optional device metadata JSON (`computwin.cutsheet-devices/v1`).
    pub device_metadata: Option<PathBuf>,
    /// Exact height assigned to every imported switch or compute device.
    /// Leave unset when the cut-sheet is used only for logical reconciliation;
    /// materialization requires an authored positive value.
    pub device_height_u: Option<u32>,
    /// Exact height assigned to every imported patch panel. Materialization
    /// requires an authored positive value when panel rows are present.
    pub panel_height_u: Option<u32>,
    /// Authored lifecycle policy for rows whose status is decommissioned.
    ///
    /// `None` means no policy was authored: a decommissioned row is then an
    /// error naming its row and the `status` column. `Exclude` drops the row
    /// from the fabric and records a [`CutSheetDisposition::DecommissionedRow`].
    pub decommissioned: Option<DecommissionedRowPolicy>,
    /// Authored lifecycle policy for rows whose status is planned (RT-ARCH-813).
    ///
    /// A planned cable is not installed, so reading it as observed wiring is a
    /// decision the author makes: `None` means none was authored and a planned row
    /// is an error naming its row; `Exclude` drops it and records a
    /// [`CutSheetDisposition::PlannedRow`]; `Include` imports it like an active row.
    pub planned: Option<PlannedRowPolicy>,
    /// Exact source header texts the caller explicitly chose not to import.
    ///
    /// Every other header must resolve to a canonical field. Each ignored
    /// column must exist and must not resolve to a canonical field; it is
    /// recorded as a [`CutSheetDisposition::IgnoredColumn`].
    pub ignored_columns: Vec<String>,
    /// Column name mapping from CSV headers to canonical internal fields.
    pub field_mapping: FieldMapping,
    /// Optional intent device rules used as co-constraints for device classification.
    pub device_rules: Vec<DeviceRule>,
    /// Exact medium for rows without their own `medium` cell.
    ///
    /// A `medium` column gives each row its medium (RT-ARCH-771). Without one
    /// (the legacy CSV schema), exact import requires the caller to author
    /// this fact explicitly rather than assuming optical fiber. When both are
    /// present they must agree on every row.
    pub medium: Option<CableMedium>,
}

impl Default for CutSheetOptions {
    fn default() -> Self {
        Self {
            name: "cutsheet".to_string(),
            device_metadata: None,
            device_height_u: None,
            panel_height_u: None,
            decommissioned: None,
            planned: None,
            ignored_columns: Vec::new(),
            field_mapping: FieldMapping::default(),
            device_rules: Vec::new(),
            medium: None,
        }
    }
}

/// Authored lifecycle policy for decommissioned cut-sheet rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecommissionedRowPolicy {
    /// Drop decommissioned rows from the fabric; each one is dispositioned.
    Exclude,
    /// Import decommissioned rows as ordinary cable observations.
    Include,
}

impl DecommissionedRowPolicy {
    /// Stable command-line and serialized spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exclude => "exclude",
            Self::Include => "include",
        }
    }
}

impl std::str::FromStr for DecommissionedRowPolicy {
    type Err = String;

    fn from_str(value: &str) -> std::result::Result<Self, Self::Err> {
        match value {
            "exclude" => Ok(Self::Exclude),
            "include" => Ok(Self::Include),
            other => Err(format!(
                "unknown decommissioned-row policy '{other}' (expected exclude or include)"
            )),
        }
    }
}

/// Authored lifecycle policy for planned cut-sheet rows (RT-ARCH-813).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlannedRowPolicy {
    /// Drop planned rows from the fabric; each one is dispositioned.
    Exclude,
    /// Import planned rows as ordinary cable observations.
    Include,
}

impl PlannedRowPolicy {
    /// Stable command-line and serialized spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exclude => "exclude",
            Self::Include => "include",
        }
    }
}

impl std::str::FromStr for PlannedRowPolicy {
    type Err = String;

    fn from_str(value: &str) -> std::result::Result<Self, Self::Err> {
        match value {
            "exclude" => Ok(Self::Exclude),
            "include" => Ok(Self::Include),
            other => Err(format!(
                "unknown planned-row policy '{other}' (expected exclude or include)"
            )),
        }
    }
}

/// Source-bound record of a cut-sheet row or column that did not become a
/// fabric fact. Row numbers are one-based CSV lines (the header is line 1);
/// column numbers are one-based.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CutSheetDisposition {
    /// A decommissioned row excluded under an authored `Exclude` policy.
    DecommissionedRow { row: usize, cable_id: String },
    /// A planned row excluded under an authored `Exclude` policy.
    PlannedRow { row: usize, cable_id: String },
    /// A row whose every cell is empty.
    BlankRow { row: usize },
    /// A source column the caller explicitly chose not to import.
    IgnoredColumn { column: usize, header: String },
}

/// Versioned format of the persisted cut-sheet disposition document.
pub const CUTSHEET_DISPOSITIONS_FORMAT: &str = "computwin.cutsheet-dispositions/v1";

/// Persisted account of what an import did with every source row and column
/// (`computwin.cutsheet-dispositions/v1`). Built by
/// [`CutSheetResult::disposition_report`] for any importer (`gather`, `diff`,
/// a future bootstrap command).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CutSheetDispositionReport {
    pub format: String,
    /// Authored decommissioned-row policy, if any.
    pub decommissioned_policy: Option<DecommissionedRowPolicy>,
    /// Authored planned-row policy, if any.
    pub planned_policy: Option<PlannedRowPolicy>,
    pub rows_gathered: usize,
    /// Planned rows imported like active rows (policy `include`).
    pub planned_rows: Vec<usize>,
    pub dispositions: Vec<CutSheetDisposition>,
}

impl CutSheetDispositionReport {
    /// One line per disposition kind, for command output.
    pub fn summary_lines(&self) -> Vec<String> {
        let rows_of = |pick: fn(&CutSheetDisposition) -> Option<usize>| -> Vec<usize> {
            self.dispositions.iter().filter_map(pick).collect()
        };
        let decom = rows_of(|d| match d {
            CutSheetDisposition::DecommissionedRow { row, .. } => Some(*row),
            _ => None,
        });
        let planned_excluded = rows_of(|d| match d {
            CutSheetDisposition::PlannedRow { row, .. } => Some(*row),
            _ => None,
        });
        let blank = rows_of(|d| match d {
            CutSheetDisposition::BlankRow { row } => Some(*row),
            _ => None,
        });
        let ignored: Vec<&str> = self
            .dispositions
            .iter()
            .filter_map(|d| match d {
                CutSheetDisposition::IgnoredColumn { header, .. } => Some(header.as_str()),
                _ => None,
            })
            .collect();
        let list = |rows: &[usize]| {
            let text: Vec<String> = rows.iter().map(usize::to_string).collect();
            if text.is_empty() {
                String::new()
            } else {
                format!(" (rows {})", text.join(", "))
            }
        };
        vec![
            format!("rows gathered: {}", self.rows_gathered),
            format!(
                "planned rows imported as cables: {}{}",
                self.planned_rows.len(),
                list(&self.planned_rows)
            ),
            format!(
                "planned rows excluded: {}{}",
                planned_excluded.len(),
                list(&planned_excluded)
            ),
            format!(
                "decommissioned rows excluded: {}{}",
                decom.len(),
                list(&decom)
            ),
            format!("blank rows skipped: {}{}", blank.len(), list(&blank)),
            format!(
                "ignored columns: {}{}",
                ignored.len(),
                if ignored.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", ignored.join(", "))
                }
            ),
        ]
    }
}

impl CutSheetResult {
    /// The disposition record of this import under the given options.
    pub fn disposition_report(&self, options: &CutSheetOptions) -> CutSheetDispositionReport {
        CutSheetDispositionReport {
            format: CUTSHEET_DISPOSITIONS_FORMAT.to_string(),
            decommissioned_policy: options.decommissioned,
            planned_policy: options.planned,
            rows_gathered: self.rows_gathered,
            planned_rows: self.planned_rows.clone(),
            dispositions: self.dispositions.clone(),
        }
    }
}

/// Result of cut-sheet parsing.
pub struct CutSheetResult {
    /// The fabric definition ready for graph building or materialization.
    pub fabric: FabricDef,
    /// Maps each cable segment ID to the logical link cable_names it participates in.
    pub segment_to_logical: BTreeMap<String, Vec<String>>,
    /// Non-fatal warnings encountered during parsing.
    pub warnings: Vec<String>,
    /// Source-to-model panel-face bindings used by a contract-backed import
    /// (`computwin.cutsheet-panels/v1`); empty without a panel contract.
    pub panel_bindings: Vec<crate::cutsheet_panels::CutSheetPanelBinding>,
    /// Every source row or column that did not become a fabric fact, in
    /// source order.
    pub dispositions: Vec<CutSheetDisposition>,
    /// Cable rows that became fabric facts (decommissioned rows included only
    /// under the `Include` policy).
    pub rows_gathered: usize,
    /// One-based source rows with status `planned` that were imported like any
    /// other cable row (policy `include`).
    pub planned_rows: Vec<usize>,
    /// Authored switch-tier ordering from `computwin.cutsheet-devices/v1`
    /// metadata (RT-ARCH-363): position is the tier ordinal; names bind
    /// `SwitchDef::tier` by exact equality. `None` without such metadata.
    pub switch_tier_order: Option<Vec<String>>,
}

/// Explicit policy for brownfield cut-sheets that need hypotheses before they
/// can satisfy the exact import contract.
#[derive(Debug, Clone)]
pub struct CutSheetInferenceOptions {
    /// Exact-import policy applied after hypotheses are made explicit.
    pub exact: CutSheetOptions,
    /// Explicit connector type to hypothesize when the source omits it.
    pub default_connector_type: Option<String>,
    /// Explicit length to hypothesize when the source omits it.
    pub default_length_m: Option<f64>,
    /// Explicit document-wide medium hypothesis when exact options omit it.
    pub default_medium: Option<CableMedium>,
}

impl Default for CutSheetInferenceOptions {
    fn default() -> Self {
        Self {
            exact: CutSheetOptions::default(),
            default_connector_type: Some("Mpo12".into()),
            default_length_m: Some(3.0),
            default_medium: Some(CableMedium::Fiber),
        }
    }
}

/// One explicitly surfaced brownfield hypothesis.
#[derive(Debug, Clone, Serialize)]
pub struct CutSheetHypothesis {
    /// One-based CSV row, or `None` for a document-level hypothesis.
    pub row: Option<usize>,
    /// Cable or device identity whose evidence was incomplete.
    pub subject: String,
    /// Canonical field resolved by the hypothesis.
    pub field: String,
    /// Value supplied to the exact importer.
    pub value: String,
    /// Confidence from zero to one.
    pub confidence: f64,
    /// Human-readable provenance and rationale.
    pub reason: String,
}

/// Inference never masquerades as exact parsing: callers receive both the
/// resolved exact result and every hypothesis used to construct it.
pub struct CutSheetInferenceResult {
    /// Fabric produced by replaying the normalized document through exact import.
    pub resolved: CutSheetResult,
    /// Complete ordered list of hypotheses used by normalization.
    pub hypotheses: Vec<CutSheetHypothesis>,
}

// ============================================================================
// Public API
// ============================================================================

/// Parse a cut-sheet CSV and produce a FabricDef.
pub fn parse_cutsheet(reader: impl Read, options: &CutSheetOptions) -> Result<CutSheetResult> {
    parse_cutsheet_with_panel_contract(reader, options, None)
}

/// The device identities a cut-sheet CSV names, in name order, read as [`parse_cutsheet`] reads
/// its rows (`options` gives the field mapping) and before any device rule applies. A caller
/// that classifies the observed devices of a large design builds its exact rules from these,
/// never from every device of the design (RT-ARCH-1036).
pub fn cutsheet_device_names(reader: impl Read, options: &CutSheetOptions) -> Result<Vec<String>> {
    let (rows, _) = parse_csv(reader, options)?;
    Ok(discover_devices(&rows).into_keys().collect())
}

/// Parse a cut-sheet CSV, refining every panel endpoint through an exact
/// `computwin.cutsheet-panels/v1` contract when one is supplied (RT-ARCH-115).
/// With a contract, panel endpoints become typed `ConnectorId::PanelFace`
/// connectors and panels carry authored capacities, profiles and wiring; any
/// missing or contradictory panel fact fails before a fabric is returned.
pub fn parse_cutsheet_with_panel_contract(
    reader: impl Read,
    options: &CutSheetOptions,
    panel_contract: Option<&crate::cutsheet_panels::CutSheetPanelContract>,
) -> Result<CutSheetResult> {
    parse_cutsheet_with_device_lookup(reader, options, panel_contract, None)
}

/// Exact design rules for the device names found in included rows of a cut sheet.
pub type CutSheetDeviceLookup<'a> = dyn Fn(&[String]) -> Vec<DeviceRule> + 'a;

/// Resolve observed devices only after applying row policies, using the same parsed rows
/// for classification, disposition reporting and link construction.
pub fn parse_cutsheet_with_device_lookup(
    reader: impl Read,
    options: &CutSheetOptions,
    panel_contract: Option<&crate::cutsheet_panels::CutSheetPanelContract>,
    lookup: Option<&CutSheetDeviceLookup<'_>>,
) -> Result<CutSheetResult> {
    for (field, value) in [
        ("device_height_u", options.device_height_u),
        ("panel_height_u", options.panel_height_u),
    ] {
        if value == Some(0) {
            return Err(TierError::CutSheet(format!(
                "CutSheetOptions.{field} must be positive when authored"
            )));
        }
    }
    let mut warnings = Vec::new();

    // Phase 1: Parse CSV rows
    let (observed_rows, dispositions) = parse_csv(reader, options)?;
    if observed_rows.is_empty() {
        return Err(TierError::CutSheet("no cable rows found in CSV".into()));
    }

    // Phase 2: Discover and classify devices
    let mut devices = discover_devices(&observed_rows);
    let mut rules = std::borrow::Cow::Borrowed(options.device_rules.as_slice());
    if let Some(lookup) = lookup {
        let names = devices.keys().cloned().collect::<Vec<_>>();
        rules.to_mut().extend(lookup(&names));
    }
    if !rules.is_empty() {
        apply_device_rules(&mut devices, &rules)?;
    }
    let switch_tier_order = match options.device_metadata {
        Some(ref meta_path) => apply_device_metadata(&mut devices, meta_path)?,
        None => None,
    };
    classify_explicit_panel_devices(&mut devices)?;
    validate_authored_device_height_consistency(&devices, options)?;
    validate_exact_device_classification(&devices)?;
    let rows = resolve_exact_endpoint_roles(observed_rows, &mut devices)?;
    let rows_gathered = rows.len();
    let planned_rows: Vec<usize> = rows
        .iter()
        .filter(|row| row.status == Some(CableStatus::Planned))
        .map(|row| row.row_number)
        .collect();

    // Phase 3: Validate
    validate_cutsheet(&rows)?;

    // Phase 4: Trace through panels
    let traced_links = trace_links(&rows, &mut warnings)?;

    // Phase 4b: Bind authored panel facts, if supplied.
    let bound_panels = panel_contract
        .map(|contract| {
            let panel_devices = devices
                .values()
                .filter(|device| device.classification == DeviceClass::PatchPanel)
                .map(|device| device.name.as_str())
                .collect();
            crate::cutsheet_panels::BoundPanelContract::bind(contract, &panel_devices, &rows)
        })
        .transpose()?;

    // Phase 5: Construct FabricDef
    let fabric = emit_fabric_def(
        &devices,
        &traced_links,
        &rows,
        options,
        bound_panels.as_ref(),
    )?;

    // Phase 6: Build segment index
    let segment_to_logical = build_segment_index(&traced_links);

    Ok(CutSheetResult {
        fabric,
        segment_to_logical,
        warnings,
        panel_bindings: bound_panels
            .map(crate::cutsheet_panels::BoundPanelContract::into_bindings)
            .unwrap_or_default(),
        dispositions,
        rows_gathered,
        planned_rows,
        switch_tier_order,
    })
}

/// Infer missing brownfield facts, record their provenance, then pass the
/// normalized document through the exact importer.
pub fn infer_cutsheet(
    reader: impl Read,
    options: &CutSheetInferenceOptions,
) -> Result<CutSheetInferenceResult> {
    let (csv, mut hypotheses, inferred_rules, column_dispositions, rows_without_medium) =
        infer_exact_csv(reader, options)?;
    let mut exact = options.exact.clone();
    // The normalized document carries only canonical columns; the ignored
    // source columns were dispositioned against the source header above.
    exact.ignored_columns.clear();
    // RT-ARCH-771: rows with their own medium cell need no hypothesis.
    if exact.medium.is_none() && rows_without_medium {
        let medium = options.default_medium.ok_or_else(|| {
            TierError::CutSheet(
                "cut-sheet medium is unresolved and inference has no explicit default_medium"
                    .into(),
            )
        })?;
        exact.medium = Some(medium);
        hypotheses.push(CutSheetHypothesis {
            row: None,
            subject: exact.name.clone(),
            field: "medium".into(),
            value: medium_name(medium).into(),
            confidence: 0.25,
            reason: "explicit document-wide cut-sheet inference default".into(),
        });
    }
    if exact.device_rules.is_empty() && exact.device_metadata.is_none() {
        exact.device_rules = inferred_rules;
    }
    let mut resolved = parse_cutsheet(std::io::Cursor::new(csv), &exact)?;
    resolved.dispositions.splice(0..0, column_dispositions);
    hypotheses.sort_by(|left, right| {
        (left.row, left.subject.as_str(), left.field.as_str()).cmp(&(
            right.row,
            right.subject.as_str(),
            right.field.as_str(),
        ))
    });
    Ok(CutSheetInferenceResult {
        resolved,
        hypotheses,
    })
}

// ============================================================================
// Phase 1: CSV Parsing
// ============================================================================

/// Normalize a CSV header name to a canonical form (built-in rules only).
/// For user-configurable mapping, use [`FieldMapping::resolve`].
#[cfg(test)]
fn normalize_header(header: &str) -> &'static str {
    let h = header.trim().to_lowercase().replace(['-', ' '], "_");
    builtin_normalize(&h)
}

// Manufacturing projections depend on their complete native-model companion.
// Check raw headers before user remapping in both exact and inferred readers.
fn reject_manufacturing_projection(headers: &csv::StringRecord) -> Result<()> {
    if headers.iter().any(|header| {
        matches!(
            header
                .trim()
                .to_ascii_lowercase()
                .replace(['-', ' '], "_")
                .as_str(),
            "computwin_manufacturing_companion"
        )
    }) {
        return Err(TierError::CutSheet(
            "manufacturing CSV requires its complete native-model bundle; use import-manufacturing (field mapping cannot supply manufactured part authority)".into(),
        ));
    }
    Ok(())
}

/// Columns of the exported cable schedule (`computwin.cable-schedule.projection.v1`)
/// that are not cut-sheet fields: the end labels, rack locations and vendor faceplate labels. When a
/// sheet ends with exactly these eight headers right after a `medium` column,
/// and every other header resolves to a canonical field, it is the tool's own
/// schedule; the eight columns are recorded as ignored without being listed
/// (RT-ARCH-771). Other sheets must still ignore them explicitly.
pub const CABLE_SCHEDULE_PROJECTION_ONLY_COLUMNS: [&str; 8] = [
    "a_label",
    "b_label",
    "a_rack",
    "a_u",
    "b_rack",
    "b_u",
    "a_faceplate",
    "b_faceplate",
];

/// Whether `raw_headers` (resolved to `headers`) has the exported schedule
/// projection's shape; see [`CABLE_SCHEDULE_PROJECTION_ONLY_COLUMNS`].
fn schedule_projection_columns(
    raw_headers: &csv::StringRecord,
    headers: &[&'static str],
) -> Option<std::ops::Range<usize>> {
    let tail = CABLE_SCHEDULE_PROJECTION_ONLY_COLUMNS.len();
    let start = headers.len().checked_sub(tail)?;
    let matches = raw_headers
        .iter()
        .skip(start)
        .map(str::trim)
        .eq(CABLE_SCHEDULE_PROJECTION_ONLY_COLUMNS);
    (matches
        && start > 0
        && headers[start - 1] == "medium"
        && headers[..start].iter().all(|header| *header != "unknown"))
    .then_some(start..headers.len())
}

/// The header of `cable_assembly_schedule.csv`: one row per assembly
/// terminal. It is not a cut sheet (a common terminal names only its first
/// lane port), so cut-sheet import refuses it and points to
/// `cable_schedule.csv`, which lists every mated leg port to port.
pub const CABLE_ASSEMBLY_SCHEDULE_COLUMNS: [&str; 11] = [
    "assembly_id",
    "part_number",
    "length_m",
    "terminal",
    "role",
    "connector_type",
    "positions",
    "termination",
    "device",
    "port",
    "strands_to_common",
];

/// The refusal of a cut sheet that names one connector for a cable (RT-ARCH-974).
pub const CUT_SHEET_ONE_CONNECTOR: &str = "the cut sheet names one connector for a cable: name the connector of each end in `connector_a` and `connector_b`";

/// The one connector of a row whose two ends state `a` and `b`: the cut-sheet importer builds
/// links, patch panels and connections with one connector per cable segment, so a row whose ends
/// differ is refused by name rather than losing one of them (RT-ARCH-974).
fn row_connector(row: usize, a: String, b: String) -> Result<String> {
    if a != b {
        return Err(TierError::CutSheet(format!(
            "row {row}: connector_a '{a}' differs from connector_b '{b}'; the cut-sheet importer builds one connector per cable segment, so a cable with two different ends is not imported"
        )));
    }
    Ok(a)
}

/// Resolve every raw header to a canonical field, failing on any header that
/// is neither mapped nor explicitly ignored. Returns the canonical name per
/// column (`"unknown"` only for authored ignores) and the ignored-column
/// dispositions in source order.
fn classify_headers(
    raw_headers: &csv::StringRecord,
    options: &CutSheetOptions,
) -> Result<(Vec<&'static str>, Vec<CutSheetDisposition>)> {
    if raw_headers
        .iter()
        .map(str::trim)
        .eq(CABLE_ASSEMBLY_SCHEDULE_COLUMNS)
    {
        return Err(TierError::CutSheet(
            "this is a cable_assembly_schedule.csv (one row per assembly terminal), not a cut \
             sheet; gather cable_schedule.csv from the same artifact set, which lists every \
             mated assembly leg port to port"
                .into(),
        ));
    }
    let headers: Vec<&'static str> = raw_headers
        .iter()
        .map(|header| options.field_mapping.resolve(header))
        .collect();
    // RT-ARCH-974: a cut sheet states the connector of each end of a cable; the single column is
    // never read.
    if headers.contains(&"connector_type") {
        return Err(TierError::CutSheet(CUT_SHEET_ONE_CONNECTOR.into()));
    }
    let mut ignored: BTreeMap<&str, bool> = BTreeMap::new();
    for header in &options.ignored_columns {
        if ignored.insert(header.as_str(), false).is_some() {
            return Err(TierError::CutSheet(format!(
                "ignored column '{header}' is listed more than once"
            )));
        }
    }
    let mut dispositions = Vec::new();
    let mut canonical_columns = HashMap::new();
    let projection = schedule_projection_columns(raw_headers, &headers);
    for (column, (raw, header)) in raw_headers.iter().zip(headers.iter().copied()).enumerate() {
        let raw = raw.trim();
        if projection
            .as_ref()
            .is_some_and(|range| range.contains(&column))
        {
            // The schedule's own projection-only column; an explicit ignore
            // of it is redundant, not an error.
            if let Some(seen) = ignored.get_mut(raw) {
                *seen = true;
            }
            dispositions.push(CutSheetDisposition::IgnoredColumn {
                column: column + 1,
                header: raw.to_string(),
            });
            continue;
        }
        if header == "unknown" {
            match ignored.get_mut(raw) {
                Some(seen) if !*seen => {
                    *seen = true;
                    dispositions.push(CutSheetDisposition::IgnoredColumn {
                        column: column + 1,
                        header: raw.to_string(),
                    });
                }
                Some(_) => {
                    return Err(TierError::CutSheet(format!(
                        "ignored column '{raw}' matches more than one CSV header (column {})",
                        column + 1
                    )))
                }
                None => {
                    return Err(TierError::CutSheet(format!(
                        "CSV column {} header '{raw}' does not map to a canonical field; map it (--map / --field-map-file) or ignore it explicitly (--ignore-column)",
                        column + 1
                    )))
                }
            }
            continue;
        }
        if ignored.contains_key(raw) {
            return Err(TierError::CutSheet(format!(
                "ignored column '{raw}' (CSV column {}) maps to canonical field '{header}' and cannot be ignored",
                column + 1
            )));
        }
        if let Some(previous) = canonical_columns.insert(header, column) {
            return Err(TierError::CutSheet(format!(
                "duplicate canonical column '{header}' at CSV columns {} and {}",
                previous + 1,
                column + 1
            )));
        }
    }
    if let Some((header, _)) = ignored.iter().find(|(_, seen)| !**seen) {
        return Err(TierError::CutSheet(format!(
            "ignored column '{header}' is not a header of this cut-sheet"
        )));
    }
    Ok((headers, dispositions))
}

fn record_is_blank(record: &csv::StringRecord) -> bool {
    record.iter().all(|cell| cell.trim().is_empty())
}

/// Returns the normalized CSV, the hypotheses, inferred device rules, the
/// column dispositions, and whether any row lacks its own medium cell.
#[allow(clippy::type_complexity)]
fn infer_exact_csv(
    mut reader: impl Read,
    options: &CutSheetInferenceOptions,
) -> Result<(
    Vec<u8>,
    Vec<CutSheetHypothesis>,
    Vec<DeviceRule>,
    Vec<CutSheetDisposition>,
    bool,
)> {
    let mut input = Vec::new();
    reader.read_to_end(&mut input).map_err(|error| {
        TierError::CutSheet(format!("failed to read cut-sheet for inference: {error}"))
    })?;
    let mut csv_reader = csv::ReaderBuilder::new()
        .flexible(true)
        .trim(csv::Trim::All)
        .from_reader(input.as_slice());
    let raw_headers = csv_reader
        .headers()
        .map_err(|error| TierError::CutSheet(format!("failed to read CSV headers: {error}")))?;
    reject_manufacturing_projection(raw_headers)?;
    let (headers, column_dispositions) = classify_headers(raw_headers, &options.exact)?;
    let col = |name: &str| headers.iter().position(|header| *header == name);
    let required = |name: &str| {
        col(name).ok_or_else(|| TierError::CutSheet(format!("missing '{name}' column")))
    };
    let cable_id_col = required("cable_id")?;
    let a_device_col = required("a_device")?;
    let a_port_col = required("a_port")?;
    let b_device_col = required("b_device")?;
    let b_port_col = required("b_port")?;
    let a_type_col = col("a_type");
    let b_type_col = col("b_type");
    let connector_a_col = col("connector_a");
    let connector_b_col = col("connector_b");
    let strands_col = col("strands");
    let length_col = col("length_m");
    let cable_type_col = col("cable_type");
    let bundle_col = col("bundle");
    let status_col = col("status");
    let medium_col = col("medium");
    let mut rows_without_medium = false;

    // Exact PortDef identities are global opaque keys. Legacy schedules
    // commonly reuse local labels such as `p1` on many devices, so the
    // explicitly named inference workflow must surface and resolve that
    // ambiguity before handing the document to exact import.
    let mut owners_by_port: BTreeMap<String, HashSet<String>> = BTreeMap::new();
    let mut ownership_reader = csv::ReaderBuilder::new()
        .flexible(true)
        .trim(csv::Trim::All)
        .from_reader(input.as_slice());
    for (row_index, record) in ownership_reader.records().enumerate() {
        let row = row_index + 2;
        let record =
            record.map_err(|error| TierError::CutSheet(format!("CSV row {row}: {error}")))?;
        if record.get(cable_id_col).unwrap_or("").trim().is_empty() {
            continue;
        }
        for (device_col, port_col) in [(a_device_col, a_port_col), (b_device_col, b_port_col)] {
            let device = record.get(device_col).unwrap_or("").trim();
            let port = record.get(port_col).unwrap_or("").trim();
            if !device.is_empty() && !port.is_empty() {
                owners_by_port
                    .entry(port.to_string())
                    .or_default()
                    .insert(device.to_string());
            }
        }
    }
    let all_raw_ports = owners_by_port.keys().cloned().collect::<HashSet<_>>();
    let mut disambiguated_ports = BTreeMap::new();
    let mut reserved = HashSet::new();
    for (port, owners) in &owners_by_port {
        if owners.len() < 2 {
            continue;
        }
        for device in owners {
            let mut candidate = format!(
                "inferred-port:{}:{}:{}:{}",
                device.len(),
                device,
                port.len(),
                port
            );
            while all_raw_ports.contains(&candidate) || reserved.contains(&candidate) {
                candidate.insert(0, '_');
            }
            reserved.insert(candidate.clone());
            disambiguated_ports.insert((device.clone(), port.clone()), candidate);
        }
    }

    let mut writer = csv::Writer::from_writer(Vec::new());
    writer
        .write_record([
            "cable_id",
            "a_device",
            "a_port",
            "a_type",
            "b_device",
            "b_port",
            "b_type",
            "connector_a",
            "connector_b",
            "strands",
            "length_m",
            "cable_type",
            "bundle",
            "status",
            "medium",
        ])
        .map_err(|error| {
            TierError::CutSheet(format!("failed to encode inferred CSV header: {error}"))
        })?;
    let mut hypotheses = Vec::new();
    let mut device_roles: BTreeMap<String, HashSet<PortType>> = BTreeMap::new();
    const NORMALIZED_COLUMNS: usize = 14;
    for (row_index, record) in csv_reader.records().enumerate() {
        let row = row_index + 2;
        let record =
            record.map_err(|error| TierError::CutSheet(format!("CSV row {row}: {error}")))?;
        let get = |index: usize| record.get(index).unwrap_or("").trim().to_string();
        let get_opt = |index: Option<usize>| {
            index
                .map(|index| get(index))
                .filter(|value| !value.is_empty())
        };
        let cable_id = get(cable_id_col);
        if cable_id.is_empty() {
            if record_is_blank(&record) {
                // Keep one normalized record per source record so exact
                // import dispositions and diagnostics cite source rows.
                writer
                    .write_record([""; NORMALIZED_COLUMNS])
                    .map_err(|error| {
                        TierError::CutSheet(format!(
                            "failed to encode blank inferred CSV row {row}: {error}"
                        ))
                    })?;
                continue;
            }
            return Err(TierError::CutSheet(format!(
                "row {row}: cable_id must be authored for a nonblank row"
            )));
        }
        let a_device = get(a_device_col);
        let mut a_port = get(a_port_col);
        let b_device = get(b_device_col);
        let mut b_port = get(b_port_col);
        for (field, device, port) in [
            ("a_port", a_device.as_str(), &mut a_port),
            ("b_port", b_device.as_str(), &mut b_port),
        ] {
            if let Some(identity) = disambiguated_ports.get(&(device.to_string(), port.to_string()))
            {
                hypotheses.push(CutSheetHypothesis {
                    row: Some(row),
                    subject: cable_id.clone(),
                    field: field.into(),
                    value: identity.clone(),
                    confidence: 1.0,
                    reason: format!(
                        "local port label '{}' is observed under multiple exact device owners",
                        port
                    ),
                });
                *port = identity.clone();
            }
        }
        let infer_role = |raw: Option<String>, field: &str, hypotheses: &mut Vec<_>| {
            if let Some(raw) = raw {
                parse_port_type(&raw, row, field).map(|role| (raw, role))
            } else {
                hypotheses.push(CutSheetHypothesis {
                    row: Some(row),
                    subject: cable_id.clone(),
                    field: field.into(),
                    value: "interface".into(),
                    confidence: 0.5,
                    reason: "missing port role in explicitly requested inference workflow".into(),
                });
                Ok(("interface".into(), PortType::Interface))
            }
        };
        let (a_type, a_role) = infer_role(get_opt(a_type_col), "a_type", &mut hypotheses)?;
        let (b_type, b_role) = infer_role(get_opt(b_type_col), "b_type", &mut hypotheses)?;
        device_roles
            .entry(a_device.clone())
            .or_default()
            .insert(a_role);
        device_roles
            .entry(b_device.clone())
            .or_default()
            .insert(b_role);

        let connector_type = match (get_opt(connector_a_col), get_opt(connector_b_col)) {
            (Some(a), Some(b)) => row_connector(row, a, b)?,
            (Some(_), None) | (None, Some(_)) => {
                return Err(TierError::CutSheet(format!(
                    "row {row}: connector_a and connector_b must both be authored or both be left for the inference default"
                )))
            }
            (None, None) => {
                let value = options.default_connector_type.clone().ok_or_else(|| {
                    TierError::CutSheet(format!(
                        "row {row}: connector_type is unresolved and inference has no explicit default"
                    ))
                })?;
                hypotheses.push(CutSheetHypothesis {
                    row: Some(row),
                    subject: cable_id.clone(),
                    field: "connector_a, connector_b".into(),
                    value: value.clone(),
                    confidence: 0.5,
                    reason: "explicit cut-sheet inference default".into(),
                });
                value
            }
        };
        let strands = match get_opt(strands_col) {
            Some(value) => value,
            None => {
                let spec = crate::breakout::default_connector_catalog()
                    .get(&connector_type)
                    .cloned()
                    .ok_or_else(|| {
                        TierError::CutSheet(format!(
                            "row {row}: cannot infer strands for unknown connector_type '{connector_type}'"
                        ))
                    })?;
                let value = spec.position_count.to_string();
                hypotheses.push(CutSheetHypothesis {
                    row: Some(row),
                    subject: cable_id.clone(),
                    field: "strands".into(),
                    value: value.clone(),
                    confidence: 1.0,
                    reason: format!(
                        "derived from explicit connector_type '{connector_type}' in the standard catalog"
                    ),
                });
                value
            }
        };
        let length_m = match get_opt(length_col) {
            Some(value) => value,
            None => {
                let value = options.default_length_m.ok_or_else(|| {
                    TierError::CutSheet(format!(
                        "row {row}: length_m is unresolved and inference has no explicit default"
                    ))
                })?;
                if !value.is_finite() || value <= 0.0 {
                    return Err(TierError::CutSheet(
                        "cut-sheet inference default_length_m must be positive and finite".into(),
                    ));
                }
                hypotheses.push(CutSheetHypothesis {
                    row: Some(row),
                    subject: cable_id.clone(),
                    field: "length_m".into(),
                    value: value.to_string(),
                    confidence: 0.25,
                    reason: "explicit cut-sheet inference default".into(),
                });
                value.to_string()
            }
        };
        let medium = get_opt(medium_col).unwrap_or_default();
        rows_without_medium |= medium.is_empty();
        let status = match get_opt(status_col) {
            Some(value) => value,
            None => {
                hypotheses.push(CutSheetHypothesis {
                    row: Some(row),
                    subject: cable_id.clone(),
                    field: "status".into(),
                    value: "active".into(),
                    confidence: 0.5,
                    reason: "missing status in explicitly requested inference workflow".into(),
                });
                "active".into()
            }
        };
        writer
            .write_record([
                cable_id,
                a_device,
                a_port,
                a_type,
                b_device,
                b_port,
                b_type,
                connector_type.clone(),
                connector_type,
                strands,
                length_m,
                get_opt(cable_type_col).unwrap_or_default(),
                get_opt(bundle_col).unwrap_or_default(),
                status,
                medium,
            ])
            .map_err(|error| {
                TierError::CutSheet(format!("failed to encode inferred CSV row {row}: {error}"))
            })?;
    }
    writer.flush()?;
    let csv = writer
        .into_inner()
        .map_err(|error| TierError::CutSheet(format!("inferred CSV encoding failed: {error}")))?;

    let mut rules = Vec::new();
    if options.exact.device_rules.is_empty() && options.exact.device_metadata.is_none() {
        for (device, roles) in device_roles {
            if roles
                .iter()
                .any(|role| matches!(role, PortType::FrontPort | PortType::RearPort))
            {
                continue;
            }
            let classification = match classify_by_name(&device) {
                DeviceClass::Switch { tier } => DeviceClass::Switch { tier },
                DeviceClass::Compute => DeviceClass::Compute,
                DeviceClass::Unknown if roles == HashSet::from([PortType::Interface]) => {
                    DeviceClass::Switch {
                        tier: "spine".into(),
                    }
                }
                other => {
                    return Err(TierError::CutSheet(format!(
                        "device '{device}' remains unresolved after inference: {other:?}"
                    )))
                }
            };
            let role = match classification {
                DeviceClass::Compute => DeviceRuleRole::Compute,
                DeviceClass::Switch { tier } => DeviceRuleRole::Switch { tier },
                _ => unreachable!(),
            };
            let value = match &role {
                DeviceRuleRole::Compute => "compute".to_string(),
                DeviceRuleRole::Switch { tier } => tier.clone(),
            };
            hypotheses.push(CutSheetHypothesis {
                row: None,
                subject: device.clone(),
                field: "device_class".into(),
                value,
                confidence: 0.5,
                reason:
                    "display-name/port-shape hypothesis in explicitly requested inference workflow"
                        .into(),
            });
            rules.push(DeviceRule {
                pattern: device,
                role,
                rack: "inferred-rack".into(),
                row: "inferred-row".into(),
            });
        }
    }
    Ok((
        csv,
        hypotheses,
        rules,
        column_dispositions,
        rows_without_medium,
    ))
}

fn parse_port_type(s: &str, row: usize, field: &str) -> Result<PortType> {
    match s.trim().to_lowercase().as_str() {
        "interface" => Ok(PortType::Interface),
        "front_port" | "front" | "frontport" => Ok(PortType::FrontPort),
        "rear_port" | "rear" | "rearport" | "back" | "back_port" => Ok(PortType::RearPort),
        value => Err(TierError::CutSheet(format!(
            "row {row}: {field} has unknown port role '{value}'"
        ))),
    }
}

fn parse_medium(s: &str, row: usize) -> Result<CableMedium> {
    match s.to_ascii_lowercase().as_str() {
        "fiber" => Ok(CableMedium::Fiber),
        "copper" => Ok(CableMedium::Copper),
        _ => Err(TierError::CutSheet(format!(
            "row {row}: medium '{s}' is not fiber or copper"
        ))),
    }
}

impl CableStatus {
    /// The status a `status` cell spells (any case, surrounding whitespace ignored), or `None`
    /// for a spelling the cut-sheet reader does not know.
    pub fn from_cell(cell: &str) -> Option<Self> {
        match cell.trim().to_lowercase().as_str() {
            "active" | "installed" => Some(Self::Active),
            "planned" | "pending" => Some(Self::Planned),
            "decommissioned" | "decom" | "removed" | "inactive" => Some(Self::Decommissioned),
            _ => None,
        }
    }
}

fn parse_status(s: &str, row: usize) -> Result<CableStatus> {
    CableStatus::from_cell(s).ok_or_else(|| {
        TierError::CutSheet(format!(
            "row {row}: status has unknown value '{}'. Use active, installed, planned or decommissioned",
            s.trim().to_lowercase()
        ))
    })
}

/// Shared provenance when survey data does not establish cable stock length.
pub const SURVEY_LENGTH_UNKNOWN: &str = "length_m not supplied in the cut sheet";

/// Parse a `length_m` CSV cell.
///
/// An empty (or whitespace-only) cell means "not specified" and yields
/// `Ok(None)`. A survey retains that absence as unknown. Explicit inference
/// can fill it before calling this parser.
/// A *present but unparseable* value (a European `10,5` decimal, a value
/// with a unit like `15 m`, a stray footage column, ...) used to be
/// silently mapped to `None` via `.ok()`, which then took the same
/// default-length path as a genuinely blank cell — corrupting every
/// downstream purchase-length calculation for the whole import without
/// any indication anything was wrong. That is now a hard error naming the
/// row and the offending value. Lengths that parse fine but are negative
/// are physically meaningless and are likewise rejected (previously only
/// exactly `0.0` was flagged, and only as a warning).
fn parse_length_cell(raw: &str, row: usize) -> Result<Option<f64>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let value: f64 = trimmed.parse().map_err(|_| {
        TierError::CutSheet(format!(
            "row {}: cannot parse length '{}' — use dot-decimal metres",
            row, trimmed
        ))
    })?;
    if !value.is_finite() || value <= 0.0 {
        return Err(TierError::CutSheet(format!(
            "row {}: length '{}' must be positive and finite",
            row, trimmed
        )));
    }
    Ok(Some(value))
}

fn parse_csv(
    reader: impl Read,
    options: &CutSheetOptions,
) -> Result<(Vec<ObservedRow>, Vec<CutSheetDisposition>)> {
    let mut csv_reader = csv::ReaderBuilder::new()
        .flexible(true)
        .trim(csv::Trim::All)
        .from_reader(reader);

    // Read and normalize headers (user field mapping takes priority over built-in rules)
    let raw_headers = csv_reader
        .headers()
        .map_err(|e| TierError::CutSheet(format!("failed to read CSV headers: {}", e)))?;
    reject_manufacturing_projection(raw_headers)?;
    let (headers, mut dispositions) = classify_headers(raw_headers, options)?;

    // Find column indices
    let col = |name: &str| -> Option<usize> { headers.iter().position(|h| *h == name) };

    let cable_id_col =
        col("cable_id").ok_or_else(|| TierError::CutSheet("missing 'cable_id' column".into()))?;
    let a_device_col =
        col("a_device").ok_or_else(|| TierError::CutSheet("missing 'a_device' column".into()))?;
    let a_port_col =
        col("a_port").ok_or_else(|| TierError::CutSheet("missing 'a_port' column".into()))?;
    let b_device_col =
        col("b_device").ok_or_else(|| TierError::CutSheet("missing 'b_device' column".into()))?;
    let b_port_col =
        col("b_port").ok_or_else(|| TierError::CutSheet("missing 'b_port' column".into()))?;

    let a_type_col = col("a_type");
    let b_type_col = col("b_type");
    let connector_a_col = col("connector_a")
        .ok_or_else(|| TierError::CutSheet("missing 'connector_a' column".into()))?;
    let connector_b_col = col("connector_b")
        .ok_or_else(|| TierError::CutSheet("missing 'connector_b' column".into()))?;
    let strands_col =
        col("strands").ok_or_else(|| TierError::CutSheet("missing 'strands' column".into()))?;
    let length_col = col("length_m");
    let cable_type_col = col("cable_type");
    let bundle_col = col("bundle");
    let status_col = col("status");
    let medium_col = col("medium");

    let mut rows = Vec::new();

    for (row_idx, result) in csv_reader.records().enumerate() {
        let record =
            result.map_err(|e| TierError::CutSheet(format!("CSV row {}: {}", row_idx + 2, e)))?;

        let get = |col: usize| -> String { record.get(col).unwrap_or("").trim().to_string() };
        let get_opt = |col: Option<usize>| -> Option<String> {
            col.and_then(|c| {
                let v = record.get(c).unwrap_or("").trim().to_string();
                if v.is_empty() {
                    None
                } else {
                    Some(v)
                }
            })
        };

        let cable_id = get(cable_id_col);
        if cable_id.is_empty() {
            if record_is_blank(&record) {
                dispositions.push(CutSheetDisposition::BlankRow { row: row_idx + 2 });
                continue;
            }
            return Err(TierError::CutSheet(format!(
                "row {}: cable_id must be authored for a nonblank row",
                row_idx + 2
            )));
        }
        for (field, value) in [
            ("a_device", get(a_device_col)),
            ("a_port", get(a_port_col)),
            ("b_device", get(b_device_col)),
            ("b_port", get(b_port_col)),
        ] {
            if value.is_empty() {
                return Err(TierError::CutSheet(format!(
                    "row {}: {field} must be authored",
                    row_idx + 2
                )));
            }
        }

        let row_number = row_idx + 2; // 1-indexed, +1 for header
        let a_type_raw = get_opt(a_type_col);
        let b_type_raw = get_opt(b_type_col);
        if a_type_raw.is_some() != b_type_raw.is_some() {
            return Err(TierError::CutSheet(format!(
                "row {row_number}: a_type and b_type must either both be authored or both be absent"
            )));
        }
        // Jointly absent roles stay typed absence until the exact device
        // class resolves them (`resolve_exact_endpoint_roles`).
        let a_type = a_type_raw
            .map(|value| parse_port_type(&value, row_number, "a_type"))
            .transpose()?;
        let b_type = b_type_raw
            .map(|value| parse_port_type(&value, row_number, "b_type"))
            .transpose()?;

        let connector_a = get_opt(Some(connector_a_col)).ok_or_else(|| {
            TierError::CutSheet(format!("row {row_number}: connector_a must be authored"))
        })?;
        let connector_b = get_opt(Some(connector_b_col)).ok_or_else(|| {
            TierError::CutSheet(format!("row {row_number}: connector_b must be authored"))
        })?;
        let connector_type = row_connector(row_number, connector_a, connector_b)?;
        let strands_raw = get(strands_col);
        let strands = strands_raw.parse::<u16>().map_err(|_| {
            TierError::CutSheet(format!(
                "row {row_number}: strands has invalid positive u16 value '{strands_raw}'"
            ))
        })?;
        if strands == 0 {
            return Err(TierError::CutSheet(format!(
                "row {row_number}: strands must be positive"
            )));
        }
        if let Some(spec) = crate::breakout::default_connector_catalog().get(&connector_type) {
            if u16::from(spec.position_count) != strands {
                return Err(TierError::CutSheet(format!(
                    "row {row_number}: connector_type '{connector_type}' has {} catalog strands, not authored {strands}",
                    spec.position_count
                )));
            }
        }

        let length_raw = length_col.and_then(|i| record.get(i)).unwrap_or("");
        let length_m = parse_length_cell(length_raw, row_number)?;

        let status = get_opt(status_col)
            .map(|value| parse_status(&value, row_number))
            .transpose()?;
        let medium = match get_opt(medium_col) {
            Some(value) => {
                let medium = parse_medium(&value, row_number)?;
                if let Some(authored) = options.medium {
                    if authored != medium {
                        return Err(TierError::CutSheet(format!(
                            "row {row_number}: medium '{}' contradicts --medium {}",
                            medium_name(medium),
                            medium_name(authored)
                        )));
                    }
                }
                Some(medium)
            }
            None => options.medium,
        };

        if connector_type == "RJ45" && medium == Some(CableMedium::Fiber) {
            return Err(TierError::CutSheet(format!(
                "row {row_number}: RJ45 requires copper"
            )));
        }
        if status == Some(CableStatus::Decommissioned) {
            match options.decommissioned {
                None => {
                    return Err(TierError::CutSheet(format!(
                        "row {row_number}: status is decommissioned but no decommissioned-row policy was authored (exclude or include)"
                    )))
                }
                Some(DecommissionedRowPolicy::Exclude) => {
                    dispositions.push(CutSheetDisposition::DecommissionedRow {
                        row: row_number,
                        cable_id,
                    });
                    continue;
                }
                Some(DecommissionedRowPolicy::Include) => {}
            }
        }

        if status == Some(CableStatus::Planned) {
            match options.planned {
                None => {
                    return Err(TierError::CutSheet(format!(
                        "row {row_number}: status is planned but no planned-row policy was authored (exclude or include)"
                    )))
                }
                Some(PlannedRowPolicy::Exclude) => {
                    dispositions.push(CutSheetDisposition::PlannedRow {
                        row: row_number,
                        cable_id,
                    });
                    continue;
                }
                Some(PlannedRowPolicy::Include) => {}
            }
        }

        rows.push(CableRow {
            cable_id,
            a_end: Endpoint {
                device: get(a_device_col),
                port: get(a_port_col),
                port_type: a_type,
            },
            b_end: Endpoint {
                device: get(b_device_col),
                port: get(b_port_col),
                port_type: b_type,
            },
            connector_type,
            strands,
            length_m,
            cable_type: get_opt(cable_type_col),
            bundle: get_opt(bundle_col),
            status,
            medium,
            row_number,
        });
    }

    Ok((rows, dispositions))
}

// ============================================================================
// Phase 2: Device Discovery & Classification
// ============================================================================

fn discover_devices(rows: &[ObservedRow]) -> BTreeMap<String, DiscoveredDevice> {
    let mut devices: BTreeMap<String, DiscoveredDevice> = BTreeMap::new();

    for row in rows {
        for endpoint in [&row.a_end, &row.b_end] {
            let dev = devices
                .entry(endpoint.device.clone())
                .or_insert_with(|| DiscoveredDevice {
                    name: endpoint.device.clone(),
                    classification: DeviceClass::Unknown,
                    height_u: None,
                    ports: BTreeMap::new(),
                });
            // Only authored roles are role evidence; jointly absent roles are
            // resolved later from the exact authored device class.
            let roles = dev.ports.entry(endpoint.port.clone()).or_default();
            if let Some(role) = endpoint.port_type {
                roles.insert(role);
            }
        }
    }

    devices
}

/// Classify a device by its display name only inside explicit inference.
fn classify_by_name(name: &str) -> DeviceClass {
    let lower = name.to_lowercase();

    // Panel indicators (check first, since some names like "pp-spine-01" should match panel)
    if lower.contains("panel")
        || lower.starts_with("pp-")
        || lower.starts_with("pp_")
        || lower == "pp"
        || lower.contains("patch")
        || lower.contains("odf")
    {
        return DeviceClass::PatchPanel;
    }

    // Switch indicators
    if lower.contains("spine")
        || lower.contains("leaf")
        || lower.contains("tor")
        || lower.contains("switch")
        || lower.contains("core")
        || lower.contains("agg")
    {
        let tier = if lower.contains("spine") {
            "spine"
        } else if lower.contains("leaf") || lower.contains("tor") {
            "leaf"
        } else if lower.contains("core") {
            "core"
        } else {
            "spine"
        };
        return DeviceClass::Switch {
            tier: tier.to_string(),
        };
    }

    // Compute indicators
    if lower.contains("node")
        || lower.contains("gpu")
        || lower.contains("compute")
        || lower.contains("server")
        || lower.contains("host")
        || lower.contains("tray")
    {
        return DeviceClass::Compute;
    }

    DeviceClass::Unknown
}

/// Apply intent device rules to classify devices before metadata overrides.
fn apply_device_rules(
    devices: &mut BTreeMap<String, DiscoveredDevice>,
    rules: &[DeviceRule],
) -> Result<()> {
    let compiled = rules
        .iter()
        .map(|rule| Ok((compile_pattern(&rule.pattern)?, rule)))
        .collect::<Result<Vec<_>>>()?;

    for dev in devices.values_mut() {
        let matches = compiled
            .iter()
            .filter(|(regex, _)| regex.is_match(&dev.name))
            .collect::<Vec<_>>();
        if matches.len() > 1 {
            return Err(TierError::CutSheet(format!(
                "device '{}' matches multiple exact device_rules ({})",
                dev.name,
                matches
                    .iter()
                    .map(|(_, rule)| rule.pattern.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
        if let Some((_, rule)) = matches.first() {
            dev.classification = match &rule.role {
                DeviceRuleRole::Compute => DeviceClass::Compute,
                DeviceRuleRole::Switch { tier } => DeviceClass::Switch { tier: tier.clone() },
            };
        }
    }

    Ok(())
}

fn classify_explicit_panel_devices(devices: &mut BTreeMap<String, DiscoveredDevice>) -> Result<()> {
    for device in devices.values_mut() {
        let has_panel_role = device.ports.values().any(|types| {
            types
                .iter()
                .any(|role| matches!(role, PortType::FrontPort | PortType::RearPort))
        });
        if !has_panel_role {
            continue;
        }
        let has_interface_role = device
            .ports
            .values()
            .any(|types| types.contains(&PortType::Interface));
        if has_interface_role {
            return Err(TierError::CutSheet(format!(
                "device '{}' has contradictory interface and panel port-role evidence",
                device.name
            )));
        }
        if device.classification != DeviceClass::Unknown
            && device.classification != DeviceClass::PatchPanel
        {
            return Err(TierError::CutSheet(format!(
                "device '{}' panel port-role evidence conflicts with its exact classification",
                device.name
            )));
        }
        device.classification = DeviceClass::PatchPanel;
    }
    Ok(())
}

fn validate_exact_device_classification(
    devices: &BTreeMap<String, DiscoveredDevice>,
) -> Result<()> {
    if let Some(device) = devices
        .values()
        .find(|device| device.classification == DeviceClass::Unknown)
    {
        return Err(TierError::UnclassifiedDevice(device.name.clone()));
    }
    let mut port_owners: HashMap<&str, &str> = HashMap::new();
    for device in devices.values() {
        for port in device.ports.keys() {
            if let Some(previous) = port_owners.insert(port.as_str(), device.name.as_str()) {
                if previous != device.name {
                    return Err(TierError::CutSheet(format!(
                        "exact PortDef identity '{}' is owned by both '{}' and '{}'",
                        port, previous, device.name
                    )));
                }
            }
        }
    }
    Ok(())
}

/// Resolve every endpoint role. Authored roles are kept; jointly absent
/// roles resolve only from the endpoint owner's exact authored class
/// (switch and compute ports are device interfaces). A patch-panel endpoint
/// has no class-determined role, so its absence fails with the row and both
/// role columns. Absence never becomes role evidence before this point.
fn resolve_exact_endpoint_roles(
    rows: Vec<ObservedRow>,
    devices: &mut BTreeMap<String, DiscoveredDevice>,
) -> Result<Vec<CableRow>> {
    let mut resolved_rows = Vec::with_capacity(rows.len());
    for row in rows {
        let mut resolve = |endpoint: Endpoint<Option<PortType>>| -> Result<Endpoint> {
            let device = devices.get_mut(&endpoint.device).ok_or_else(|| {
                TierError::CutSheet(format!(
                    "row {}: endpoint owner '{}' was not discovered",
                    row.row_number, endpoint.device
                ))
            })?;
            let role = match (endpoint.port_type, &device.classification) {
                (Some(role), _) => role,
                (None, DeviceClass::Switch { .. } | DeviceClass::Compute) => PortType::Interface,
                (None, DeviceClass::PatchPanel) => {
                    return Err(TierError::CutSheet(format!(
                        "row {}: a_type and b_type must be authored for exact patch-panel endpoint '{}:{}'; jointly absent roles resolve only from an authored switch or compute device class",
                        row.row_number, endpoint.device, endpoint.port
                    )))
                }
                (None, DeviceClass::Unknown) => {
                    return Err(TierError::CutSheet(format!(
                        "row {}: a_type and b_type are absent and device '{}' has no exact classification",
                        row.row_number, endpoint.device
                    )))
                }
            };
            device
                .ports
                .entry(endpoint.port.clone())
                .or_default()
                .insert(role);
            Ok(Endpoint {
                device: endpoint.device,
                port: endpoint.port,
                port_type: role,
            })
        };
        let a_end = resolve(row.a_end)?;
        let b_end = resolve(row.b_end)?;
        resolved_rows.push(CableRow {
            cable_id: row.cable_id,
            a_end,
            b_end,
            connector_type: row.connector_type,
            strands: row.strands,
            length_m: row.length_m,
            cable_type: row.cable_type,
            bundle: row.bundle,
            status: row.status,
            medium: row.medium,
            row_number: row.row_number,
        });
    }
    Ok(resolved_rows)
}

/// The device metadata format. Any other format and YAML input are rejected.
pub const CUTSHEET_DEVICES_FORMAT: &str = "computwin.cutsheet-devices/v1";

/// Apply exact device metadata from JSON. Returns authored switch-tier order
/// when present; no ordering is inferred.
fn apply_device_metadata(
    devices: &mut BTreeMap<String, DiscoveredDevice>,
    meta_path: &PathBuf,
) -> Result<Option<Vec<String>>> {
    let content = std::fs::read_to_string(meta_path).map_err(|e| {
        TierError::CutSheet(format!(
            "failed to read device metadata '{}': {}",
            meta_path.display(),
            e
        ))
    })?;

    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct MetaFile {
        #[serde(default)]
        format: Option<String>,
        #[serde(default)]
        switch_tiers: Option<Vec<String>>,
        devices: Vec<DeviceMeta>,
    }

    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct DeviceMeta {
        name: String,
        #[serde(rename = "type")]
        device_type: String,
        #[serde(default)]
        tier: Option<String>,
        #[serde(default)]
        height_u: Option<u32>,
    }

    let meta: MetaFile =
        serde_json::from_str(&content).map_err(|e| TierError::Parse(e.to_string()))?;
    let switch_tier_order = match (meta.format.as_deref(), meta.switch_tiers) {
        (None, _) => {
            return Err(TierError::CutSheet(format!(
                "device metadata requires format {CUTSHEET_DEVICES_FORMAT}"
            )))
        }
        (Some(format), None) if format == CUTSHEET_DEVICES_FORMAT => None,
        (Some(format), Some(order)) if format == CUTSHEET_DEVICES_FORMAT => {
            let mut seen = HashSet::new();
            if order.is_empty() {
                return Err(TierError::CutSheet(
                    "device metadata switch_tiers ordering must not be empty".into(),
                ));
            }
            for tier in &order {
                if tier.is_empty() || tier.contains(['\n', '\r']) || !seen.insert(tier.as_str()) {
                    return Err(TierError::CutSheet(format!(
                        "device metadata switch tier '{tier}' is empty, multi-line or duplicated"
                    )));
                }
            }
            Some(order)
        }
        (Some(other), _) => {
            return Err(TierError::CutSheet(crate::format_id::unsupported_format(
                "device metadata",
                other,
                CUTSHEET_DEVICES_FORMAT,
            )))
        }
    };
    let mut seen = HashSet::new();
    for entry in meta.devices {
        if !seen.insert(entry.name.clone()) {
            return Err(TierError::CutSheet(format!(
                "duplicate device metadata identity '{}'",
                entry.name
            )));
        }
        if entry.height_u == Some(0) {
            return Err(TierError::CutSheet(format!(
                "device metadata '{}' height_u must be positive when authored",
                entry.name
            )));
        }
        let classification = match entry.device_type.as_str() {
            "switch" => DeviceClass::Switch {
                tier: entry.tier.filter(|tier| !tier.is_empty()).ok_or_else(|| {
                    TierError::CutSheet(format!(
                        "switch device metadata '{}' requires an exact tier",
                        entry.name
                    ))
                })?,
            },
            "compute" if entry.tier.is_none() => DeviceClass::Compute,
            "compute" => {
                return Err(TierError::CutSheet(format!(
                    "compute device metadata '{}' must not carry a switch tier",
                    entry.name
                )))
            }
            "patch_panel" | "panel" if entry.tier.is_none() => DeviceClass::PatchPanel,
            "patch_panel" | "panel" => {
                return Err(TierError::CutSheet(format!(
                    "panel device metadata '{}' must not carry a switch tier",
                    entry.name
                )))
            }
            unknown => {
                return Err(TierError::CutSheet(format!(
                    "device metadata '{}' has unknown type '{}'; expected compute, \
                     switch (with a tier) or patch_panel",
                    entry.name, unknown
                )))
            }
        };

        if let Some(dev) = devices.get_mut(&entry.name) {
            if dev.classification != DeviceClass::Unknown && dev.classification != classification {
                return Err(TierError::CutSheet(format!(
                    "device '{}' metadata classification conflicts with its exact device_rule",
                    entry.name
                )));
            }
            dev.classification = classification;
            dev.height_u = entry.height_u;
        } else {
            return Err(TierError::CutSheet(format!(
                "device metadata '{}' has no observed cut-sheet endpoint",
                entry.name
            )));
        }
    }

    Ok(switch_tier_order)
}

fn resolved_device_height(
    device: &DiscoveredDevice,
    options: &CutSheetOptions,
) -> Result<Option<u32>> {
    let (global_field, global_height) = match &device.classification {
        DeviceClass::Switch { .. } | DeviceClass::Compute => {
            ("device_height_u", options.device_height_u)
        }
        DeviceClass::PatchPanel => ("panel_height_u", options.panel_height_u),
        DeviceClass::Unknown => return Ok(device.height_u),
    };
    if let (Some(metadata_height), Some(global_height)) = (device.height_u, global_height) {
        if metadata_height != global_height {
            return Err(TierError::CutSheet(format!(
                "device metadata '{}' height_u {} conflicts with authored \
                 CutSheetOptions.{global_field} {}",
                device.name, metadata_height, global_height
            )));
        }
    }
    Ok(device.height_u.or(global_height))
}

fn validate_authored_device_height_consistency(
    devices: &BTreeMap<String, DiscoveredDevice>,
    options: &CutSheetOptions,
) -> Result<()> {
    for device in devices.values() {
        resolved_device_height(device, options)?;
    }
    Ok(())
}

// ============================================================================
// Phase 3: Validation
// ============================================================================

fn validate_cutsheet(rows: &[CableRow]) -> Result<()> {
    // Check for duplicate cable IDs
    let mut seen_ids: HashMap<&str, usize> = HashMap::new();
    for row in rows {
        if let Some(prev_row) = seen_ids.insert(&row.cable_id, row.row_number) {
            return Err(TierError::CutSheet(format!(
                "duplicate cable_id '{}' on rows {} and {}",
                row.cable_id, prev_row, row.row_number
            )));
        }
    }

    // Check for self-loops
    for row in rows {
        if row.a_end.device == row.b_end.device && row.a_end.port == row.b_end.port {
            return Err(TierError::CutSheet(format!(
                "self-loop cable '{}' on row {} ({}:{} → {}:{})",
                row.cable_id,
                row.row_number,
                row.a_end.device,
                row.a_end.port,
                row.b_end.device,
                row.b_end.port
            )));
        }
    }

    let mut endpoint_rows: HashMap<EndpointKey, usize> = HashMap::new();
    for row in rows {
        for endpoint in [&row.a_end, &row.b_end] {
            let key = EndpointKey {
                device: endpoint.device.clone(),
                port: endpoint.port.clone(),
                port_type: endpoint.port_type,
            };
            if let Some(previous) = endpoint_rows.insert(key, row.row_number) {
                return Err(TierError::CutSheet(format!(
                    "duplicate endpoint observation '{}:{}' on rows {} and {}",
                    endpoint.device, endpoint.port, previous, row.row_number
                )));
            }
        }
    }

    Ok(())
}

// ============================================================================
// Phase 4: Panel Through-Tracing
// ============================================================================

/// Key for the endpoint adjacency index.
#[derive(Debug, Clone, Hash, PartialEq, Eq)]
struct EndpointKey {
    device: String,
    port: String,
    port_type: PortType,
}

fn trace_links(rows: &[CableRow], warnings: &mut Vec<String>) -> Result<Vec<TracedLink>> {
    // Build adjacency index: endpoint → cable row index
    let mut endpoint_index: HashMap<EndpointKey, usize> = HashMap::new();
    for (idx, row) in rows.iter().enumerate() {
        let key_a = EndpointKey {
            device: row.a_end.device.clone(),
            port: row.a_end.port.clone(),
            port_type: row.a_end.port_type,
        };
        let key_b = EndpointKey {
            device: row.b_end.device.clone(),
            port: row.b_end.port.clone(),
            port_type: row.b_end.port_type,
        };
        if endpoint_index.insert(key_a, idx).is_some()
            || endpoint_index.insert(key_b, idx).is_some()
        {
            return Err(TierError::CutSheet(format!(
                "row {} repeats an endpoint already present in the exact adjacency index",
                row.row_number
            )));
        }
    }

    let mut traced = Vec::new();
    let mut visited: HashSet<usize> = HashSet::new();

    for (idx, row) in rows.iter().enumerate() {
        if visited.contains(&idx) {
            continue;
        }

        // Only start tracing from cables that have at least one Interface endpoint
        let (iface_end, other_end) = if row.a_end.port_type == PortType::Interface {
            (&row.a_end, &row.b_end)
        } else if row.b_end.port_type == PortType::Interface {
            (&row.b_end, &row.a_end)
        } else {
            continue; // Both ends are panel ports; will be visited from an interface cable
        };

        visited.insert(idx);

        let mut segments = vec![CableSegment {
            cable_id: row.cable_id.clone(),
            connector_type: row.connector_type.clone(),
            strands: row.strands,
            length_m: row.length_m,
            bundle: row.bundle.clone(),
            medium: row.medium,
        }];

        // If both ends are Interface, this is a direct link
        if other_end.port_type == PortType::Interface {
            let total = row.length_m;
            traced.push(TracedLink {
                src_device: iface_end.device.clone(),
                src_port: iface_end.port.clone(),
                dst_device: other_end.device.clone(),
                dst_port: other_end.port.clone(),
                segments,
                total_length_m: total,
            });
            continue;
        }

        // Trace through panels
        let mut current_device = other_end.device.clone();
        let mut current_port = other_end.port.clone();
        let mut current_port_type = other_end.port_type;
        let mut found_far_end = false;
        let mut segment_count = 1usize;

        for _ in 0..100 {
            // max hops to prevent infinite loops
            // Cross the panel: front_port ↔ rear_port on the same device+port
            let cross_type = match current_port_type {
                PortType::FrontPort => PortType::RearPort,
                PortType::RearPort => PortType::FrontPort,
                PortType::Interface => break,
            };

            // Find the cable on the other side of this panel position
            let cross_key = EndpointKey {
                device: current_device.clone(),
                port: current_port.clone(),
                port_type: cross_type,
            };

            let next_idx = match endpoint_index.get(&cross_key) {
                Some(&i) => i,
                None => {
                    warnings.push(format!(
                        "dangling panel port: {}.{} ({:?}) — no cable on {:?} side",
                        current_device, current_port, current_port_type, cross_type
                    ));
                    break;
                }
            };

            if visited.contains(&next_idx) {
                warnings.push(format!(
                    "cycle detected during trace at cable '{}'",
                    rows[next_idx].cable_id
                ));
                break;
            }
            visited.insert(next_idx);

            let next_row = &rows[next_idx];
            segments.push(CableSegment {
                cable_id: next_row.cable_id.clone(),
                connector_type: next_row.connector_type.clone(),
                strands: next_row.strands,
                length_m: next_row.length_m,
                bundle: next_row.bundle.clone(),
                medium: next_row.medium,
            });
            segment_count += 1;

            // Determine the far end of this cable (not the current panel position)
            let far_end = if next_row.a_end.device == current_device
                && next_row.a_end.port == current_port
                && next_row.a_end.port_type == cross_type
            {
                &next_row.b_end
            } else {
                &next_row.a_end
            };

            if far_end.port_type == PortType::Interface {
                // Reached the other active device — link complete
                let total = segments.iter().map(|s| s.length_m).sum::<Option<f64>>();
                traced.push(TracedLink {
                    src_device: iface_end.device.clone(),
                    src_port: iface_end.port.clone(),
                    dst_device: far_end.device.clone(),
                    dst_port: far_end.port.clone(),
                    segments,
                    total_length_m: total,
                });
                found_far_end = true;
                break;
            } else {
                // Continue through another panel
                current_device = far_end.device.clone();
                current_port = far_end.port.clone();
                current_port_type = far_end.port_type;
            }
        }

        if !found_far_end && segment_count > 1 {
            warnings.push(format!(
                "incomplete trace starting from {}.{} — reached {} segments without finding far-end interface",
                iface_end.device, iface_end.port, segment_count
            ));
        }
    }

    Ok(traced)
}

// ============================================================================
// Phase 5: FabricDef Emission
// ============================================================================

fn emit_fabric_def(
    devices: &BTreeMap<String, DiscoveredDevice>,
    traced_links: &[TracedLink],
    rows: &[CableRow],
    options: &CutSheetOptions,
    bound_panels: Option<&crate::cutsheet_panels::BoundPanelContract<'_>>,
) -> Result<FabricDef> {
    // RT-ARCH-771: every row has a medium, from its own cell or the
    // import-wide option.
    let row_medium = |medium: Option<CableMedium>, row: &str| {
        medium.ok_or_else(|| {
            TierError::CutSheet(format!(
                "{row}: medium is not authored; add a medium column (fiber or copper) or pass --medium (CutSheetOptions.medium)"
            ))
        })
    };
    let mut fabric = FabricDef::new(&options.name);

    // Emit switches
    for dev in devices.values() {
        if let DeviceClass::Switch { ref tier } = dev.classification {
            let interface_ports: Vec<_> = dev
                .ports
                .iter()
                .filter(|(_, types)| types.contains(&PortType::Interface))
                .collect();
            let ports = interface_ports
                .iter()
                .enumerate()
                .map(|(i, (port_name, _))| PortDef {
                    index: i as u32,
                    path: (*port_name).clone(),
                    direction: PortDirection::Fabric,
                })
                .collect();
            fabric.add_switch(SwitchDef {
                name: dev.name.clone(),
                path: dev.name.clone(),
                tier: tier.clone(),
                num_ports: interface_ports.len() as u32,
                populated_ports: None,
                ports,
                location: None,
                position_3d: None,
                part: None,
                height_u: resolved_device_height(dev, options)?,
            });
        }
    }

    // Emit compute nodes
    for dev in devices.values() {
        if dev.classification == DeviceClass::Compute {
            let interface_ports: Vec<_> = dev
                .ports
                .iter()
                .filter(|(_, types)| types.contains(&PortType::Interface))
                .collect();
            let ports = interface_ports
                .iter()
                .enumerate()
                .map(|(i, (port_name, _))| PortDef {
                    index: i as u32,
                    path: (*port_name).clone(),
                    direction: PortDirection::Up,
                })
                .collect();
            fabric.add_compute(ComputeDef {
                name: dev.name.clone(),
                path: dev.name.clone(),
                num_nics: interface_ports.len() as u32,
                ports,
                num_nvlink_ports: 0,
                nvlink_ports: Vec::new(),
                location: None,
                position_3d: None,
                part: None,
                height_u: resolved_device_height(dev, options)?,
            });
        }
    }

    // Emit patch panels
    for dev in devices.values() {
        if dev.classification == DeviceClass::PatchPanel {
            if let Some(bound) = bound_panels {
                fabric
                    .add_panel(bound.panel_def(&dev.name, resolved_device_height(dev, options)?)?);
                continue;
            }
            let positions = dev.ports.len() as u32;
            let panel_connector_types = rows
                .iter()
                .filter(|row| row.a_end.device == dev.name || row.b_end.device == dev.name)
                .map(|row| row.connector_type.as_str())
                .collect::<HashSet<_>>();
            if panel_connector_types.len() != 1 {
                return Err(TierError::CutSheet(format!(
                    "panel '{}' requires one exact connector_type, found {:?}",
                    dev.name, panel_connector_types
                )));
            }
            let panel_conn_type = (*panel_connector_types.iter().next().unwrap()).to_string();

            // The cut-sheet endpoint contract names one panel position on
            // each segment and has no separate internal-map column. Tracing
            // therefore defines those positions as an explicit 1:1 panel,
            // rather than leaving downstream consumers to invent wiring.
            fabric.add_panel(PatchPanelDef {
                front_ports: None,
                back_ports: None,
                geometry: None,
                row_layout: None,
                id: dev.name.clone(),
                rack_id: String::new(),
                positions,
                connector_type: panel_conn_type,
                panel_type: String::new(),
                label: None,
                position_3d: None,
                height_u: resolved_device_height(dev, options)?,
                tray: None,
                part: None,
                modules: Vec::new(),
                accessories: Vec::new(),
                template: None,
                wiring: Some(WiringPattern::Named(WiringPatternName::StraightThrough)),
                front_connector: None,
                back_connector: None,
                back_positions: None,
            });
        }
    }

    // GraphIR requires typed ownership evidence. Exact cut-sheet import
    // knows device/panel kinds but has no authored containment hierarchy, so
    // project only flat parentless rows. This records exact kind ownership
    // without inventing racks, halls, or ancestry from display paths.
    let mut traversal_order = 0u32;
    for switch in &fabric.switches {
        fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
            local_id: switch.name.clone(),
            path: switch.path.clone(),
            parent_path: None,
            kind: NodeKind::Switch,
            logical_plane_ordinal: None,
            sibling_order: traversal_order,
            traversal_order,
        });
        traversal_order = traversal_order
            .checked_add(1)
            .ok_or_else(|| TierError::CutSheet("hierarchy traversal order overflow".into()))?;
    }
    for compute in &fabric.computes {
        fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
            local_id: compute.name.clone(),
            path: compute.path.clone(),
            parent_path: None,
            kind: NodeKind::Compute,
            logical_plane_ordinal: None,
            sibling_order: traversal_order,
            traversal_order,
        });
        traversal_order = traversal_order
            .checked_add(1)
            .ok_or_else(|| TierError::CutSheet("hierarchy traversal order overflow".into()))?;
    }
    for panel in &fabric.panels {
        fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
            local_id: panel.id.clone(),
            path: panel.id.clone(),
            parent_path: None,
            kind: NodeKind::PatchPanel,
            logical_plane_ordinal: None,
            sibling_order: traversal_order,
            traversal_order,
        });
        traversal_order = traversal_order
            .checked_add(1)
            .ok_or_else(|| TierError::CutSheet("hierarchy traversal order overflow".into()))?;
    }

    // Emit ConnectionDef per traced link (for graph edges)
    for link in traced_links {
        let src_path = link.src_port.clone();
        let dst_path = link.dst_port.clone();
        let strands = link.segments[0].strands;
        let connector_type = link.segments[0].connector_type.as_str();
        if link
            .segments
            .iter()
            .any(|segment| segment.strands != strands || segment.connector_type != connector_type)
        {
            return Err(TierError::CutSheet(format!(
                "logical path '{}' to '{}' has contradictory authored connector geometry",
                src_path, dst_path
            )));
        }
        // Validate every measured segment, even when another segment is unmeasured.
        let mut length_nm = Some(crate::length::Length::ZERO);
        for segment in &link.segments {
            let Some(metres) = segment.length_m else {
                length_nm = None;
                continue;
            };
            let length = crate::numeric::positive_exact_length(metres).ok_or_else(|| {
                TierError::CutSheet(format!(
                    "cable '{}' length_m {} is not a positive whole-nanometer value",
                    segment.cable_id, metres
                ))
            })?;
            if let Some(total) = length_nm {
                length_nm =
                    Some(total.checked_add(length).ok_or_else(|| {
                        TierError::CutSheet("logical path length overflows".into())
                    })?);
            }
        }

        let segment_cable_ids = link
            .segments
            .iter()
            .map(|segment| segment.cable_id.clone())
            .collect();
        let mut media = link
            .segments
            .iter()
            .map(|segment| row_medium(segment.medium, &format!("cable '{}'", segment.cable_id)));
        let medium = media.next().expect("a traced link has a segment")?;
        for other in media {
            if other? != medium {
                return Err(TierError::CutSheet(format!(
                    "link {}:{} -> {}:{} crosses cables of different media",
                    link.src_device, link.src_port, link.dst_device, link.dst_port
                )));
            }
        }

        fabric.add_connection(ConnectionDef {
            src_path,
            dst_path,
            positions: strands,
            length_nm,
            length_unknown: length_nm.is_none().then(|| SURVEY_LENGTH_UNKNOWN.into()),
            cable_name: None,
            bundle_name: link.segments.iter().find_map(|s| s.bundle.clone()),
            medium,
            mate_key: None,
            polarity: None,
            segment_cable_ids,
        });
    }

    // Emit ConnectorDef pairs per physical cable row (for materialized view).
    //
    // Each patch-panel position (a device+port pair on a panel) is
    // referenced by two rows when a cable runs through it: a patch row
    // sees its front face, the paired trunk row sees its rear face. Those
    // are two physically distinct connectors, but keying an id solely by
    // (device, port) collided them onto the identical id `c.<device>.
    // <port>` — every ID-keyed downstream consumer then silently
    // resolved both cables' endpoints to whichever row happened to be
    // emitted last (front/rear conflated in install docs). Key by
    // (device, port, side) instead, and only append a `~front`/`~rear`
    // disambiguator to the id when a position is genuinely referenced
    // from both sides — device-facing (Interface) connector ids are
    // unaffected, and single-sided panel positions (e.g. a dangling
    // patch cord) keep the plain id too. If the exact same
    // (device, port, side) is referenced more than once (a duplicate/
    // stray row), reuse the first connector rather than emitting another
    // one under the same id.
    //
    // The separator is `~`, not `.`: `ConnectorId::parse` /
    // `parse_panel_face` (fabric-dsl/src/connector_id.rs) recognise a
    // *structured* panel-face id of the form `{panel_path}.p{idx}.
    // {front,back}` by stripping a literal `.front`/`.back` suffix and
    // then locating the last `.p` segment. Suffixing with `.front`/
    // `.rear` made ids like `c.pp-rack1.p1.front` collide with that
    // grammar: the base id already contains `.p1`, so the string parsed
    // as a bogus PanelFace{panel_path: "c.pp-rack1"} — a path that never
    // matches any real PatchPanelDef.id — which corrupted locale
    // resolution in cable_naming.rs / materialized.rs (both special-case
    // the `PanelFace` variant). `~front`/`~rear` cannot be stripped by
    // `strip_suffix(".front")`/`strip_suffix(".back")` (the character
    // immediately before `front`/`back` is no longer a dot), so these
    // ids remain exact authored `Opaque` identities, same as the
    // undisambiguated `c.<device>.<port>` base id already does.
    let mut sides_seen: HashMap<(String, String), HashSet<PortType>> = HashMap::new();
    for row in rows {
        for end in [&row.a_end, &row.b_end] {
            if end.port_type != PortType::Interface {
                sides_seen
                    .entry((end.device.clone(), end.port.clone()))
                    .or_default()
                    .insert(end.port_type);
            }
        }
    }

    let mut emitted_positions: HashSet<(String, String, PortType)> = HashSet::new();

    for row in rows {
        let connector_length = row.length_m;
        let medium = row_medium(row.medium, &format!("row {}", row.row_number))?;

        for end in [&row.a_end, &row.b_end] {
            let position_key = (end.device.clone(), end.port.clone(), end.port_type);
            if !emitted_positions.insert(position_key) {
                // Same physical connector already emitted for an earlier
                // row referencing this exact (device, port, side); reuse
                // it instead of emitting a duplicate.
                continue;
            }

            if let Some(id) = bound_panels
                .and_then(|bound| bound.connector(&end.device, &end.port, end.port_type))
            {
                fabric.add_connector(ConnectorDef {
                    authored_cable_id: Some(row.cable_id.clone()),
                    id,
                    connector_type: row.connector_type.clone(),
                    bind_port: None,
                    parent: None,
                    parent_index: None,
                    position: None,
                    mate_key: Some(row.cable_id.clone()),
                    bundle_name: row.bundle.clone(),
                    label: None,
                    label_positions: None,
                    length_m: connector_length,
                    part: None,
                    medium: Some(medium),
                });
                continue;
            }
            let base_id = format!("c.{}.{}", end.device, end.port);
            let both_sides_present = end.port_type != PortType::Interface
                && sides_seen
                    .get(&(end.device.clone(), end.port.clone()))
                    .map(|sides| sides.len() > 1)
                    .unwrap_or(false);
            let id = match (both_sides_present, end.port_type) {
                (true, PortType::FrontPort) => format!("{}~front", base_id),
                (true, PortType::RearPort) => format!("{}~rear", base_id),
                _ => base_id,
            };

            let bind_port = if end.port_type == PortType::Interface {
                Some(end.port.clone())
            } else {
                None
            };

            fabric.add_connector(ConnectorDef {
                // Each connector belongs to exactly one authored cable row;
                // the same row id already names the segment in
                // `ConnectionDef.segment_cable_ids`, so record it here too.
                authored_cable_id: Some(row.cable_id.clone()),
                id: id.into(),
                connector_type: row.connector_type.clone(),
                bind_port,
                parent: None,
                parent_index: None,
                position: None,
                mate_key: Some(row.cable_id.clone()),
                bundle_name: row.bundle.clone(),
                label: None,
                label_positions: None,
                length_m: connector_length,
                part: None,
                medium: Some(medium),
            });
        }
    }

    // Final uniqueness sweep. The dedup/disambiguation above should make
    // this unreachable; a residual duplicate id is a hard parse error
    // rather than silent last-wins.
    let mut seen_ids: HashSet<String> = HashSet::new();
    for conn in &fabric.connectors {
        let id_str = conn.id.to_string();
        if !seen_ids.insert(id_str.clone()) {
            return Err(TierError::CutSheet(format!(
                "duplicate connector id '{}' generated during cut-sheet import",
                id_str
            )));
        }
    }

    Ok(fabric)
}

// ============================================================================
// Phase 6: Segment Index
// ============================================================================

fn build_segment_index(traced_links: &[TracedLink]) -> BTreeMap<String, Vec<String>> {
    let mut index: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for link in traced_links {
        let src_path = link.src_port.clone();
        let dst_path = link.dst_port.clone();
        let logical_name =
            crate::types::canonical_unnamed_cable_identity(&src_path, &dst_path, None);
        for segment in &link.segments {
            index
                .entry(segment.cable_id.clone())
                .or_default()
                .push(logical_name.clone());
        }
    }
    // Deduplicate
    for v in index.values_mut() {
        v.sort();
        v.dedup();
    }
    index
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// Parse unit-test fixtures whose unroled endpoints all belong to switch
    /// or compute devices, resolving roles exactly as
    /// `resolve_exact_endpoint_roles` does for those authored classes.
    fn switch_role_rows(csv: &str) -> Vec<CableRow> {
        let (rows, _) = parse_csv(csv.as_bytes(), &CutSheetOptions::default()).unwrap();
        rows.into_iter()
            .map(|row| {
                let resolve = |end: Endpoint<Option<PortType>>| Endpoint {
                    device: end.device,
                    port: end.port,
                    port_type: end.port_type.unwrap_or(PortType::Interface),
                };
                CableRow {
                    cable_id: row.cable_id,
                    a_end: resolve(row.a_end),
                    b_end: resolve(row.b_end),
                    connector_type: row.connector_type,
                    strands: row.strands,
                    length_m: row.length_m,
                    cable_type: row.cable_type,
                    bundle: row.bundle,
                    status: row.status,
                    medium: row.medium,
                    row_number: row.row_number,
                }
            })
            .collect()
    }

    #[test]
    fn test_normalize_header() {
        assert_eq!(normalize_header("cable_id"), "cable_id");
        assert_eq!(normalize_header("Cable ID"), "cable_id");
        assert_eq!(normalize_header("source_device"), "a_device");
        assert_eq!(normalize_header("dst_port"), "b_port");
        assert_eq!(normalize_header("a_type"), "a_type");
        assert_eq!(normalize_header("length_m"), "length_m");
        assert_eq!(normalize_header("bundle_name"), "bundle");
        assert_eq!(normalize_header("cable_status"), "status");
    }

    #[test]
    fn the_manufacturing_column_requires_the_native_bundle() {
        for marker in ["computwin_manufacturing_companion"] {
            let csv = format!("cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,strands,length_m,{marker}\nc1,server-1,p1,leaf-1,p1,LC,LC,2,1,computwin.native-manufacturing.v1\n");
            let options = CutSheetOptions {
                medium: Some(CableMedium::Fiber),
                ..Default::default()
            };
            let error = parse_cutsheet(csv.as_bytes(), &options).err().unwrap();
            assert!(
                error
                    .to_string()
                    .contains("requires its complete native-model bundle"),
                "{marker}: {error}"
            );
        }
    }

    /// RT-ARCH-771: a `medium` column gives every row its own medium, the
    /// exported schedule's label and rack columns are recognized, and an
    /// import-wide medium that contradicts a row is refused by row.
    #[test]
    fn medium_column_sets_each_row_and_schedule_columns_are_recognized() {
        let csv = "\
cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,strands,length_m,medium,a_label,b_label,a_rack,a_u,b_rack,b_u,a_faceplate,b_faceplate
c1,server-1,server-1/p1,leaf-1,leaf-1/p1,LcDuplex,LcDuplex,2,1,fiber,A1,B1,,,,,Eth1,Ethernet1/1
c2,server-2,server-2/p1,leaf-1,leaf-1/p2,LcDuplex,LcDuplex,2,1,copper,A2,B2,,,,,,
";
        let rule = |pattern: &str, role: DeviceRuleRole| DeviceRule {
            pattern: pattern.into(),
            role,
            rack: "fixture".into(),
            row: "fixture".into(),
        };
        let options = CutSheetOptions {
            device_rules: vec![
                rule(
                    "leaf-1",
                    DeviceRuleRole::Switch {
                        tier: "leaf".into(),
                    },
                ),
                rule("server-{n}", DeviceRuleRole::Compute),
            ],
            ..Default::default()
        };
        let result = parse_cutsheet(csv.as_bytes(), &options).unwrap();
        let mut media = result
            .fabric
            .connections
            .iter()
            .map(|connection| (connection.src_path.clone(), connection.medium))
            .collect::<Vec<_>>();
        media.sort_by(|left, right| left.0.cmp(&right.0));
        assert_eq!(
            media.iter().map(|(_, medium)| *medium).collect::<Vec<_>>(),
            [CableMedium::Fiber, CableMedium::Copper],
            "{media:?}"
        );
        let ignored = result
            .dispositions
            .iter()
            .filter_map(|disposition| match disposition {
                CutSheetDisposition::IgnoredColumn { header, .. } => Some(header.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(ignored, CABLE_SCHEDULE_PROJECTION_ONLY_COLUMNS);

        let contradicted = CutSheetOptions {
            medium: Some(CableMedium::Fiber),
            ..options.clone()
        };
        let error = parse_cutsheet(csv.as_bytes(), &contradicted)
            .err()
            .unwrap()
            .to_string();
        assert!(
            error.contains("row 3: medium 'copper' contradicts --medium fiber"),
            "{error}"
        );

        // Without the medium column the label columns are not the schedule's,
        // and without any medium the import says how to author one.
        let legacy = "\
cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,strands,length_m
c1,server-1,server-1/p1,leaf-1,leaf-1/p1,LcDuplex,LcDuplex,2,1
";
        let error = parse_cutsheet(legacy.as_bytes(), &options)
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("medium is not authored"), "{error}");
        let unrecognized = csv.replace(",medium,", ",kind,");
        let error = parse_cutsheet(unrecognized.as_bytes(), &options)
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("header 'kind'"), "{error}");
    }

    #[test]
    fn guided_inference_classifies_by_name() {
        assert_eq!(
            classify_by_name("spine-01"),
            DeviceClass::Switch {
                tier: "spine".into()
            }
        );
        assert_eq!(
            classify_by_name("leaf-01"),
            DeviceClass::Switch {
                tier: "leaf".into()
            }
        );
        assert_eq!(
            classify_by_name("tor-switch-42"),
            DeviceClass::Switch {
                tier: "leaf".into()
            }
        );
        assert_eq!(classify_by_name("gpu-node-01"), DeviceClass::Compute);
        assert_eq!(classify_by_name("server-42"), DeviceClass::Compute);
        assert_eq!(classify_by_name("pp-rack1"), DeviceClass::PatchPanel);
        assert_eq!(classify_by_name("patch-panel-A"), DeviceClass::PatchPanel);
        assert_eq!(classify_by_name("mystery-box"), DeviceClass::Unknown);
    }

    #[test]
    fn guided_inference_normalizes_minimal_csv() {
        let csv = "\
cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b
CAB-001,spine-01,p0,leaf-01,p48,Mpo12,Mpo12
CAB-002,spine-01,p1,leaf-02,p48,Mpo12,Mpo12
";
        let inference = CutSheetInferenceOptions::default();
        let (exact_csv, hypotheses, _, _, _) = infer_exact_csv(csv.as_bytes(), &inference).unwrap();
        let (rows, _) = parse_csv(exact_csv.as_slice(), &inference.exact).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].cable_id, "CAB-001");
        assert_eq!(rows[0].a_end.device, "spine-01");
        assert_eq!(rows[0].a_end.port, "p0");
        assert_eq!(rows[0].a_end.port_type, Some(PortType::Interface));
        assert_eq!(rows[0].connector_type, "Mpo12");
        assert_eq!(rows[0].strands, 12);
        assert_eq!(rows[0].length_m, Some(3.0));
        assert!(hypotheses
            .iter()
            .any(|hypothesis| hypothesis.field == "length_m"));
    }

    #[test]
    fn test_intent_device_rules_classify_opaque_names() {
        let csv = "\
cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,strands,length_m
OPAQUE-001,swA,swA/eth1,swB,swB/eth48,Mpo12,Mpo12,12,1.0
OPAQUE-002,swB,swB/eth1,h001,h001/eth0,LcDuplex,LcDuplex,2,1.0
";
        let options = CutSheetOptions {
            device_rules: vec![
                DeviceRule {
                    pattern: "swA".into(),
                    role: DeviceRuleRole::Switch {
                        tier: "spine".into(),
                    },
                    rack: "spine-rack".into(),
                    row: "NETWORK-ROW".into(),
                },
                DeviceRule {
                    pattern: "swB".into(),
                    role: DeviceRuleRole::Switch {
                        tier: "leaf".into(),
                    },
                    rack: "leaf-rack".into(),
                    row: "ROW-1".into(),
                },
                DeviceRule {
                    pattern: "h{id}".into(),
                    role: DeviceRuleRole::Compute,
                    rack: "compute-{id}".into(),
                    row: "ROW-1".into(),
                },
            ],
            medium: Some(CableMedium::Fiber),
            ..Default::default()
        };

        let result = parse_cutsheet(csv.as_bytes(), &options).unwrap();

        let sw_a = result
            .fabric
            .switches
            .iter()
            .find(|sw| sw.name == "swA")
            .expect("swA is imported as a switch");
        assert_eq!(sw_a.tier, "spine");

        let sw_b = result
            .fabric
            .switches
            .iter()
            .find(|sw| sw.name == "swB")
            .expect("swB is imported as a switch");
        assert_eq!(sw_b.tier, "leaf");
        assert!(result
            .fabric
            .computes
            .iter()
            .any(|compute| compute.name == "h001"));
    }

    #[test]
    fn test_parse_extended_csv() {
        let csv = "\
cable_id,a_device,a_port,a_type,b_device,b_port,b_type,connector_a,connector_b,strands,length_m,cable_type,bundle,status
PATCH-001,leaf-01,p0,interface,pp-rack1,p1,front_port,LcDuplex,LcDuplex,2,1.5,patch,,active
TRUNK-001,pp-rack1,p1,rear_port,pp-rack2,p3,rear_port,LcDuplex,LcDuplex,2,10.0,trunk,overhead-tray,active
PATCH-002,pp-rack2,p3,front_port,spine-01,p0,interface,LcDuplex,LcDuplex,2,1.5,patch,,active
";
        let (rows, _) = parse_csv(csv.as_bytes(), &CutSheetOptions::default()).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].a_end.port_type, Some(PortType::Interface));
        assert_eq!(rows[0].b_end.port_type, Some(PortType::FrontPort));
        assert_eq!(rows[1].a_end.port_type, Some(PortType::RearPort));
        assert_eq!(rows[1].b_end.port_type, Some(PortType::RearPort));
        assert_eq!(rows[1].bundle, Some("overhead-tray".to_string()));
        assert_eq!(rows[2].length_m, Some(1.5));
    }

    #[test]
    fn test_validate_duplicate_cable_id() {
        let csv = "\
cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,strands,length_m
CAB-001,spine-01,p0,leaf-01,p48,Mpo12,Mpo12,12,1.0
CAB-001,spine-01,p1,leaf-02,p48,Mpo12,Mpo12,12,1.0
";
        let rows = switch_role_rows(csv);
        let result = validate_cutsheet(&rows);
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("duplicate cable_id"));
    }

    #[test]
    fn test_validate_self_loop() {
        let csv = "\
cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,strands,length_m
CAB-001,spine-01,p0,spine-01,p0,Mpo12,Mpo12,12,1.0
";
        let rows = switch_role_rows(csv);
        let result = validate_cutsheet(&rows);
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("self-loop"));
    }

    #[test]
    fn test_trace_direct_link() {
        let csv = "\
cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,strands,length_m
CAB-001,spine-01,p0,leaf-01,p48,Mpo12,Mpo12,12,5.0
";
        let rows = switch_role_rows(csv);
        assert_eq!(rows[0].status, None);
        let mut warnings = Vec::new();
        let links = trace_links(&rows, &mut warnings).unwrap();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].src_device, "spine-01");
        assert_eq!(links[0].dst_device, "leaf-01");
        assert_eq!(links[0].segments.len(), 1);
        assert_eq!(links[0].total_length_m, Some(5.0));
        assert!(warnings.is_empty());
    }

    #[test]
    fn test_trace_through_single_panel() {
        let csv = "\
cable_id,a_device,a_port,a_type,b_device,b_port,b_type,connector_a,connector_b,strands,length_m
PATCH-001,leaf-01,p0,interface,pp-rack1,p1,front_port,LcDuplex,LcDuplex,2,1.0
TRUNK-001,pp-rack1,p1,rear_port,spine-01,p0,interface,LcDuplex,LcDuplex,2,10.0
";
        let rows = switch_role_rows(csv);
        let mut warnings = Vec::new();
        let links = trace_links(&rows, &mut warnings).unwrap();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].src_device, "leaf-01");
        assert_eq!(links[0].src_port, "p0");
        assert_eq!(links[0].dst_device, "spine-01");
        assert_eq!(links[0].dst_port, "p0");
        assert_eq!(links[0].segments.len(), 2);
        assert_eq!(links[0].total_length_m, Some(11.0));
        assert!(warnings.is_empty());
    }

    #[test]
    fn test_trace_through_two_panels() {
        let csv = "\
cable_id,a_device,a_port,a_type,b_device,b_port,b_type,connector_a,connector_b,strands,length_m
PATCH-001,leaf-01,p0,interface,pp-rack1,p1,front_port,LcDuplex,LcDuplex,2,1.5
TRUNK-001,pp-rack1,p1,rear_port,pp-rack2,p3,rear_port,LcDuplex,LcDuplex,2,10.0
PATCH-002,pp-rack2,p3,front_port,spine-01,p0,interface,LcDuplex,LcDuplex,2,1.5
";
        let rows = switch_role_rows(csv);
        let mut warnings = Vec::new();
        let links = trace_links(&rows, &mut warnings).unwrap();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].src_device, "leaf-01");
        assert_eq!(links[0].dst_device, "spine-01");
        assert_eq!(links[0].segments.len(), 3);
        assert_eq!(links[0].total_length_m, Some(13.0));
    }

    #[test]
    fn test_trace_dangling_cable() {
        let csv = "\
cable_id,a_device,a_port,a_type,b_device,b_port,b_type,connector_a,connector_b,strands,length_m
PATCH-001,leaf-01,p0,interface,pp-rack1,p1,front_port,LcDuplex,LcDuplex,2,1.0
";
        let rows = switch_role_rows(csv);
        let mut warnings = Vec::new();
        let links = trace_links(&rows, &mut warnings).unwrap();
        // No complete link traced (dangling at panel)
        assert_eq!(links.len(), 0);
        assert!(!warnings.is_empty());
        assert!(warnings[0].contains("dangling"));
    }

    #[test]
    fn test_decommissioned_cables_excluded() {
        let csv = "\
cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,strands,length_m,status
CAB-001,spine-01,p0,leaf-01,p0,Mpo12,Mpo12,12,1.0,active
CAB-002,spine-01,p1,leaf-02,p0,Mpo12,Mpo12,12,1.0,decommissioned
";
        assert!(parse_csv(csv.as_bytes(), &CutSheetOptions::default())
            .err()
            .expect("unauthored lifecycle policy")
            .to_string()
            .contains("row 3"));
        let options = CutSheetOptions {
            decommissioned: Some(DecommissionedRowPolicy::Exclude),
            ..Default::default()
        };
        let (rows, dispositions) = parse_csv(csv.as_bytes(), &options).unwrap();
        assert_eq!(rows.len(), 1); // decommissioned excluded under authored policy
        assert_eq!(rows[0].status, Some(CableStatus::Active));
        assert_eq!(
            dispositions,
            vec![CutSheetDisposition::DecommissionedRow {
                row: 3,
                cable_id: "CAB-002".into()
            }]
        );
    }

    #[test]
    fn test_planned_rows_need_an_authored_policy() {
        let csv = "\
cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,strands,length_m,status
CAB-001,spine-01,p0,leaf-01,p0,Mpo12,Mpo12,12,1.0,Active
CAB-002,spine-01,p1,leaf-02,p0,Mpo12,Mpo12,12,1.0,planned
";
        let error = parse_csv(csv.as_bytes(), &CutSheetOptions::default())
            .err()
            .expect("unauthored planned-row policy")
            .to_string();
        assert!(
            error.contains("row 3") && error.contains("no planned-row policy"),
            "{error}"
        );

        let exclude = CutSheetOptions {
            planned: Some(PlannedRowPolicy::Exclude),
            ..Default::default()
        };
        let (rows, dispositions) = parse_csv(csv.as_bytes(), &exclude).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            dispositions,
            vec![CutSheetDisposition::PlannedRow {
                row: 3,
                cable_id: "CAB-002".into()
            }]
        );

        let include = CutSheetOptions {
            planned: Some(PlannedRowPolicy::Include),
            ..Default::default()
        };
        let (rows, dispositions) = parse_csv(csv.as_bytes(), &include).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].status, Some(CableStatus::Planned));
        assert!(dispositions.is_empty());
    }

    #[test]
    fn status_cells_are_read_in_any_case() {
        assert_eq!(
            CableStatus::from_cell(" ACTIVE "),
            Some(CableStatus::Active)
        );
        assert_eq!(
            CableStatus::from_cell("Pending"),
            Some(CableStatus::Planned)
        );
        assert_eq!(
            CableStatus::from_cell("Removed"),
            Some(CableStatus::Decommissioned)
        );
        assert_eq!(CableStatus::from_cell("retired"), None);
    }

    #[test]
    fn guided_inference_end_to_end_minimal() {
        let csv = "\
cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,length_m
CAB-001,spine-01,p0,leaf-01,p0,Mpo12,Mpo12,5.0
CAB-002,spine-01,p1,leaf-02,p0,Mpo12,Mpo12,5.0
CAB-003,leaf-01,p1,node-01,nic0,Mpo12,Mpo12,2.0
CAB-004,leaf-02,p1,node-02,nic0,Mpo12,Mpo12,2.0
";
        let result = infer_cutsheet(csv.as_bytes(), &CutSheetInferenceOptions::default())
            .unwrap()
            .resolved;

        // 2 switches (spine-01, leaf-01, leaf-02)... but leaf gets classified as switch
        assert_eq!(result.fabric.switches.len(), 3);
        // 2 compute nodes (node-01, node-02)
        assert_eq!(result.fabric.computes.len(), 2);
        // 4 traced links → 4 ConnectionDefs
        assert_eq!(result.fabric.connections.len(), 4);
        // 4 cables × 2 connectors = 8 ConnectorDefs
        assert_eq!(result.fabric.connectors.len(), 8);
        assert!(result
            .fabric
            .connections
            .iter()
            .all(|connection| connection.medium == CableMedium::Fiber));
        assert!(result
            .fabric
            .connectors
            .iter()
            .all(|connector| connector.medium == Some(CableMedium::Fiber)));
        // Physical segment identities are preserved without promoting a
        // particular segment to the logical cable identity.
        assert_eq!(result.fabric.connections[0].cable_name, None);
        assert_eq!(
            result.fabric.connections[0].segment_cable_ids,
            vec!["CAB-001".to_string()]
        );
    }

    #[test]
    fn guided_inference_end_to_end_with_panels() {
        let csv = "\
cable_id,a_device,a_port,a_type,b_device,b_port,b_type,connector_a,connector_b,length_m
PATCH-001,leaf-01,p0,interface,pp-r1,p1,front_port,LcDuplex,LcDuplex,1.0
TRUNK-001,pp-r1,p1,rear_port,pp-r2,p1,rear_port,LcDuplex,LcDuplex,10.0
PATCH-002,pp-r2,p1,front_port,spine-01,p0,interface,LcDuplex,LcDuplex,1.0
";
        let result = infer_cutsheet(csv.as_bytes(), &CutSheetInferenceOptions::default())
            .unwrap()
            .resolved;

        // 1 traced logical link
        assert_eq!(result.fabric.connections.len(), 1);
        let conn = &result.fabric.connections[0];
        assert_ne!(conn.src_path, conn.dst_path);
        assert!(conn.src_path.starts_with("inferred-port:"));
        assert!(conn.dst_path.starts_with("inferred-port:"));
        // Total length: 1.0 + 10.0 + 1.0 = 12.0m = 1200cm
        assert_eq!(conn.length_nm, Some(crate::Length::from_cm(1200).unwrap()));
        assert_eq!(conn.cable_name, None);
        assert_eq!(
            conn.segment_cable_ids,
            vec!["PATCH-001", "TRUNK-001", "PATCH-002"]
        );

        // 2 panels (pp-r1, pp-r2)
        assert_eq!(result.fabric.panels.len(), 2);

        // 3 cables × 2 connectors = 6 ConnectorDefs
        assert_eq!(result.fabric.connectors.len(), 6);

        // Segment index maps all 3 segment IDs to the logical link
        assert!(result.segment_to_logical.contains_key("PATCH-001"));
        assert!(result.segment_to_logical.contains_key("TRUNK-001"));
        assert!(result.segment_to_logical.contains_key("PATCH-002"));
        assert_eq!(
            result.segment_to_logical["PATCH-001"],
            result.segment_to_logical["TRUNK-001"]
        );
    }

    #[test]
    fn exact_import_preserves_physical_segment_identity_for_failure_selection() {
        let csv = "\
cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,strands,length_m
MY-CABLE-42,spine-01,spine/port0,leaf-01,leaf/port0,Mpo8,Mpo8,8,3.0
";
        let options = CutSheetOptions {
            device_rules: vec![
                DeviceRule {
                    pattern: "spine-01".into(),
                    role: DeviceRuleRole::Switch {
                        tier: "spine".into(),
                    },
                    rack: "rack-a".into(),
                    row: "row-a".into(),
                },
                DeviceRule {
                    pattern: "leaf-01".into(),
                    role: DeviceRuleRole::Switch {
                        tier: "leaf".into(),
                    },
                    rack: "rack-b".into(),
                    row: "row-a".into(),
                },
            ],
            medium: Some(CableMedium::Fiber),
            ..Default::default()
        };
        let result = parse_cutsheet(csv.as_bytes(), &options).unwrap();
        assert_eq!(result.fabric.connections.len(), 1);
        assert_eq!(result.fabric.connections[0].cable_name, None);
        assert_eq!(
            result.fabric.connections[0].segment_cable_ids,
            vec!["MY-CABLE-42".to_string()]
        );
    }

    #[test]
    fn exact_import_accepts_seven_and_twenty_nine_centimeter_decimals() {
        let csv = "\
cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,length_m
CABLE-07,leaf-a,p0,compute-a,p0,LcDuplex,LcDuplex,0.07
CABLE-29,leaf-b,p0,compute-b,p0,LcDuplex,LcDuplex,0.29
";
        let result = infer_cutsheet(csv.as_bytes(), &CutSheetInferenceOptions::default())
            .expect("infer exact centimeter cut sheet")
            .resolved;
        assert_eq!(
            result
                .fabric
                .connections
                .iter()
                .map(|connection| connection.length_nm)
                .collect::<std::collections::BTreeSet<_>>(),
            [7, 29].into_iter().map(crate::Length::from_cm).collect(),
        );
    }

    // ---- Field mapping tests ----

    #[test]
    fn test_field_mapping_from_pairs() {
        let mapping =
            FieldMapping::from_pairs(&["origin_switch=a_device", "dest_switch=b_device"]).unwrap();
        assert_eq!(mapping.field_map["origin_switch"], "a_device");
        assert_eq!(mapping.field_map["dest_switch"], "b_device");
    }

    #[test]
    fn test_field_mapping_rejects_unknown_canonical() {
        let result = FieldMapping::from_pairs(&["foo=not_a_real_field"]);
        assert!(result.is_err());
        let msg = format!("{}", result.unwrap_err());
        assert!(msg.contains("unknown canonical field"));
    }

    #[test]
    fn test_field_mapping_resolve_overrides_builtin() {
        let mut mapping = FieldMapping::new();
        // "id" normally maps to "cable_id" via built-in rules.
        // Override it to map to "bundle" instead.
        mapping.add("id", "bundle");
        assert_eq!(mapping.resolve("id"), "bundle");
        // But "cable_id" still works via built-in since it's not overridden
        assert_eq!(mapping.resolve("cable_id"), "cable_id");
    }

    #[test]
    fn test_field_mapping_case_insensitive() {
        let mut mapping = FieldMapping::new();
        mapping.add("origin_switch", "a_device");
        // Lookup with different casing should still match after normalization
        assert_eq!(mapping.resolve("Origin_Switch"), "a_device");
        assert_eq!(mapping.resolve("ORIGIN_SWITCH"), "a_device");
    }

    #[test]
    fn test_field_mapping_from_json() {
        let json = r#"{"field_map": {
  "circuit_id": "cable_id",
  "origin": "a_device",
  "origin_port": "a_port",
  "destination": "b_device",
  "destination_port": "b_port"
}}"#;
        let mapping = FieldMapping::from_json(json).unwrap();
        assert_eq!(mapping.field_map.len(), 5);
        assert_eq!(mapping.field_map["circuit_id"], "cable_id");
        assert_eq!(mapping.field_map["destination"], "b_device");
    }

    #[test]
    fn test_field_mapping_from_json_file_and_rejects_yaml() {
        let dir = tempfile::tempdir().unwrap();
        let json_path = dir.path().join("map.json");
        std::fs::write(&json_path, r#"{"field_map": {"circuit_id": "cable_id"}}"#).unwrap();
        let mapping = FieldMapping::from_json_file(&json_path).unwrap();
        assert_eq!(mapping.field_map["circuit_id"], "cable_id");

        let yaml_path = dir.path().join("map.yaml");
        std::fs::write(&yaml_path, "field_map:\n  circuit_id: cable_id\n").unwrap();
        assert!(FieldMapping::from_json_file(&yaml_path).is_err());
    }

    /// RT-ARCH-974: a cut sheet states the connector of each end; the single column is refused
    /// by name, however it is spelled or mapped, and never read.
    #[test]
    fn a_cut_sheet_with_one_connector_column_is_refused_by_name() {
        for header in [
            "connector_type",
            "Connector Type",
            "media_type",
            "cable_connector",
        ] {
            let csv = format!(
                "cable_id,a_device,a_port,b_device,b_port,{header},strands,length_m\n\
                 c1,s1,p1,l1,p1,Mpo12,12,1.0\n"
            );
            let error = infer_cutsheet(csv.as_bytes(), &CutSheetInferenceOptions::default())
                .err()
                .expect("one connector column is refused");
            assert!(
                error.to_string().contains(CUT_SHEET_ONE_CONNECTOR),
                "{header}: {error}"
            );
        }
        let mut mapping = FieldMapping::new();
        mapping.add("media", "connector_type");
        let options = CutSheetInferenceOptions {
            exact: CutSheetOptions {
                field_mapping: mapping,
                ..Default::default()
            },
            ..Default::default()
        };
        let csv = "cable_id,a_device,a_port,b_device,b_port,media\nc1,s1,p1,l1,p1,Mpo12\n";
        let error = infer_cutsheet(csv.as_bytes(), &options).err().unwrap();
        assert!(
            error.to_string().contains(CUT_SHEET_ONE_CONNECTOR),
            "{error}"
        );
    }

    /// The customer spellings of the per-end columns resolve to the two fields, each end to its
    /// own, and no spelling resolves to both.
    #[test]
    fn the_per_end_connector_spellings_resolve_to_one_end_each() {
        let mapping = FieldMapping::new();
        for a in [
            "connector_a",
            "A Connector",
            "a-side-connector",
            "side_a_connector",
            "connector_type_a",
            "a_connector_type",
            "source_connector",
            "src_connector",
        ] {
            assert_eq!(mapping.resolve(a), "connector_a", "{a}");
        }
        for b in [
            "connector_b",
            "B Connector",
            "b-side-connector",
            "side_b_connector",
            "connector_type_b",
            "b_connector_type",
            "dest_connector",
            "dst_connector",
            "destination_connector",
        ] {
            assert_eq!(mapping.resolve(b), "connector_b", "{b}");
        }
    }

    /// A row whose two ends state different connectors is refused by name: the importer builds
    /// one connector per cable segment and does not lose one of the two.
    #[test]
    fn a_cut_sheet_row_with_two_different_ends_is_refused_by_name() {
        let csv =
            "cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,strands,length_m\n\
                   c1,s1,p1,l1,p1,Mpo12,LcDuplex,12,1.0\n";
        let error = infer_cutsheet(csv.as_bytes(), &CutSheetInferenceOptions::default())
            .err()
            .expect("different ends are refused");
        assert!(
            error
                .to_string()
                .contains("row 2: connector_a 'Mpo12' differs from connector_b 'LcDuplex'"),
            "{error}"
        );
    }

    #[test]
    fn test_field_mapping_end_to_end_custom_csv() {
        // CSV with completely custom column names
        let csv = "\
circuit_id,origin,origin_port,destination,destination_port,origin_media,destination_media
CKT-001,spine-01,p0,leaf-01,p48,Mpo12,Mpo12
CKT-002,spine-01,p1,leaf-02,p48,Mpo12,Mpo12
CKT-003,leaf-01,p0,node-01,nic0,Mpo12,Mpo12
";
        let mut mapping = FieldMapping::new();
        mapping.add("circuit_id", "cable_id");
        mapping.add("origin", "a_device");
        mapping.add("origin_port", "a_port");
        mapping.add("destination", "b_device");
        mapping.add("destination_port", "b_port");
        mapping.add("origin_media", "connector_a");
        mapping.add("destination_media", "connector_b");

        let options = CutSheetInferenceOptions {
            exact: CutSheetOptions {
                field_mapping: mapping,
                ..Default::default()
            },
            ..Default::default()
        };
        let result = infer_cutsheet(csv.as_bytes(), &options).unwrap().resolved;
        assert_eq!(result.fabric.connections.len(), 3);
        assert_eq!(
            result.fabric.connections[0].segment_cable_ids,
            vec!["CKT-001".to_string()]
        );
        // Verify devices were discovered correctly
        assert_eq!(result.fabric.switches.len(), 3); // spine-01, leaf-01, leaf-02
        assert_eq!(result.fabric.computes.len(), 1); // node-01
    }

    // ---- PHY-1 regression: disambiguated through-panel ids must not be
    // reinterpreted by ConnectorId::parse's structured panel-face grammar ----

    #[test]
    fn through_panel_disambiguated_ids_are_opaque_not_panel_face() {
        use crate::connector_id::ConnectorId;

        // Canary: demonstrates the exact grammar collision PHY-1 was about.
        // A dot-suffixed disambiguator on an already `.p{N}`-shaped base id
        // *is* silently reinterpreted by `ConnectorId::parse` as a
        // structured panel-face id — with a bogus panel_path of `c.pp-1`,
        // a path that never matches any real `PatchPanelDef.id`. This
        // assertion isn't testing our fix; it's proving the collision this
        // fix avoids is real, so a future change to the suffix can't
        // silently reintroduce it without this canary also flagging it.
        match ConnectorId::parse("c.pp-1.p1.front") {
            ConnectorId::PanelFace(face) => {
                assert_eq!(
                    face.panel_path, "c.pp-1",
                    "canary's bogus panel_path shape changed"
                );
            }
            other => panic!(
                "canary assumption broken: 'c.pp-1.p1.front' no longer parses as PanelFace \
                 ({:?}) — re-check whether the grammar collision this test guards against \
                 still exists before touching the disambiguation suffix",
                other
            ),
        }

        // The actual fix: `~front`/`~rear` cannot be stripped by
        // `strip_suffix(".front")`/`strip_suffix(".back")` (the character
        // immediately before `front`/`rear` is `~`, not `.`), so both must
        // remain exact `Opaque` identities without lossy hashing.
        let front_id = ConnectorId::parse("c.pp-1.p1~front");
        let rear_id = ConnectorId::parse("c.pp-1.p1~rear");
        assert!(
            matches!(&front_id, ConnectorId::Opaque(value) if value.as_ref() == "c.pp-1.p1~front"),
            "expected exact opaque identity, got {:?}",
            front_id
        );
        assert!(
            matches!(&rear_id, ConnectorId::Opaque(value) if value.as_ref() == "c.pp-1.p1~rear"),
            "expected exact opaque identity, got {:?}",
            rear_id
        );

        // End-to-end: pp-1's `p1` position is genuinely referenced from
        // both sides (front by a patch row, rear by a trunk row), which is
        // exactly the case that triggers the `~front`/`~rear` disambiguator
        // in `parse_cutsheet`. None of the resulting connectors should ever
        // be the structured `PanelFace` variant — cut-sheet-derived panel
        // connectors always use the opaque `c.<device>.<port>[~side]` form,
        // disambiguated or not.
        let csv = "\
cable_id,a_device,a_port,a_type,b_device,b_port,b_type,connector_a,connector_b,length_m
PATCH-001,leaf-01,p0,interface,pp-1,p1,front_port,LcDuplex,LcDuplex,1.0
TRUNK-001,pp-1,p1,rear_port,pp-2,p1,rear_port,LcDuplex,LcDuplex,10.0
PATCH-002,pp-2,p1,front_port,spine-01,p0,interface,LcDuplex,LcDuplex,1.0
";
        let result = infer_cutsheet(csv.as_bytes(), &CutSheetInferenceOptions::default())
            .unwrap()
            .resolved;
        assert_eq!(result.fabric.connectors.len(), 6);
        for c in &result.fabric.connectors {
            assert!(
                matches!(c.id, ConnectorId::Opaque(_)),
                "cut-sheet connector id {:?} must remain exact Opaque, not PanelFace",
                c.id
            );
        }
    }
}

use regex::Regex;
pub fn compile_pattern(pattern: &str) -> Result<Regex> {
    if let Some(raw) = pattern.strip_prefix("regex:") {
        Regex::new(raw).map_err(|e| TierError::Parse(format!("invalid regex pattern: {e}")))
    } else {
        let mut regex_str = String::from("^");
        let mut rest = pattern;
        while let Some(open) = rest.find('{') {
            // Escape literal prefix
            regex_str.push_str(&regex::escape(&rest[..open]));
            rest = &rest[open + 1..];
            let close = rest
                .find('}')
                .ok_or_else(|| TierError::Parse(format!("unclosed '{{' in pattern: {pattern}")))?;
            let name = &rest[..close];
            regex_str.push_str(&format!("(?P<{name}>[A-Za-z0-9_]+)"));
            rest = &rest[close + 1..];
        }
        // Escape remaining literal suffix
        regex_str.push_str(&regex::escape(rest));
        regex_str.push('$');
        Regex::new(&regex_str).map_err(|e| TierError::Parse(format!("pattern compile error: {e}")))
    }
}

/// Role a [`DeviceRule`] assigns. A switch keeps its tier name whatever it is
/// (even `"compute"`); only [`DeviceRuleRole::Compute`] makes a host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceRuleRole {
    /// A compute host.
    Compute,
    /// A switch in the named tier.
    Switch {
        /// Tier name (a `fabric.tiers[].name`).
        tier: String,
    },
}

/// A rule mapping device names to hierarchy positions.
///
/// Pattern uses simple `{name}` captures (e.g., `"LEAF-R{row}-{id}"`)
/// or `regex:` prefix for raw regex with named groups.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceRule {
    /// Pattern to match device names.
    pub pattern: String,
    /// Typed role of matching devices: compute, or a switch in a named tier.
    pub role: DeviceRuleRole,
    /// Template for rack grouping key (e.g., `"LEAF-R{row}"`).
    pub rack: String,
    /// Template for row grouping key (e.g., `"ROW-{row}"`).
    pub row: String,
}

#[cfg(test)]
mod json_metadata_tests {
    use super::*;

    #[test]
    fn json_device_metadata_reads_v1_preserves_authored_order_and_rejects_other_formats() {
        assert_eq!(CUTSHEET_DEVICES_FORMAT, "computwin.cutsheet-devices/v1");
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("devices.json");
        let current = r#"{"format":"computwin.cutsheet-devices/v1","switch_tiers":["leaf","spine"],"devices":[]}"#;
        std::fs::write(&path, current).unwrap();
        assert_eq!(
            apply_device_metadata(&mut BTreeMap::new(), &path).unwrap(),
            Some(vec!["leaf".to_string(), "spine".to_string()])
        );
        for other in [
            "computwin.cutsheet-devices/v2",
            "computwin.cutsheet-devices/v0",
            "racktwin.cutsheet-devices/v1",
            "",
        ] {
            std::fs::write(
                &path,
                current.replace("computwin.cutsheet-devices/v1", other),
            )
            .unwrap();
            let error = apply_device_metadata(&mut BTreeMap::new(), &path)
                .expect_err("another format must be rejected");
            assert_eq!(
                error.to_string(),
                format!(
                    "cut-sheet error: unsupported device metadata format: found {other}, \
                     accepted computwin.cutsheet-devices/v1"
                )
            );
        }
        for input in [
            current.replace("\"format\":\"computwin.cutsheet-devices/v1\",", ""),
            "format: computwin.cutsheet-devices/v1\ndevices: []\n".into(),
        ] {
            std::fs::write(&path, &input).unwrap();
            assert!(
                apply_device_metadata(&mut BTreeMap::new(), &path).is_err(),
                "{input}"
            );
        }
    }

    /// XIAO w3 (RT-ARCH-771): an unknown device type names the valid ones.
    #[test]
    fn unknown_device_type_lists_the_valid_types() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("devices.json");
        std::fs::write(
            &path,
            r#"{"format":"computwin.cutsheet-devices/v1","devices":[{"name":"xiao-0","type":"host"}]}"#,
        )
        .unwrap();
        let message = apply_device_metadata(&mut BTreeMap::new(), &path)
            .expect_err("unknown type")
            .to_string();
        assert!(
            message.contains("device metadata 'xiao-0' has unknown type 'host'")
                && message.contains("expected compute, switch (with a tier) or patch_panel"),
            "{message}"
        );
    }

    /// XIAO w2 (RT-ARCH-771): `cable_assembly_schedule.csv` lists one row per
    /// assembly terminal, not port-to-port cables, so it is refused with a
    /// pointer to the cable schedule that lists every mated leg.
    #[test]
    fn cable_assembly_schedule_points_to_the_cable_schedule() {
        let csv = "assembly_id,part_number,length_m,terminal,role,connector_type,positions,termination,device,port,strands_to_common\n\
                   trunk,p,0.6,a,common,QsfpDd,16,mated,leaf,leaf/p8,16\n";
        let error = parse_cutsheet(csv.as_bytes(), &CutSheetOptions::default())
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("cable_assembly_schedule.csv"), "{error}");
        assert!(error.contains("cable_schedule.csv"), "{error}");
        assert!(
            !error.contains("does not map to a canonical field"),
            "{error}"
        );
    }
}
