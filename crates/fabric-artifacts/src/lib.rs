//! Validated construction artifact emitters.
//!
//! This crate is the first L3 egress slice for the trust architecture: public
//! artifact functions accept trusted witnesses instead of bare IRs.

mod artifact_set;
mod bom;
mod labels;
mod manufacturing;
mod natural_key;
mod schedule;
mod spill;
mod term_receipt;
mod term_validated_bom;
pub use bom::{
    bom_csv_bytes, connector_profile, term_bom_lines, term_part_items, BomLine, TermCables,
    TermParts,
};
pub use manufacturing::{
    add_manufacturing_files, import_manufacturing_set, ImportedTermModel, PanelRecord, PartRecord,
    TermManufacturingFacts, TermManufacturingProducer, MANUFACTURING_CABLE_SCHEDULE_SCHEMA_KIND,
    MANUFACTURING_COMPANION_FORMAT, MANUFACTURING_NATIVE_MODEL_INTEGRITY_SCHEMA_KIND,
    MANUFACTURING_NATIVE_MODEL_SCHEMA_KIND, MANUFACTURING_PROJECTION_NAMES,
};
pub use schedule::{length_text, CableLabelCodes, LabelsWriter, ScheduleRow, ScheduleWriter};
pub use term_receipt::{TermUpstream, MODEL_SEALED_OBLIGATION, MODEL_SEAL_VALIDATOR};
pub use term_validated_bom::ValidatedBomRows;

pub use artifact_set::{
    drift_classification_digest, generate_artifact_set, prepare_artifact_set,
    reconcile_plan_digest, upstream_receipt_digest, verify_artifact_set, ArtifactSetExpectations,
    ArtifactSetOutcome, ArtifactSetRequest, CallerArtifactFile, PanelSheetRow, PreparedArtifactSet,
    PricingInput, StaleArtifactSet, StaleInput, StreamedFile, TermSetBuilder, VerifiedArtifact,
    VerifiedArtifactSet, WorkOrderInputs, ARTIFACT_OPTIONS_INPUT_KIND,
    ARTIFACT_RELATIVE_PATH_ENCODING, ARTIFACT_SET_MANIFEST_FORMAT, ARTIFACT_SET_MANIFEST_NAME,
    BOM_SCHEMA_KIND, CABLE_ASSEMBLY_SCHEDULE_SCHEMA_KIND, CABLE_LABELS_SCHEMA_KIND,
    CABLE_SCHEDULE_SCHEMA_KIND, CALLER_RENDERED_FILE_INPUT_KIND, COSTED_BOM_SCHEMA_KIND,
    CURRENCY_SEMANTICS_INPUT_KIND, DRIFT_CLASSIFICATION_INPUT_KIND, EGRESS_AUTHORITY_SCHEMA_KIND,
    PANEL_FACE_SHEET_SCHEMA_KIND, PRICE_CATALOG_INPUT_KIND, PRODUCER_VERSION,
    VALIDATED_MATERIALIZED_BOM_SCHEMA_KIND, WORK_ORDERS_NOT_WRITTEN_NO_DIFFS,
    WORK_ORDERS_NOT_WRITTEN_NO_PLAN, WORK_ORDERS_SCHEMA_KIND,
};
pub use fabric_model::money::{CurrencyCode, Money, MoneyError};

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use fabric_model::connector_id::{ConnectorId, PanelSide};
use fabric_model::materialized::{MvCable, MvConnector, PanelPortIndexing};
use fabric_model::schema::NodeKind;
use fabric_model::{MaterializedView, PartSpec};
use fabric_reconcile::delta::{
    classify_drift_lifecycle_against_expected, drift_key, drift_lifecycle_delta,
    DriftLifecycleClassification, StructuralDelta,
};
use fabric_reconcile::receipt::ValidatedReconcilePlan;
use fabric_reconcile::{Diff, DiffSummary, ReconcilePlan};
use fabric_trust::Validated;
use sha2::{Digest, Sha256};

pub const MATERIALIZED_BOM_RECEIPT_FORMAT: &str = "computwin.artifact-receipt.v1";
const PANEL_FACE_SHEET_FILENAME_PREFIX: &str = "panel-id-v1-sha256-";
const PANEL_FACE_SHEET_FILENAME_DOMAIN: &[u8] = b"computwin.panel-face-sheet-filename.v1\0";
const PANEL_FACE_SHEET_MANIFEST_FORMAT: &str = "computwin.panel-face-sheet-manifest.v1";
const PANEL_FACE_SHEET_FILENAME_ENCODING: &str = "computwin.panel-face-sheet-filename.v1";
const PANEL_FACE_SHEET_MANIFEST_NAME: &str = "manifest.v1.json";

/// Reject a prior validated BOM receipt whose `receipt_format` is not the one accepted format.
fn admit_receipt_format(receipt: &serde_json::Value) -> Result<()> {
    artifact_set::admit(
        "validated BOM receipt",
        receipt["receipt_format"].as_str().unwrap_or(""),
        MATERIALIZED_BOM_RECEIPT_FORMAT,
    )
}

/// Trusted materialized-view witness accepted by validated egress emitters.
pub type ValidatedMaterializedView = Validated<MaterializedView>;

/// Summary of a validated costed BOM generation.
#[derive(Debug, Clone)]
pub struct CostedBomSummary {
    /// Path to the generated `costed_bom.csv`.
    pub path: PathBuf,
    /// Exact priced subtotal per resolved currency code. It is a grand total
    /// only when `unpriced_count` is 0.
    pub totals: BTreeMap<String, Money>,
    /// Count of BOM lines that had no resolvable price; excluded from totals.
    pub unpriced_count: usize,
    /// Count of BOM lines (item rows), priced or not.
    pub line_count: usize,
}

/// Result of resolving a BOM line item against a pricing source.
#[derive(Debug, Clone)]
pub struct ResolvedCost {
    pub part_key: Option<String>,
    pub part_number: Option<String>,
    /// Exact unit price; its currency must equal `currency`.
    pub unit_price: Option<Money>,
    pub currency: String,
}

/// Options for construction-artifact generation from validated evidence.
#[derive(Debug, Clone)]
pub struct ArtifactOptions {
    pub cable_schedule: bool,
    pub bom: bool,
    pub labels: bool,
    pub face_sheets: bool,
    pub work_orders: bool,
}

impl Default for ArtifactOptions {
    fn default() -> Self {
        Self {
            cable_schedule: true,
            bom: true,
            labels: true,
            face_sheets: true,
            work_orders: false,
        }
    }
}

/// Generate all requested artifacts from a trusted materialized view.
pub fn generate_artifacts(
    view: &ValidatedMaterializedView,
    plan: Option<&ValidatedReconcilePlan>,
    output: &Path,
    options: &ArtifactOptions,
) -> Result<Vec<PathBuf>> {
    generate_artifacts_inner(view, plan, None, output, options)
}

/// Generate artifacts whose work orders are labeled against the HEAD-desired
/// change: drift that change explains is issued as `planned_change` work
/// (RT-ARCH-767), never removed.
pub fn generate_artifacts_with_drift_classification(
    view: &ValidatedMaterializedView,
    plan: Option<&ValidatedReconcilePlan>,
    classification: Option<&PlannedChangeClassification>,
    output: &Path,
    options: &ArtifactOptions,
) -> Result<Vec<PathBuf>> {
    generate_artifacts_inner(view, plan, classification, output, options)
}

/// A cable's length in meters, or `unknown (<reason>)` for an authored
/// unknown length (RT-ARCH-794); never a number standing in for it.
fn cable_length_text(cable: &fabric_model::materialized::MvCable) -> String {
    match (cable.length_m, &cable.length_unknown) {
        (Some(length), _) => length.to_string(),
        (None, Some(reason)) => format!("unknown ({reason})"),
        (None, None) => "unknown".to_string(),
    }
}

fn generate_artifacts_inner(
    view: &ValidatedMaterializedView,
    plan: Option<&ValidatedReconcilePlan>,
    classification: Option<&PlannedChangeClassification>,
    output: &Path,
    options: &ArtifactOptions,
) -> Result<Vec<PathBuf>> {
    // RT-ARCH-038: every set-level generation renders all bytes first and
    // commits them under one versioned manifest.
    Ok(generate_artifact_set(
        ArtifactSetRequest {
            view,
            plan,
            classification,
            options,
            pricing: None,
            caller_files: Vec::new(),
        },
        output,
    )?
    .paths)
}

/// One emission's validated input (RT-ARCH-762): the view, its
/// [`ArtifactFacts`], validated exactly once here, and its BOM enumeration,
/// built at first use so errors surface in the order the writers run. Every
/// writer of a set, or of one standalone artifact, shares one input.
pub(crate) struct ArtifactInput<'a> {
    view: &'a ValidatedMaterializedView,
    facts: ArtifactFacts<'a>,
    bom_instances: std::cell::OnceCell<Vec<bom::BomInstance>>,
    bom_lines: std::cell::OnceCell<Vec<BomLine>>,
}

impl<'a> ArtifactInput<'a> {
    pub(crate) fn new(view: &'a ValidatedMaterializedView) -> Result<Self> {
        Ok(Self {
            view,
            facts: ArtifactFacts::validate(view.get())?,
            bom_instances: std::cell::OnceCell::new(),
            bom_lines: std::cell::OnceCell::new(),
        })
    }

    fn bom_instances(&self) -> Result<&[bom::BomInstance]> {
        if let Some(instances) = self.bom_instances.get() {
            return Ok(instances);
        }
        let built = bom::bom_instances(self.view.get(), &self.facts)?;
        Ok(self.bom_instances.get_or_init(|| built))
    }

    fn bom_lines(&self) -> Result<&[BomLine]> {
        if let Some(lines) = self.bom_lines.get() {
            return Ok(lines);
        }
        let built = bom::bom_lines(self.bom_instances()?)?;
        Ok(self.bom_lines.get_or_init(|| built))
    }
}

/// Write one standalone artifact file. Standalone family emitters are
/// library building blocks; only [`generate_artifact_set`] produces a
/// manifest-bound, verifiable set.
fn write_standalone_artifact(output: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf> {
    std::fs::create_dir_all(output)
        .with_context(|| format!("Failed to create {}", output.display()))?;
    let path = output.join(name);
    std::fs::write(&path, bytes).with_context(|| format!("Failed to create {}", path.display()))?;
    Ok(path)
}

/// Generate a cable schedule CSV from a validated materialized view.
///
/// RT-ARCH-037: the schedule is the projection-only artifact
/// [`CABLE_SCHEDULE_SCHEMA_KIND`]; it is not an exact-import source.
pub fn generate_validated_cable_schedule(
    view: &ValidatedMaterializedView,
    output: &Path,
) -> Result<PathBuf> {
    let bytes = cable_schedule_bytes(&ArtifactInput::new(view)?)?;
    write_standalone_artifact(output, "cable_schedule.csv", &bytes)
}

/// The checked connector catalog the validated chain of `input` was proven against: the design's
/// own catalog (RT-ARCH-740), bound when its FabricDef root was admitted.
fn bound_catalog<'a>(
    input: &'a ArtifactInput<'_>,
) -> Result<&'a fabric_model::connector_geometry::CheckedConnectorCatalog> {
    input
        .view
        .connector_catalog()
        .context("artifact egress requires the connector catalog its validated chain bound")
}

fn cable_schedule_bytes(input: &ArtifactInput<'_>) -> Result<Vec<u8>> {
    let view = input.view;
    if let Some((owner, _)) = view.get().binary_cable_position_maps.first_key_value() {
        anyhow::bail!("binary cable {owner}: cable schedule/cut-sheet export cannot preserve the authored position map; an exact versioned companion is required");
    }
    cable_schedule_projection_bytes(input, false)
}

// Only the source-validated full-set wrapper may enable the marked projection.
fn cable_schedule_projection_bytes(
    input: &ArtifactInput<'_>,
    manufacturing: bool,
) -> Result<Vec<u8>> {
    let view = input.view.get();
    let facts = &input.facts;
    let codes = view_label_codes(view)?;
    let mut wtr = csv::Writer::from_writer(Vec::new());
    let mut header = vec![
        if manufacturing {
            "manufactured_cable_id"
        } else {
            "cable_id"
        },
        "a_device",
        "a_port",
        "b_device",
        "b_port",
        "connector_a",
        "connector_b",
        "strands",
        "length_m",
        // RT-ARCH-757 projection additions. The cut-sheet reader
        // recognizes the label and rack columns by this shared list.
        "medium",
    ];
    header.extend(fabric_model::cutsheet::CABLE_SCHEDULE_PROJECTION_ONLY_COLUMNS);
    if manufacturing {
        header.push("computwin_manufacturing_companion");
    }
    wtr.write_record(header)?;

    // The rows are in natural path order of the cable's public identity (RT-ARCH-1035), the
    // order every track and every reader names instances in.
    let mut cables: Vec<&MvCable> = view.cables.iter().collect();
    cables.sort_by(|a, b| {
        fabric_model::path_order::compare_paths(public_cable_id(a), public_cable_id(b))
    });
    for cable in cables {
        let a = facts.cable_endpoint(view, &cable.connector_a)?;
        let b = facts.cable_endpoint(view, &cable.connector_b)?;
        // The connector of each end (RT-ARCH-974), as the bill of materials names them.
        let connector_a = facts.connector_type(view, &cable.connector_a)?;
        let connector_b = facts.connector_type(view, &cable.connector_b)?;
        let cable_id = public_cable_id(cable);
        let strand_count = cable.strand_count.to_string();
        let length = cable_length_text(cable);
        let medium = cable.medium.to_string();
        let code = label_code(&codes, labels::LabelSubject::Cable, cable_id)?;
        let a_label = labels::label(code, "A")?;
        let b_label = labels::label(code, "B")?;
        let (a_rack, a_u) = a.location(view);
        let (b_rack, b_u) = b.location(view);
        let (a_faceplate, b_faceplate) = (a.faceplate_label(view), b.faceplate_label(view));
        let mut row = vec![
            cable_id,
            a.device,
            a.port.as_ref(),
            b.device,
            b.port.as_ref(),
            connector_a,
            connector_b,
            &strand_count,
            &length,
            &medium,
            &a_label,
            &b_label,
            &a_rack,
            &a_u,
            &b_rack,
            &b_u,
            a_faceplate,
            b_faceplate,
        ];
        if manufacturing {
            row.push(manufacturing::COMPANION_FORMAT);
        }
        wtr.write_record(row)?;
    }
    for leg in assembly_leg_rows(view, &facts, &codes, bound_catalog(input)?)? {
        let mut row: Vec<&str> = leg.iter().map(String::as_str).collect();
        if manufacturing {
            row.push(manufacturing::COMPANION_FORMAT);
        }
        wtr.write_record(row)?;
    }

    wtr.into_inner()
        .context("Failed to finalize cable schedule bytes")
}

/// One cable-schedule row per active leg of a passive cable assembly whose two
/// ends are both mated (XIAO retest of RT-ARCH-767). A trunk or harness leg is
/// a port-to-port link of the design, so a cut-sheet built from the schedule
/// must list it; the assembly itself stays one identity in
/// `cable_assembly_schedule.csv`, the labels and the BOM.
///
/// The row's `cable_id` is `<assembly>#<terminal>.<pair>-<terminal>.<pair>`
/// (unique per leg); its ends are the two terminals' lane ports, its
/// connector and `strands` those of the narrower terminal (a fanout's branch
/// end, which carries only this leg), and its labels the two terminals'
/// assembly labels. Legs to an
/// unmated, unterminated or spliced end, and the members of a membership
/// assembly (already binary rows), are not listed.
fn assembly_leg_rows(
    view: &MaterializedView,
    facts: &ArtifactFacts<'_>,
    codes: &BTreeMap<(labels::LabelSubject, String), String>,
    catalog: &fabric_model::connector_geometry::CheckedConnectorCatalog,
) -> Result<Vec<[String; 18]>> {
    let mut rows = Vec::new();
    for assembly in &view.cable_assemblies {
        let legs = assembly
            .active_legs(catalog)
            .map_err(|error| anyhow::anyhow!("cable schedule: {error}"))?;
        let code = label_code(codes, labels::LabelSubject::Assembly, &assembly.id)?;
        rows.extend(assembly_leg_schedule(
            assembly,
            &legs,
            |order| labels::label(code, &order.to_string()),
            |bind, lane| {
                let port = if facts.panel_port_owners.contains_key(bind) {
                    bind
                } else {
                    lane
                };
                let end = facts.assembly_endpoint(view, port)?;
                let (rack, u) = end.location(view);
                let faceplate = end.faceplate_label(view).to_owned();
                Ok(AssemblyPort {
                    device: end.device.to_owned(),
                    port: end.port.into_owned(),
                    rack,
                    u,
                    faceplate,
                })
            },
        )?);
    }
    Ok(rows)
}

/// The identity and installation fields printed for one mated end of a cable assembly.
#[derive(Default)]
pub struct AssemblyPort {
    pub device: String,
    pub port: String,
    pub rack: String,
    pub u: String,
    pub faceplate: String,
}

/// The cable schedule rows for the active legs of one placed assembly.
pub fn assembly_leg_schedule(
    assembly: &fabric_model::cable_assembly::CableAssemblyDef,
    legs: &[fabric_model::cable_assembly::AssemblyLeg],
    label: impl Fn(usize) -> Result<String>,
    endpoint: impl Fn(&str, &str) -> Result<AssemblyPort>,
) -> Result<Vec<[String; 18]>> {
    use fabric_model::cable_assembly::AssemblyTermination as T;
    let mut rows = Vec::new();
    let terminal = |id: &str| {
        assembly
            .terminals
            .iter()
            .enumerate()
            .find(|(_, terminal)| terminal.id == id)
            .ok_or_else(|| anyhow::anyhow!("cable assembly {} has no terminal {id}", assembly.id))
    };
    let length = assembly
        .length_nm
        .map(|length| length.in_unit(fabric_model::LengthUnit::Meters))
        .unwrap_or_default();
    for leg in legs {
        let mut ends = Vec::with_capacity(2);
        for (terminal_id, pair) in [
            (leg.from_terminal.as_str(), leg.from_pair),
            (leg.to_terminal.as_str(), leg.to_pair),
        ] {
            let (order, terminal) = terminal(terminal_id)?;
            let T::Mated {
                bind_port,
                lane_ports,
            } = &terminal.termination
            else {
                break;
            };
            let lane_port = lane_ports.get(pair).ok_or_else(|| {
                anyhow::anyhow!(
                    "cable assembly {} terminal {terminal_id} has no lane port for pair {pair}",
                    assembly.id
                )
            })?;
            let endpoint = endpoint(bind_port, lane_port)?;
            ends.push((
                terminal,
                endpoint.device,
                endpoint.port,
                label(order + 1)?,
                endpoint.rack,
                endpoint.u,
                endpoint.faceplate,
            ));
        }
        let [a, b] = ends.as_slice() else {
            continue;
        };
        // The narrower end is the leg's own connector (a fanout's branch).
        // With equal widths both ends are one shared multi-lane connector,
        // and the row prints it with its full position count: cut-sheet
        // import requires strands to equal the connector's catalog
        // positions, so the leg's own strand count would not round-trip.
        let own = if b.0.positions < a.0.positions {
            b.0
        } else {
            a.0
        };
        rows.push([
            format!(
                "{}#{}.{}-{}.{}",
                assembly.id, leg.from_terminal, leg.from_pair, leg.to_terminal, leg.to_pair
            ),
            a.1.clone(),
            a.2.clone(),
            b.1.clone(),
            b.2.clone(),
            // A leg is a port-to-port row of lane ports: both ends print the leg's own
            // connector, which is what the cut-sheet importer reads (RT-ARCH-974).
            own.connector_type.clone().unwrap_or_default(),
            own.connector_type.clone().unwrap_or_default(),
            own.positions.to_string(),
            length.clone(),
            assembly.medium.to_string(),
            a.3.clone(),
            b.3.clone(),
            a.4.clone(),
            a.5.clone(),
            b.4.clone(),
            b.5.clone(),
            a.6.clone(),
            b.6.clone(),
        ]);
    }
    Ok(rows)
}

/// Generate the RT-ARCH-105 cable-assembly schedule: one row per assembly
/// terminal, preserving the single assembly identity, terminal role, typed
/// termination, exact face and strand count. The assembly stays one identity
/// here and in the BOM; `cable_schedule.csv` lists only its mated legs, one
/// port-to-port row each, so a cut-sheet built from it observes them.
pub fn generate_validated_cable_assembly_schedule(
    view: &ValidatedMaterializedView,
    output: &Path,
) -> Result<PathBuf> {
    let bytes = cable_assembly_schedule_bytes(&ArtifactInput::new(view)?)?;
    write_standalone_artifact(output, "cable_assembly_schedule.csv", &bytes)
}

fn cable_assembly_schedule_bytes(input: &ArtifactInput<'_>) -> Result<Vec<u8>> {
    let view = input.view.get();
    let mut writer = AssemblyScheduleWriter::new(Vec::new())?;
    for assembly in &view.cable_assemblies {
        writer.write(assembly, |bind| {
            let end = input.facts.assembly_endpoint(view, bind)?;
            Ok(AssemblyPort {
                device: end.device.to_owned(),
                port: end.port.into_owned(),
                ..Default::default()
            })
        })?;
    }
    writer.finish()
}

/// Write one row per authored terminal of each cable assembly.
pub struct AssemblyScheduleWriter<W: std::io::Write>(csv::Writer<W>);

impl<W: std::io::Write> AssemblyScheduleWriter<W> {
    pub fn new(out: W) -> Result<Self> {
        let mut csv = csv::Writer::from_writer(out);
        csv.write_record(fabric_model::cutsheet::CABLE_ASSEMBLY_SCHEDULE_COLUMNS)?;
        Ok(Self(csv))
    }

    pub fn write(
        &mut self,
        assembly: &fabric_model::cable_assembly::CableAssemblyDef,
        endpoint: impl Fn(&str) -> Result<AssemblyPort>,
    ) -> Result<()> {
        use fabric_model::cable_assembly::AssemblyTermination as T;
        let part_number = part_number(assembly.part.as_ref()).unwrap_or_default();
        let length = assembly
            .length_nm
            .map(|length| length.in_unit(fabric_model::LengthUnit::Meters))
            .unwrap_or_default();
        for terminal in &assembly.terminals {
            let (state, device, port) = match &terminal.termination {
                T::Mated { bind_port, .. } => {
                    let port = endpoint(bind_port)?;
                    ("mated", port.device, port.port)
                }
                T::Unmated {} => ("unmated", String::new(), String::new()),
                T::Unterminated {} => ("unterminated", String::new(), String::new()),
                T::Spliced { segment_cable_id } => {
                    ("spliced", String::new(), segment_cable_id.clone())
                }
                // RT-105 schema 2 membership: a grouped terminal has no
                // connector of its own. Each member segment keeps its own
                // connectors and mate key and is scheduled as a binary row in
                // `cable_schedule.csv`, so the grouped terminal names no
                // device or port here.
                T::Grouped {} => ("grouped", String::new(), String::new()),
            };
            let strands = assembly
                .strands
                .iter()
                .filter(|s| s.a.terminal == terminal.id || s.b.terminal == terminal.id)
                .count();
            let role = serde_json::to_value(terminal.role)?
                .as_str()
                .unwrap_or_default()
                .to_owned();
            self.0.write_record([
                assembly.id.as_str(),
                part_number.as_str(),
                length.as_str(),
                terminal.id.as_str(),
                role.as_str(),
                terminal.connector_type.as_deref().unwrap_or_default(),
                &terminal.positions.to_string(),
                state,
                device.as_str(),
                port.as_str(),
                &strands.to_string(),
            ])?;
        }
        Ok(())
    }

    pub fn finish(self) -> Result<W> {
        self.0
            .into_inner()
            .map_err(|e| anyhow::anyhow!("finalize the cable assembly schedule: {e}"))
    }
}

/// Generate `bom.csv` (`computwin.bom.v1`) from a validated materialized view.
///
/// RT-ARCH-757: one typed row per printed procurement identity, from the
/// enumeration shared with the costed and validated BOMs.
pub fn generate_validated_bom(view: &ValidatedMaterializedView, output: &Path) -> Result<PathBuf> {
    let bytes = bom_bytes(&ArtifactInput::new(view)?)?;
    write_standalone_artifact(output, "bom.csv", &bytes)
}

fn bom_bytes(input: &ArtifactInput<'_>) -> Result<Vec<u8>> {
    let lines = input.bom_lines()?;
    let mut wtr = csv::Writer::from_writer(Vec::new());
    wtr.write_record(bom::BOM_COLUMNS)?;
    for line in lines {
        wtr.write_record(bom::bom_record(line))?;
    }
    wtr.into_inner().context("Failed to finalize BOM bytes")
}

/// Generate a BOM CSV from a validated materialized view.
///
/// This egress path records the explicit materialized BOM entries. Callers must
/// first obtain a `Validated<MaterializedView>` witness.
pub fn generate_validated_materialized_bom(
    view: &ValidatedMaterializedView,
    output: &Path,
) -> Result<PathBuf> {
    let (artifact_bytes, receipt_bytes, _) = materialized_bom_bytes(&ArtifactInput::new(view)?)?;

    // Finalize and bind both payloads before creating either output. The
    // digest in the receipt therefore commits to the exact bytes passed to
    // the filesystem, rather than to a separately serialized semantic view.
    write_materialized_bom_pair(output, &artifact_bytes, &receipt_bytes)
}

/// Part coverage of one validated BOM (RT-ARCH-757), counted in component
/// lines: rows of `validated_materialized_bom.csv`, one per component and
/// printed procurement identity. A component with several identities (a
/// panel chassis and its modules, for example) contributes several lines, so
/// these are not counts of distinct components.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BomCoverage {
    /// Component lines in `validated_materialized_bom.csv`.
    pub component_lines: usize,
    /// Component lines whose `part_status` is `unbound`.
    pub unbound_lines: usize,
}

/// `validated_materialized_bom.csv` (`computwin.validated-materialized-bom.v1`):
/// the `bom.csv` columns with `component` after `category`, one row per
/// component and printed identity, bound or not. Returns the bytes, the
/// receipt that binds them, and the coverage counts.
fn materialized_bom_bytes(input: &ArtifactInput<'_>) -> Result<(Vec<u8>, Vec<u8>, BomCoverage)> {
    let view = input.view;
    let mut by_component = BTreeMap::<(String, String), Vec<bom::BomInstance>>::new();
    for instance in input.bom_instances()? {
        by_component
            .entry((instance.item.category.clone(), instance.component.clone()))
            .or_default()
            .push(instance.clone());
    }

    let mut wtr = csv::Writer::from_writer(Vec::new());
    let mut header = bom::BOM_COLUMNS.to_vec();
    header.insert(1, "component");
    wtr.write_record(&header)?;
    let mut coverage = BomCoverage {
        component_lines: 0,
        unbound_lines: 0,
    };
    // By category, then by the natural path order of the component (RT-ARCH-1035).
    let mut ordered: Vec<(&(String, String), &Vec<bom::BomInstance>)> =
        by_component.iter().collect();
    ordered.sort_by(|a, b| {
        (a.0)
            .0
            .cmp(&(b.0).0)
            .then_with(|| fabric_model::path_order::compare_paths(&(a.0).1, &(b.0).1))
    });
    for ((_, component), instances) in ordered {
        for line in bom::bom_lines(instances)? {
            let mut record = bom::bom_record(&line);
            record.insert(1, component.clone());
            coverage.component_lines += 1;
            if line.part.is_none() {
                coverage.unbound_lines += 1;
            }
            wtr.write_record(&record)?;
        }
    }

    let artifact_bytes = wtr
        .into_inner()
        .context("Failed to finalize validated materialized BOM bytes")?;
    let receipt_bytes = receipt_sidecar_bytes(view, &artifact_bytes)?;
    Ok((artifact_bytes, receipt_bytes, coverage))
}

/// Generate a costed BOM CSV (`computwin.costed-bom.v1`) from a validated
/// materialized view.
///
/// RT-ARCH-043/757: item rows are exactly the `bom.csv` lines followed by
/// `price_status,price_key,price_part_number,unit_price,line_total,currency`.
/// Prices are exact [`Money`] minor units with the registry exponent of their
/// currency, and totals use checked integer arithmetic. A rejected price
/// writes nothing. A line the resolver leaves unpriced is written with
/// `price_status` `unpriced` and empty price cells; then the summary rows are
/// one `priced_subtotal` per currency plus one `unpriced_lines` row whose
/// quantity is the unpriced line count. `grand_total` rows (one per currency)
/// are written only when every line is priced.
pub fn generate_validated_costed_bom(
    view: &ValidatedMaterializedView,
    resolve: impl Fn(&BomLine) -> Result<ResolvedCost>,
    output: &Path,
) -> Result<CostedBomSummary> {
    let (bytes, mut summary) = costed_bom_bytes(&ArtifactInput::new(view)?, &resolve)?;
    summary.path = write_standalone_artifact(output, "costed_bom.csv", &bytes)?;
    Ok(summary)
}

fn costed_bom_bytes(
    input: &ArtifactInput<'_>,
    resolve: &dyn Fn(&BomLine) -> Result<ResolvedCost>,
) -> Result<(Vec<u8>, CostedBomSummary)> {
    costed_bom_of_lines(input.bom_lines()?, resolve)
}

/// `costed_bom.csv` of the lines of a bill of materials: the lines priced one by one, then the
/// totals (RT-ARCH-043/757). The lines of a term model are counted by multiplication
/// ([`term_bom_lines`]) and priced here.
pub(crate) fn costed_bom_of_lines(
    lines: &[BomLine],
    resolve: &dyn Fn(&BomLine) -> Result<ResolvedCost>,
) -> Result<(Vec<u8>, CostedBomSummary)> {
    let mut prepared = Vec::with_capacity(lines.len());
    let mut totals = BTreeMap::<String, Money>::new();
    let mut unpriced_count = 0usize;
    for line in lines {
        let record = bom::bom_record(line);
        let label = bom::line_label(line);
        let resolved = resolve(line)
            .with_context(|| format!("pricing rejected {} line '{label}'", line.category))?;
        let line_total = validate_resolved_cost(&resolved, line.quantity, &line.category, &label)?;
        if let Some(line_total) = line_total {
            let currency = line_total.currency();
            let total = totals
                .entry(currency.as_str().to_string())
                .or_insert_with(|| Money::zero(currency));
            *total = total
                .checked_add(&line_total)
                .map_err(|error| anyhow::anyhow!("pricing rejected aggregate total: {error}"))?;
        } else {
            unpriced_count += 1;
        }
        prepared.push((record, resolved, line_total));
    }

    let mut wtr = csv::Writer::from_writer(Vec::new());
    let mut header = bom::BOM_COLUMNS.to_vec();
    header.extend([
        "price_status",
        "price_key",
        "price_part_number",
        "unit_price",
        "line_total",
        "currency",
    ]);
    wtr.write_record(&header)?;

    let quantity_column = bom::BOM_COLUMNS.len() - 1;
    for (mut record, resolved, line_total) in prepared {
        match (resolved.unit_price, line_total) {
            (Some(price), Some(line_total)) => record.extend([
                "priced".to_owned(),
                resolved.part_key.unwrap_or_default(),
                resolved.part_number.unwrap_or_default(),
                price.to_string(),
                line_total.to_string(),
                price.currency().as_str().to_owned(),
            ]),
            _ => record.extend([
                "unpriced".to_owned(),
                resolved.part_key.unwrap_or_default(),
                resolved.part_number.unwrap_or_default(),
                String::new(),
                String::new(),
                String::new(),
            ]),
        }
        wtr.write_record(&record)?;
    }
    let summary_row = |status: &str, quantity: String, total: String, currency: &str| {
        let mut row = vec![String::new(); header.len()];
        row[quantity_column] = quantity;
        row[quantity_column + 1] = status.to_owned();
        row[quantity_column + 5] = total;
        row[quantity_column + 6] = currency.to_owned();
        row
    };
    let total_status = if unpriced_count == 0 {
        "grand_total"
    } else {
        "priced_subtotal"
    };
    for (currency, total) in &totals {
        wtr.write_record(summary_row(
            total_status,
            String::new(),
            total.to_string(),
            currency,
        ))?;
    }
    if unpriced_count > 0 {
        wtr.write_record(summary_row(
            "unpriced_lines",
            unpriced_count.to_string(),
            String::new(),
            "",
        ))?;
    }

    let bytes = wtr
        .into_inner()
        .context("Failed to finalize costed BOM bytes")?;
    Ok((
        bytes,
        CostedBomSummary {
            path: PathBuf::from("costed_bom.csv"),
            totals,
            unpriced_count,
            line_count: lines.len(),
        },
    ))
}

/// Generate cable label CSV from a validated materialized view.
pub fn generate_validated_cable_labels(
    view: &ValidatedMaterializedView,
    output: &Path,
) -> Result<PathBuf> {
    let bytes = cable_labels_bytes(&ArtifactInput::new(view)?)?;
    write_standalone_artifact(output, "cable_labels.csv", &bytes)
}

/// Label codes of every cable and assembly in the view. The schedule and the
/// label file share this one set, so their labels always agree.
fn view_label_codes(
    view: &MaterializedView,
) -> Result<BTreeMap<(labels::LabelSubject, String), String>> {
    let subjects: Vec<(labels::LabelSubject, &str)> = view
        .cables
        .iter()
        .map(|cable| (labels::LabelSubject::Cable, public_cable_id(cable)))
        .chain(
            view.cable_assemblies
                .iter()
                .map(|assembly| (labels::LabelSubject::Assembly, assembly.id.as_str())),
        )
        .collect();
    labels::cable_label_codes(&subjects, labels::MIN_CODE_CHARS)
}

fn label_code<'c>(
    codes: &'c BTreeMap<(labels::LabelSubject, String), String>,
    kind: labels::LabelSubject,
    id: &str,
) -> Result<&'c str> {
    codes
        .get(&(kind, id.to_owned()))
        .map(String::as_str)
        .ok_or_else(|| anyhow::anyhow!("cable label code for '{id}' is missing"))
}

/// RT-ARCH-757 cable labels: one row per cable end and per assembly
/// terminal, each with a short stable label and the end's rack location.
fn cable_labels_bytes(input: &ArtifactInput<'_>) -> Result<Vec<u8>> {
    use fabric_model::cable_assembly::AssemblyTermination as T;
    use labels::LabelSubject;
    let view = input.view.get();
    let facts = &input.facts;
    let codes = view_label_codes(view)?;
    let code = |kind: LabelSubject, id: &str| label_code(&codes, kind, id);
    // (kind, id, end order) -> [label, kind, id, end, device, port, rack, u]
    let mut rows = BTreeMap::<(LabelSubject, String, usize), [String; 8]>::new();
    let mut push = |kind: LabelSubject, id: &str, order: usize, row: [String; 8]| -> Result<()> {
        anyhow::ensure!(
            rows.insert((kind, id.to_owned(), order), row).is_none(),
            "cable label row {} '{}' is listed twice",
            kind.as_str(),
            id
        );
        Ok(())
    };
    for cable in &view.cables {
        let id = public_cable_id(cable);
        let code = code(LabelSubject::Cable, id)?;
        for (order, (end, suffix, connector)) in [
            ("a", "A", &cable.connector_a),
            ("b", "B", &cable.connector_b),
        ]
        .into_iter()
        .enumerate()
        {
            let endpoint = facts.cable_endpoint(view, connector)?;
            let (rack, u) = endpoint.location(view);
            push(
                LabelSubject::Cable,
                id,
                order,
                [
                    labels::label(code, suffix)?,
                    LabelSubject::Cable.as_str().to_owned(),
                    id.to_owned(),
                    end.to_owned(),
                    endpoint.device.to_owned(),
                    endpoint.port.into_owned(),
                    rack,
                    u,
                ],
            )?;
        }
    }
    for assembly in &view.cable_assemblies {
        let id = assembly.id.as_str();
        let code = code(LabelSubject::Assembly, id)?;
        for (order, terminal) in assembly.terminals.iter().enumerate() {
            let (device, port, rack, u) = match &terminal.termination {
                T::Mated { bind_port, .. } => {
                    let endpoint = facts.assembly_endpoint(view, bind_port)?;
                    let (rack, u) = endpoint.location(view);
                    (
                        endpoint.device.to_owned(),
                        endpoint.port.into_owned(),
                        rack,
                        u,
                    )
                }
                T::Unmated {} | T::Unterminated {} | T::Spliced { .. } | T::Grouped {} => {
                    Default::default()
                }
            };
            push(
                LabelSubject::Assembly,
                id,
                order,
                [
                    labels::label(code, &(order + 1).to_string())?,
                    LabelSubject::Assembly.as_str().to_owned(),
                    id.to_owned(),
                    terminal.id.clone(),
                    device,
                    port,
                    rack,
                    u,
                ],
            )?;
        }
    }

    let mut wtr = csv::Writer::from_writer(Vec::new());
    wtr.write_record(["label", "kind", "id", "end", "device", "port", "rack", "u"])?;
    // Cables before assemblies, each in natural path order of its identity, a cable's ends
    // in order (RT-ARCH-1035).
    let mut keys: Vec<&(LabelSubject, String, usize)> = rows.keys().collect();
    keys.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| fabric_model::path_order::compare_paths(&a.1, &b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    for key in keys {
        wtr.write_record(&rows[key])?;
    }
    wtr.into_inner()
        .context("Failed to finalize cable label bytes")
}

/// Generate panel face-sheet CSVs from a validated materialized view.
pub fn generate_validated_panel_face_sheets(
    view: &ValidatedMaterializedView,
    output: &Path,
) -> Result<Vec<PathBuf>> {
    let prepared = prepare_panel_face_sheets(&ArtifactInput::new(view)?)?;
    write_prepared_panel_face_sheets(output, &prepared)
}

fn prepare_panel_face_sheets(input: &ArtifactInput<'_>) -> Result<Vec<PreparedPanelArtifact>> {
    let view = input.view;
    let facts = &input.facts;
    let panel_positions = materialized_panel_positions(view.get(), &facts)?;
    let mut prepared = Vec::with_capacity(view.get().panels.len() + 1);
    let mut encoded_names = BTreeMap::<String, &str>::new();

    for panel in &view.get().panels {
        let file_name = encode_panel_face_sheet_filename(&panel.id)?;
        if let Some(previous) = encoded_names.insert(file_name.clone(), panel.id.as_str()) {
            anyhow::bail!(
                "artifact egress panel identities '{}' and '{}' collide at encoded filename '{}'",
                previous,
                panel.id,
                file_name
            );
        }
        preflight_panel_face_sheet_file_name(&file_name)?;

        let bytes = panel_face_sheet_bytes(view.get(), panel, panel_positions.get(&panel.id))?;
        prepared.push(PreparedPanelArtifact {
            panel_id: Some(panel.id.clone()),
            file_name,
            bytes,
            staged: None,
        });
    }

    let manifest_bytes = panel_face_sheet_manifest_bytes(&prepared)?;
    prepared.push(PreparedPanelArtifact {
        panel_id: None,
        file_name: PANEL_FACE_SHEET_MANIFEST_NAME.to_string(),
        bytes: manifest_bytes,
        staged: None,
    });
    Ok(prepared)
}

/// RT-ARCH-757 face sheet: one row per position naming the panel, its
/// rack and U, the zero-based position, and for each face the authored
/// terminal (ordered panels only), its vendor faceplate label where the
/// panel's specification numbers it (RT-ARCH-813), and the device and port
/// cabled to it.
fn panel_face_sheet_bytes(
    view: &MaterializedView,
    panel: &fabric_model::MvPatchPanel,
    positions: Option<&BTreeMap<u32, [String; 4]>>,
) -> Result<Vec<u8>> {
    let (rack, u) = labels::endpoint_location(view, &panel.id);
    let ordered = !panel.port_indexing.is_legacy();
    let terminal = |ports: &[String], pos: u32| -> String {
        if ordered {
            ports.get(pos as usize).cloned().unwrap_or_default()
        } else {
            String::new()
        }
    };
    let faceplate = |ports: &[String], pos: u32| -> String {
        if ordered {
            ports
                .get(pos as usize)
                .and_then(|port| view.faceplate_labels.get(port))
                .cloned()
                .unwrap_or_default()
        } else {
            String::new()
        }
    };
    let mut wtr = csv::Writer::from_writer(Vec::new());
    wtr.write_record([
        "panel",
        "rack",
        "u",
        "zero_based_position",
        "front_terminal",
        "front_faceplate",
        "front_device",
        "front_port",
        "back_terminal",
        "back_faceplate",
        "back_device",
        "back_port",
    ])?;
    let empty = [String::new(), String::new(), String::new(), String::new()];
    for pos in 0..panel
        .positions
        .max(panel.back_positions.unwrap_or(panel.positions))
    {
        let fields = positions.and_then(|p| p.get(&pos)).unwrap_or(&empty);
        wtr.write_record([
            panel.id.as_str(),
            rack.as_str(),
            u.as_str(),
            &pos.to_string(),
            &terminal(&panel.ports_front, pos),
            &faceplate(&panel.ports_front, pos),
            fields[0].as_str(),
            fields[1].as_str(),
            &terminal(&panel.ports_back, pos),
            &faceplate(&panel.ports_back, pos),
            fields[2].as_str(),
            fields[3].as_str(),
        ])?;
    }
    wtr.into_inner().with_context(|| {
        format!(
            "Failed to finalize panel face-sheet bytes for '{}'",
            panel.id
        )
    })
}

/// Generate exact work orders from an approved reconciliation plan that was
/// proven fresh against current inputs.
///
/// RT-ARCH-035/038: only a [`ValidatedReconcilePlan`] (minted with a plan
/// receipt, approved, and checked against the current desired state, observed
/// snapshot and policy) can reach work-order output. A bare plan is a type
/// error:
///
/// ```compile_fail,E0308
/// fn bare(plan: &fabric_reconcile::ReconcilePlan, output: &std::path::Path) {
///     fabric_artifacts::generate_work_orders(plan, output).unwrap();
/// }
/// ```
///
/// ```compile_fail,E0308
/// fn bare_set(
///     view: &fabric_artifacts::ValidatedMaterializedView,
///     plan: &fabric_reconcile::ReconcilePlan,
///     output: &std::path::Path,
/// ) {
///     let options = fabric_artifacts::ArtifactOptions::default();
///     fabric_artifacts::generate_artifacts(view, Some(plan), output, &options).unwrap();
/// }
/// ```
pub fn generate_work_orders(plan: &ValidatedReconcilePlan, output: &Path) -> Result<PathBuf> {
    let bytes = work_order_bytes(plan.plan(), None, None)?;
    write_standalone_artifact(output, "work_orders.csv", &bytes)
}

/// Why a work order exists (RT-ARCH-767).
pub const WORK_ORDER_REASON_PLANNED_CHANGE: &str = "planned_change";
/// Drift the HEAD-desired change does not explain, including rollout left
/// over from changes before it.
pub const WORK_ORDER_REASON_UNEXPECTED_DRIFT: &str = "unexpected_drift";
/// Evidence older than the plan's staleness horizon.
pub const WORK_ORDER_REASON_STALE_EVIDENCE: &str = "stale_evidence";
/// No change classification was supplied.
pub const WORK_ORDER_REASON_UNCLASSIFIED: &str = "unclassified";

/// One work-order row of `work_orders.csv` (`computwin.work-orders.v1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkOrder<'a> {
    pub order_id: String,
    /// INSTALL, REMOVE, INVESTIGATE, CORRECT or VERIFY.
    pub action: &'static str,
    pub priority: &'static str,
    /// One of the `WORK_ORDER_REASON_*` values.
    pub reason: &'static str,
    /// The HEAD-desired change id, exactly on `planned_change` rows.
    pub change_id: Option<&'a str>,
    pub description: &'a str,
    pub source: &'a str,
    pub destination: &'a str,
}

/// The designed or observed cable a work order acts on (XIAO w3 retest of
/// RT-ARCH-767), printed in the `cable_id`, `assembly`, `source_label`,
/// `destination_label` and `length_m` columns of `computwin.work-orders.v1`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkOrderCable {
    /// The cable schedule's `cable_id`: a cable's public id, or an assembly
    /// leg's `<assembly>#<terminal>.<pair>-<terminal>.<pair>`.
    pub cable_id: String,
    /// The parent cable assembly of a leg.
    pub assembly: Option<String>,
    /// The printed labels (cable labels) at the row's source and
    /// destination ends.
    pub source_label: String,
    pub destination_label: String,
    /// Empty when the design does not carry a length.
    pub length_m: String,
}

/// Every designed link of the view keyed by its (port, port) pair in both
/// orientations, from the same cables, legs and label codes the cable
/// schedule and labels print.
struct WorkOrderCables {
    by_ports: BTreeMap<(String, String), WorkOrderCable>,
}

impl WorkOrderCables {
    fn new(input: &ArtifactInput<'_>) -> Result<Self> {
        let view = input.view.get();
        let facts = &input.facts;
        let codes = view_label_codes(view)?;
        let mut by_ports = BTreeMap::new();
        let mut insert = |a_port: String,
                          b_port: String,
                          cable_id: String,
                          assembly: Option<String>,
                          a_label: String,
                          b_label: String,
                          length_m: String|
         -> Result<()> {
            let forward = WorkOrderCable {
                cable_id: cable_id.clone(),
                assembly: assembly.clone(),
                source_label: a_label.clone(),
                destination_label: b_label.clone(),
                length_m: length_m.clone(),
            };
            let reverse = WorkOrderCable {
                cable_id,
                assembly,
                source_label: b_label,
                destination_label: a_label,
                length_m,
            };
            for (key, value) in [
                ((a_port.clone(), b_port.clone()), forward),
                ((b_port, a_port), reverse),
            ] {
                if let Some(previous) = by_ports.insert(key.clone(), value) {
                    anyhow::bail!(
                        "work orders: ports {} and {} are joined by both {} and another cable",
                        key.0,
                        key.1,
                        previous.cable_id
                    );
                }
            }
            Ok(())
        };
        for cable in &view.cables {
            let a = facts.cable_endpoint(view, &cable.connector_a)?;
            let b = facts.cable_endpoint(view, &cable.connector_b)?;
            let cable_id = public_cable_id(cable);
            let code = label_code(&codes, labels::LabelSubject::Cable, cable_id)?;
            insert(
                a.port.into_owned(),
                b.port.into_owned(),
                cable_id.to_owned(),
                None,
                labels::label(code, "A")?,
                labels::label(code, "B")?,
                cable_length_text(cable),
            )?;
        }
        for leg in assembly_leg_rows(view, facts, &codes, bound_catalog(input)?)? {
            let [cable_id, _, a_port, _, b_port, _, _, _, length_m, _, a_label, b_label, _, _, _, _, _, _] =
                leg;
            let assembly = cable_id
                .split_once('#')
                .map(|(assembly, _)| assembly.to_owned())
                .with_context(|| format!("assembly leg id '{cable_id}' has no '#'"))?;
            insert(
                a_port,
                b_port,
                cable_id,
                Some(assembly),
                a_label,
                b_label,
                length_m,
            )?;
        }
        Ok(Self { by_ports })
    }

    /// The designed cable joining `source` and `destination`, if any.
    fn designed(&self, source: &str, destination: &str) -> Option<&WorkOrderCable> {
        self.by_ports
            .get(&(source.to_owned(), destination.to_owned()))
    }
}

/// Every work order of an approved plan, one per diff in plan order, labeled
/// against the HEAD-desired change when one is supplied (RT-ARCH-767). The
/// classification labels rows and never removes them. The same rows feed
/// `work_orders.csv` and the `render-artifacts --dry-run` summary.
///
/// ```compile_fail,E0308
/// fn bare(plan: &fabric_reconcile::ReconcilePlan) {
///     fabric_artifacts::work_orders(plan, None).unwrap();
/// }
/// ```
pub fn work_orders<'a>(
    plan: &'a ValidatedReconcilePlan,
    planned: Option<&'a PlannedChangeClassification>,
) -> Result<Vec<WorkOrder<'a>>> {
    work_order_rows(plan.plan(), planned)
}

fn work_order_rows<'a>(
    plan: &'a ReconcilePlan,
    planned: Option<&'a PlannedChangeClassification>,
) -> Result<Vec<WorkOrder<'a>>> {
    validate_work_order_plan(plan)?;
    let confirmed = planned
        .map(|planned| current_confirmed_drift_keys(&planned.classification))
        .unwrap_or_default();
    let mut rows = Vec::with_capacity(plan.diffs.len());
    for (index, diff) in plan.diffs.iter().enumerate() {
        let key = drift_key(diff);
        let explained = match (
            planned.and_then(|planned| planned.expected.as_ref()),
            diff.run(),
        ) {
            (Some((expected, scope)), Some(run)) => {
                fabric_reconcile::delta::explains_current_drift(
                    &key,
                    expected,
                    scope.as_deref(),
                    run,
                )
            }
            _ => confirmed.contains(&key),
        };
        rows.push(work_order_row(index, diff, planned, explained)?);
    }
    Ok(rows)
}

/// The work order of the diff at `index` (RT-ARCH-767): its action, priority and reason.
fn work_order_row<'a>(
    index: usize,
    diff: &'a Diff,
    planned: Option<&'a PlannedChangeClassification>,
    explained: bool,
) -> Result<WorkOrder<'a>> {
    let order_number = index
        .checked_add(1)
        .context("work-order ordinal overflow")?;
    let (action, priority, description, source, destination) = match diff {
        Diff::Missing {
            related: _,
            description,
            desired_src,
            desired_dst,
            run: _,
        } => ("INSTALL", "high", description, desired_src, desired_dst),
        Diff::Unexpected {
            description,
            observed_src,
            observed_dst,
            ..
        } if explained => ("REMOVE", "high", description, observed_src, observed_dst),
        Diff::Unexpected {
            description,
            observed_src,
            observed_dst,
            ..
        } => (
            "INVESTIGATE",
            "medium",
            description,
            observed_src,
            observed_dst,
        ),
        Diff::Conflict {
            description,
            desired_src,
            desired_dst,
            ..
        } => ("CORRECT", "high", description, desired_src, desired_dst),
        Diff::Stale {
            description,
            observed_src,
            observed_dst,
            ..
        } => ("VERIFY", "low", description, observed_src, observed_dst),
    };
    let (reason, change_id) = match planned {
        _ if matches!(diff, Diff::Stale { .. }) => (WORK_ORDER_REASON_STALE_EVIDENCE, None),
        Some(planned) if explained => (
            WORK_ORDER_REASON_PLANNED_CHANGE,
            Some(planned.change_id.as_str()),
        ),
        Some(_) => (WORK_ORDER_REASON_UNEXPECTED_DRIFT, None),
        None => (WORK_ORDER_REASON_UNCLASSIFIED, None),
    };
    Ok(WorkOrder {
        order_id: format!("WO-{order_number:04}"),
        action,
        priority,
        reason,
        change_id,
        description,
        source,
        destination,
    })
}

/// `computwin.work-orders.v1` bytes. With the set's view, each row also
/// names the cable it acts on: the designed cable or assembly leg joining its
/// two ports (with its printed labels and length), else the observed cable id
/// an Unexpected or Stale diff carries. A leg's description leads with its
/// parent assembly, which is what the crew installs (XIAO w3).
pub(crate) fn work_order_bytes(
    plan: &ReconcilePlan,
    planned: Option<&PlannedChangeClassification>,
    input: Option<&ArtifactInput<'_>>,
) -> Result<Vec<u8>> {
    validate_work_order_plan(plan)?;
    let cables = input.map(WorkOrderCables::new).transpose()?;
    let mut bytes = Vec::new();
    write_work_orders(
        &mut bytes,
        plan.diffs.iter().cloned().map(Ok),
        planned,
        &mut |source, destination| {
            Ok(cables
                .as_ref()
                .and_then(|cables| cables.designed(source, destination))
                .cloned())
        },
    )?;
    Ok(bytes)
}

/// The facts of one diff that a work order is checked for: a description and both endpoints.
fn validate_work_order_diff(index: usize, diff: &Diff) -> Result<()> {
    let (description, source, destination) = match diff {
        Diff::Missing {
            related: _,
            description,
            desired_src,
            desired_dst,
            run: _,
        }
        | Diff::Conflict {
            description,
            desired_src,
            desired_dst,
            ..
        } => (description, desired_src, desired_dst),
        Diff::Unexpected {
            description,
            observed_src,
            observed_dst,
            ..
        }
        | Diff::Stale {
            description,
            observed_src,
            observed_dst,
            ..
        } => (description, observed_src, observed_dst),
    };
    if description.trim().is_empty() || source.trim().is_empty() || destination.trim().is_empty() {
        anyhow::bail!(
            "work-order diff {index} has incomplete exact description or endpoint evidence"
        );
    }
    Ok(())
}

/// Write `work_orders.csv` for `diffs` as they come (RT-ARCH-1030): one row per diff in the order
/// given, each checked as it is written. `designed` names the designed cable that joins a row's two
/// ports, if any. Returns the number of rows.
pub fn write_work_orders(
    out: &mut dyn std::io::Write,
    diffs: impl Iterator<Item = Result<Diff>>,
    planned: Option<&PlannedChangeClassification>,
    designed: &mut dyn FnMut(&str, &str) -> Result<Option<WorkOrderCable>>,
) -> Result<u64> {
    write_unfolded_work_orders(
        out,
        diffs.map(|diff| diff.map(|diff| (diff, None))),
        planned,
        designed,
    )
}

fn write_unfolded_work_orders(
    out: &mut dyn std::io::Write,
    diffs: impl Iterator<Item = Result<fabric_reconcile::term_diff::UnfoldedDiff>>,
    planned: Option<&PlannedChangeClassification>,
    designed: &mut dyn FnMut(&str, &str) -> Result<Option<WorkOrderCable>>,
) -> Result<u64> {
    let confirmed = planned
        .map(|planned| current_confirmed_drift_keys(&planned.classification))
        .unwrap_or_default();
    let mut wtr = csv::Writer::from_writer(out);
    wtr.write_record([
        "order_id",
        "action",
        "priority",
        "reason",
        "change_id",
        "description",
        "source",
        "destination",
        "cable_id",
        "assembly",
        "source_label",
        "destination_label",
        "length_m",
    ])?;
    let mut count = 0u64;
    for (index, diff) in diffs.enumerate() {
        let (diff, run) = diff?;
        validate_work_order_diff(index, &diff)?;
        let key = drift_key(&diff);
        let effective_run = run.as_deref().or_else(|| diff.run());
        let explained = match (
            planned.and_then(|planned| planned.expected.as_ref()),
            effective_run,
        ) {
            (Some((expected, scope)), Some(run)) => {
                fabric_reconcile::delta::explains_current_drift(
                    &key,
                    expected,
                    scope.as_deref(),
                    run,
                )
            }
            _ => confirmed.contains(&key),
        };
        let row = work_order_row(index, &diff, planned, explained)?;
        let observed_id = match &diff {
            Diff::Unexpected { cable_id, .. } => cable_id.as_deref(),
            Diff::Missing { .. } | Diff::Conflict { .. } | Diff::Stale { .. } => None,
        };
        let cable = match (designed(row.source, row.destination)?, observed_id) {
            (Some(designed), _) => designed,
            (None, Some(observed)) => WorkOrderCable {
                cable_id: observed.to_owned(),
                ..WorkOrderCable::default()
            },
            (None, None) => WorkOrderCable::default(),
        };
        let description = match &cable.assembly {
            Some(assembly) => format!(
                "Cable assembly {assembly} leg {}: {}",
                cable.cable_id, row.description
            ),
            None => row.description.to_owned(),
        };
        wtr.write_record([
            row.order_id.as_str(),
            row.action,
            row.priority,
            row.reason,
            row.change_id.unwrap_or_default(),
            description.as_str(),
            row.source,
            row.destination,
            cable.cable_id.as_str(),
            cable.assembly.as_deref().unwrap_or_default(),
            cable.source_label.as_str(),
            cable.destination_label.as_str(),
            cable.length_m.as_str(),
        ])?;
        count += 1;
    }
    wtr.flush()?;
    Ok(count)
}

/// Classify current plan drift against an authored structural delta.
pub fn classify_plan_drift_against_expected(
    plan: &ReconcilePlan,
    expected: &StructuralDelta,
    scope: Option<&str>,
) -> DriftLifecycleClassification {
    let empty = ReconcilePlan {
        generated_at: plan.generated_at,
        lens: plan.lens,
        diffs: Vec::new(),
        summary: DiffSummary::default(),
    };
    let drift = drift_lifecycle_delta(&empty, plan);
    classify_drift_lifecycle_against_expected(&drift, expected, scope)
}

/// The HEAD-desired change and the plan drift classified against its
/// expected delta (RT-ARCH-767). Work orders print the change id on the rows
/// the change explains, so the artifact set binds both
/// (`computwin.drift-lifecycle-classification.canonical-json.v1`).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct PlannedChangeClassification {
    pub change_id: String,
    pub classification: DriftLifecycleClassification,
    /// The change's expected delta and scope for classifying each unfolded member. The change
    /// ID already binds both in the receipt.
    #[serde(skip)]
    pub expected: Option<(StructuralDelta, Option<String>)>,
}

/// Generate work orders labeled against the HEAD-desired change.
pub fn generate_work_orders_with_drift_classification(
    plan: &ValidatedReconcilePlan,
    planned: &PlannedChangeClassification,
    output: &Path,
) -> Result<PathBuf> {
    let bytes = work_order_bytes(plan.plan(), Some(planned), None)?;
    write_standalone_artifact(output, "work_orders.csv", &bytes)
}

fn validate_work_order_plan(plan: &ReconcilePlan) -> Result<()> {
    for (index, diff) in plan.diffs.iter().enumerate() {
        validate_work_order_diff(index, diff)?;
    }
    Ok(())
}

fn current_confirmed_drift_keys(
    classification: &DriftLifecycleClassification,
) -> BTreeSet<fabric_reconcile::delta::DriftKey> {
    classification
        .confirmed
        .appeared
        .iter()
        .chain(classification.confirmed.persisting.iter())
        .cloned()
        .collect()
}

/// Path of the receipt sidecar emitted with the validated materialized BOM.
pub fn validated_materialized_bom_receipt_path(output: &Path) -> PathBuf {
    output.join("validated_materialized_bom.receipt.json")
}

fn part_number(part: Option<&PartSpec>) -> Option<String> {
    part.map(|part| part.part_number.trim())
        .filter(|part_number| !part_number.is_empty())
        .map(ToOwned::to_owned)
}

/// Validate one resolved price and return its exact line total.
fn validate_resolved_cost(
    resolved: &ResolvedCost,
    quantity: u64,
    category: &str,
    description: &str,
) -> Result<Option<Money>> {
    let Some(price) = resolved.unit_price else {
        return Ok(None);
    };
    let declared = CurrencyCode::parse(&resolved.currency).map_err(|error| {
        anyhow::anyhow!("pricing rejected {category} row '{description}': {error}")
    })?;
    if declared != price.currency() {
        anyhow::bail!(
            "pricing rejected {category} row '{description}': conflicting currency semantics \
             ('{}' declared, unit price in '{}')",
            resolved.currency,
            price.currency()
        );
    }
    price
        .checked_mul_quantity(quantity)
        .map(Some)
        .map_err(|error| {
            anyhow::anyhow!("pricing rejected {category} row '{description}': line total {error}")
        })
}

fn exact_sha256_digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

/// Rebuild a caller-supplied output root from its lexical components before
/// applying no-follow checks or opening children beneath it.
///
/// A trailing path separator changes final-component lookup semantics on some
/// Unix platforms: `O_NOFOLLOW` and `symlink_metadata` may observe the symlink
/// target for `link/` even though they reject `link`. Reconstructing from
/// components removes that ambiguity without resolving `..` or any symlink.
fn normalized_artifact_output_root(output: &Path) -> PathBuf {
    output.components().collect()
}

fn receipt_sidecar_bytes(
    view: &ValidatedMaterializedView,
    artifact_bytes: &[u8],
) -> Result<Vec<u8>> {
    let receipt = view.receipt();
    let links = receipt
        .links()
        .iter()
        .map(|link| {
            serde_json::json!({
                "obligation": link.obligation,
                "validator": link.validator,
                "in_hash": link.in_hash.as_str(),
                "out_hash": link.out_hash.as_str(),
            })
        })
        .collect::<Vec<_>>();

    let json = serde_json::json!({
        "receipt_format": MATERIALIZED_BOM_RECEIPT_FORMAT,
        "artifact": "validated_materialized_bom.csv",
        "artifact_media_type": "text/csv",
        "artifact_digest": exact_sha256_digest(artifact_bytes),
        "artifact_size_bytes": artifact_bytes.len(),
        "semantics_version": receipt.semantics_version(),
        "schema_version": receipt.schema_version(),
        "tool_version": receipt.tool_version(),
        "links": links,
    });
    serde_json::to_vec_pretty(&json).context("Failed to serialize validated BOM artifact receipt")
}

fn write_materialized_bom_pair(
    output: &Path,
    artifact_bytes: &[u8],
    receipt_bytes: &[u8],
) -> Result<PathBuf> {
    const ARTIFACT_NAME: &str = "validated_materialized_bom.csv";
    const RECEIPT_NAME: &str = "validated_materialized_bom.receipt.json";
    const ARTIFACT_TEMP_NAME: &str = ".validated_materialized_bom.csv.computwin-v1.tmp";
    const RECEIPT_TEMP_NAME: &str = ".validated_materialized_bom.receipt.computwin-v1.tmp";

    fn preflight_regular_or_missing(path: &Path) -> Result<()> {
        match std::fs::symlink_metadata(path) {
            Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => Ok(()),
            Ok(_) => anyhow::bail!(
                "validated BOM publication target '{}' is not a regular file",
                path.display()
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => {
                Err(error).with_context(|| format!("Failed to preflight {}", path.display()))
            }
        }
    }

    fn stage(path: &Path, bytes: &[u8]) -> Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .with_context(|| format!("Failed to stage {}", path.display()))?;
        let staged = (|| -> Result<()> {
            file.write_all(bytes)
                .with_context(|| format!("Failed to write staged {}", path.display()))?;
            file.sync_all()
                .with_context(|| format!("Failed to sync staged {}", path.display()))?;
            Ok(())
        })();
        drop(file);
        if staged.is_err() {
            let _ = std::fs::remove_file(path);
        }
        staged
    }

    let output = normalized_artifact_output_root(output);
    std::fs::create_dir_all(&output)
        .with_context(|| format!("Failed to create {}", output.display()))?;
    if std::fs::symlink_metadata(&output).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        anyhow::bail!("validated BOM output directory may not be a symlink");
    }

    let artifact_path = output.join(ARTIFACT_NAME);
    let receipt_path = output.join(RECEIPT_NAME);
    let artifact_temp_path = output.join(ARTIFACT_TEMP_NAME);
    let receipt_temp_path = output.join(RECEIPT_TEMP_NAME);
    preflight_regular_or_missing(&artifact_path)?;
    preflight_regular_or_missing(&receipt_path)?;
    preflight_regular_or_missing(&artifact_temp_path)?;
    preflight_regular_or_missing(&receipt_temp_path)?;
    if receipt_path.exists() {
        let prior: serde_json::Value = serde_json::from_slice(&std::fs::read(&receipt_path)?)
            .context("existing validated BOM receipt is invalid; refusing to replace")?;
        admit_receipt_format(&prior).context("refusing to replace the validated BOM receipt")?;
    }
    if artifact_temp_path.exists() || receipt_temp_path.exists() {
        anyhow::bail!("validated BOM publication found a stale staging file");
    }

    let mut artifact_staged = false;
    let mut receipt_staged = false;
    let published = (|| -> Result<()> {
        stage(&artifact_temp_path, artifact_bytes)?;
        artifact_staged = true;
        stage(&receipt_temp_path, receipt_bytes)?;
        receipt_staged = true;

        // Publish the byte payload before its receipt. At every successful
        // return the receipt therefore names the current payload; if the
        // second rename fails, a retained old receipt has a digest mismatch
        // with the new bytes and cannot falsely validate them.
        std::fs::rename(&artifact_temp_path, &artifact_path)
            .with_context(|| format!("Failed to publish {}", artifact_path.display()))?;
        artifact_staged = false;
        std::fs::rename(&receipt_temp_path, &receipt_path)
            .with_context(|| format!("Failed to publish {}", receipt_path.display()))?;
        receipt_staged = false;
        #[cfg(unix)]
        std::fs::File::open(&output)
            .and_then(|directory| directory.sync_all())
            .with_context(|| format!("Failed to sync {}", output.display()))?;
        Ok(())
    })();

    if artifact_staged {
        let _ = std::fs::remove_file(&artifact_temp_path);
    }
    if receipt_staged {
        let _ = std::fs::remove_file(&receipt_temp_path);
    }
    published?;
    Ok(artifact_path)
}

#[derive(Debug)]
struct PreparedPanelArtifact {
    panel_id: Option<String>,
    file_name: String,
    bytes: Vec<u8>,
    /// A sheet written to a staging file as it was made (RT-ARCH-1030): `bytes` is empty and the
    /// anchored commit copies the file.
    staged: Option<PathBuf>,
}

/// Encode one opaque topology identity into a single portable path component.
///
/// The mapping is a domain-separated SHA-256 digest over the identity's
/// exact length and UTF-8 bytes. Its fixed lowercase-ASCII shape is independent
/// of filesystem case and Unicode normalization and cannot synthesize a
/// separator, dot segment, or platform-reserved basename. The set preflight
/// rejects any digest collision, while the manifest retains the exact identity
/// mapping instead of attempting to recover it from the filename.
fn encode_panel_face_sheet_filename(panel_id: &str) -> Result<String> {
    let length = u64::try_from(panel_id.len())
        .context("panel identity is too large to bind into a filename digest")?;
    let mut hasher = Sha256::new();
    hasher.update(PANEL_FACE_SHEET_FILENAME_DOMAIN);
    hasher.update(length.to_be_bytes());
    hasher.update(panel_id.as_bytes());
    Ok(format!(
        "{}{:x}.csv",
        PANEL_FACE_SHEET_FILENAME_PREFIX,
        hasher.finalize()
    ))
}

fn preflight_panel_face_sheet_file_name(file_name: &str) -> Result<()> {
    use std::path::Component;

    let mut components = Path::new(file_name).components();
    if !matches!(components.next(), Some(Component::Normal(_))) || components.next().is_some() {
        anyhow::bail!(
            "artifact egress encoded panel filename '{}' is not one normal path component",
            file_name
        );
    }
    let digest = file_name
        .strip_prefix(PANEL_FACE_SHEET_FILENAME_PREFIX)
        .and_then(|encoded| encoded.strip_suffix(".csv"));
    if !digest.is_some_and(|digest| {
        digest.len() == 64
            && digest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    }) {
        anyhow::bail!(
            "artifact egress encoded panel filename '{}' violates the portable format",
            file_name
        );
    }
    Ok(())
}

/// Write the bytes of a face sheet: its own, or the staging file it was made into.
fn write_sheet(
    out: &mut impl std::io::Write,
    sheet: &PreparedPanelArtifact,
) -> std::io::Result<()> {
    match &sheet.staged {
        Some(path) => {
            std::io::copy(&mut std::fs::File::open(path)?, out)?;
            Ok(())
        }
        None => out.write_all(&sheet.bytes),
    }
}

fn panel_face_sheet_manifest_bytes(prepared: &[PreparedPanelArtifact]) -> Result<Vec<u8>> {
    panel_face_sheet_manifest_of(prepared.iter().map(|artifact| {
        let panel_id = artifact
            .panel_id
            .as_deref()
            .context("panel face-sheet manifest entry is missing its exact panel identity")?;
        Ok((
            panel_id.to_owned(),
            artifact.file_name.clone(),
            exact_sha256_digest(&artifact.bytes),
            artifact.bytes.len() as u64,
        ))
    }))
}

/// The manifest of the face sheets from `(panel id, file name, digest, size)` of each.
fn panel_face_sheet_manifest_of(
    sheets: impl Iterator<Item = Result<(String, String, String, u64)>>,
) -> Result<Vec<u8>> {
    let mut entries = sheets
        .map(|sheet| {
            let (panel_id, file_name, digest, size) = sheet?;
            Ok(serde_json::json!({
                "panel_id": panel_id,
                "relative_path": format!("panels/{file_name}"),
                "artifact_media_type": "text/csv",
                "artifact_digest": digest,
                "artifact_size_bytes": size,
            }))
        })
        .collect::<Result<Vec<_>>>()?;
    entries.sort_by(|left, right| {
        left["relative_path"]
            .as_str()
            .cmp(&right["relative_path"].as_str())
    });
    let manifest = serde_json::json!({
        "manifest_format": PANEL_FACE_SHEET_MANIFEST_FORMAT,
        "filename_encoding": PANEL_FACE_SHEET_FILENAME_ENCODING,
        "entries": entries,
    });
    serde_json::to_vec_pretty(&manifest).context("Failed to serialize panel face-sheet manifest")
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PriorPanelManifest {
    manifest_format: String,
    filename_encoding: String,
    entries: Vec<PriorPanelManifestEntry>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PriorPanelManifestEntry {
    panel_id: String,
    relative_path: String,
    artifact_media_type: String,
    artifact_digest: String,
    artifact_size_bytes: u64,
}

#[derive(Debug)]
struct PriorPanelArtifactBinding {
    artifact_digest: String,
    artifact_size_bytes: u64,
}

fn panel_manifest_owned_artifacts(
    manifest_bytes: &[u8],
) -> Result<BTreeMap<String, PriorPanelArtifactBinding>> {
    let manifest: PriorPanelManifest = serde_json::from_slice(manifest_bytes)
        .context("Failed to parse prior panel face-sheet manifest")?;
    artifact_set::admit(
        "panel face-sheet manifest",
        &manifest.manifest_format,
        PANEL_FACE_SHEET_MANIFEST_FORMAT,
    )?;
    artifact_set::admit(
        "panel face-sheet filename encoding",
        &manifest.filename_encoding,
        PANEL_FACE_SHEET_FILENAME_ENCODING,
    )?;

    let mut artifacts = BTreeMap::new();
    let mut panel_ids = BTreeSet::new();
    let mut previous_relative_path: Option<&str> = None;
    for entry in &manifest.entries {
        if let Some(previous) = previous_relative_path {
            anyhow::ensure!(
                previous < entry.relative_path.as_str(),
                "prior panel face-sheet manifest entries must be strictly ordered by relative_path"
            );
        }
        previous_relative_path = Some(&entry.relative_path);

        let file_name = entry
            .relative_path
            .strip_prefix("panels/")
            .with_context(|| {
                format!(
                    "prior panel face-sheet manifest path '{}' is not under panels/",
                    entry.relative_path
                )
            })?;
        preflight_panel_face_sheet_file_name(file_name)?;
        let expected_file_name = encode_panel_face_sheet_filename(&entry.panel_id)?;
        anyhow::ensure!(
            file_name == expected_file_name,
            "prior panel face-sheet manifest path '{}' does not match panel_id '{}'",
            entry.relative_path,
            entry.panel_id
        );
        anyhow::ensure!(
            entry.artifact_media_type == "text/csv",
            "prior panel face-sheet manifest artifact '{}' has unsupported artifact_media_type",
            entry.relative_path
        );
        let digest = entry.artifact_digest.strip_prefix("sha256:").context(
            "prior panel face-sheet manifest artifact_digest must use the sha256 algorithm",
        )?;
        anyhow::ensure!(
            digest.len() == 64
                && digest
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f')),
            "prior panel face-sheet manifest artifact '{}' has malformed artifact_digest",
            entry.relative_path
        );
        anyhow::ensure!(
            panel_ids.insert(entry.panel_id.as_str()),
            "prior panel face-sheet manifest duplicates panel_id '{}'",
            entry.panel_id
        );
        anyhow::ensure!(
            artifacts
                .insert(
                    file_name.to_string(),
                    PriorPanelArtifactBinding {
                        artifact_digest: entry.artifact_digest.clone(),
                        artifact_size_bytes: entry.artifact_size_bytes,
                    },
                )
                .is_none(),
            "prior panel face-sheet manifest names duplicate artifact '{}'",
            entry.relative_path
        );
    }
    Ok(artifacts)
}

/// The panel writer's ownership checks, read-only and path-based
/// (RT-ARCH-771): a dry-run, and commit before its first write, refuse a
/// prior panel directory the writer would refuse. The writer repeats the
/// checks on anchored directory handles when it publishes.
pub(crate) fn preflight_panel_face_sheets(output: &Path) -> Result<()> {
    let output = normalized_artifact_output_root(output);
    let panels_path = output.join("panels");
    match std::fs::symlink_metadata(&panels_path) {
        Ok(metadata) if metadata.file_type().is_symlink() => anyhow::bail!(
            "Failed to anchor artifact directory '{}' without following a symlink",
            panels_path.display()
        ),
        Ok(metadata) if metadata.is_dir() => {
            let mut names = BTreeSet::new();
            for entry in std::fs::read_dir(&panels_path)
                .context("Failed to enumerate anchored panel artifact directory")?
            {
                let entry =
                    entry.context("Failed to enumerate anchored panel artifact directory")?;
                let name = entry.file_name();
                let metadata = std::fs::symlink_metadata(entry.path())
                    .context("Failed to inspect anchored panel artifact entry")?;
                if !metadata.file_type().is_file() {
                    anyhow::bail!(
                        "panel artifact directory contains a non-owned or non-regular entry {:?}",
                        name
                    );
                }
                let name = name.to_str().ok_or_else(|| {
                    anyhow::anyhow!(
                        "panel artifact directory contains a non-owned non-UTF-8 entry {:?}",
                        name
                    )
                })?;
                names.insert(name.to_string());
            }
            let manifest_bytes = if names.contains(PANEL_FACE_SHEET_MANIFEST_NAME) {
                Some(
                    std::fs::read(panels_path.join(PANEL_FACE_SHEET_MANIFEST_NAME))
                        .context("Failed to read prior panel face-sheet manifest")?,
                )
            } else {
                None
            };
            for (file_name, binding) in
                validate_prior_panel_inventory(&names, manifest_bytes.as_deref())?
            {
                let bytes = std::fs::read(panels_path.join(&file_name)).with_context(|| {
                    format!("Failed to read prior panel face-sheet artifact '{file_name}'")
                })?;
                anyhow::ensure!(
                    u64::try_from(bytes.len()).ok() == Some(binding.artifact_size_bytes),
                    "prior panel face-sheet artifact '{file_name}' does not match manifest artifact_size_bytes"
                );
                anyhow::ensure!(
                    format!("sha256:{:x}", Sha256::digest(&bytes)) == binding.artifact_digest,
                    "prior panel face-sheet artifact '{file_name}' does not match manifest artifact_digest"
                );
            }
        }
        Ok(_) => anyhow::bail!(
            "panel face-sheet target '{}' is not a directory",
            panels_path.display()
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(error)
                .with_context(|| format!("Failed to preflight {}", panels_path.display()))
        }
    }
    for reserved in [".computwin-panels-v1.staged", ".computwin-panels-v1.backup"] {
        let path = output.join(reserved);
        match std::fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Ok(_) => anyhow::bail!(
                "panel face-sheet publication found stale owned path '{}'",
                path.display()
            ),
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Failed to preflight {}", path.display()))
            }
        }
    }
    Ok(())
}

fn validate_prior_panel_inventory(
    actual_names: &BTreeSet<String>,
    manifest_bytes: Option<&[u8]>,
) -> Result<BTreeMap<String, PriorPanelArtifactBinding>> {
    if actual_names.is_empty() {
        return Ok(BTreeMap::new());
    }
    let manifest_bytes = manifest_bytes.context(
        "non-empty panel artifact directory has no prior manifest and is not owned by CompuTwin",
    )?;
    let artifacts = panel_manifest_owned_artifacts(manifest_bytes)?;
    let expected_names = artifacts
        .keys()
        .cloned()
        .chain(std::iter::once(PANEL_FACE_SHEET_MANIFEST_NAME.to_string()))
        .collect::<BTreeSet<_>>();
    if let Some(unowned) = actual_names.difference(&expected_names).next() {
        anyhow::bail!(
            "panel artifact directory entry '{unowned}' is not named by its prior manifest"
        );
    }
    if let Some(missing) = expected_names.difference(actual_names).next() {
        anyhow::bail!("prior panel face-sheet manifest names missing artifact entry '{missing}'");
    }
    Ok(artifacts)
}

#[cfg(unix)]
fn write_prepared_panel_face_sheets(
    output: &Path,
    prepared: &[PreparedPanelArtifact],
) -> Result<Vec<PathBuf>> {
    use std::fs::File;
    use std::os::unix::fs::MetadataExt;

    use rustix::fs::{
        fsync, mkdirat, open, openat, statat, unlinkat, AtFlags, Dir, FileType, Mode, OFlags,
    };
    #[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
    use rustix::fs::{renameat_with, RenameFlags};

    const PANELS_NAME: &str = "panels";
    const STAGED_NAME: &str = ".computwin-panels-v1.staged";
    const BACKUP_NAME: &str = ".computwin-panels-v1.backup";

    fn rustix_io(error: rustix::io::Errno) -> std::io::Error {
        std::io::Error::from_raw_os_error(error.raw_os_error())
    }

    fn directory_identity(directory: &File) -> Result<(u64, u64)> {
        let metadata = directory
            .metadata()
            .context("Failed to inspect anchored artifact directory")?;
        if !metadata.is_dir() {
            anyhow::bail!("anchored artifact path is not a directory");
        }
        Ok((metadata.dev(), metadata.ino()))
    }

    fn open_directory(path: &Path) -> Result<File> {
        open(
            path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map(File::from)
        .map_err(rustix_io)
        .with_context(|| {
            format!(
                "Failed to anchor artifact directory '{}' without following a symlink",
                path.display()
            )
        })
    }

    fn open_child_directory(parent: &File, name: &str, path: &Path) -> Result<File> {
        openat(
            parent,
            name,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map(File::from)
        .map_err(rustix_io)
        .with_context(|| {
            format!(
                "Failed to anchor artifact directory '{}' without following a symlink",
                path.display()
            )
        })
    }

    fn child_type(parent: &File, name: &str, path: &Path) -> Result<Option<FileType>> {
        match statat(parent, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(metadata) => Ok(Some(FileType::from_raw_mode(metadata.st_mode))),
            Err(rustix::io::Errno::NOENT) => Ok(None),
            Err(error) => Err(rustix_io(error))
                .with_context(|| format!("Failed to preflight {}", path.display())),
        }
    }

    fn clean_staged_directory(
        output_directory: &File,
        staged_directory: &File,
        prepared: &[PreparedPanelArtifact],
    ) {
        for sheet in prepared {
            let _ = unlinkat(staged_directory, sheet.file_name.as_str(), AtFlags::empty());
        }
        let _ = unlinkat(output_directory, STAGED_NAME, AtFlags::REMOVEDIR);
    }

    fn owned_panel_entry_names(directory: &File) -> Result<Vec<std::ffi::CString>> {
        use std::io::Read as _;

        let mut entries = Dir::read_from(directory)
            .map_err(rustix_io)
            .context("Failed to enumerate anchored panel artifact directory")?;
        let mut names = Vec::new();
        let mut actual_names = BTreeSet::new();
        while let Some(entry) = entries.read() {
            let entry = entry
                .map_err(rustix_io)
                .context("Failed to enumerate anchored panel artifact directory")?;
            let name = entry.file_name();
            if matches!(name.to_bytes(), b"." | b"..") {
                continue;
            }
            let bytes = name.to_bytes();
            let metadata = statat(directory, name, AtFlags::SYMLINK_NOFOLLOW)
                .map_err(rustix_io)
                .context("Failed to inspect anchored panel artifact entry")?;
            if !FileType::from_raw_mode(metadata.st_mode).is_file() {
                anyhow::bail!(
                    "panel artifact directory contains a non-owned or non-regular entry {:?}",
                    name
                );
            }
            let utf8_name = std::str::from_utf8(bytes).map_err(|_| {
                anyhow::anyhow!(
                    "panel artifact directory contains a non-owned non-UTF-8 entry {:?}",
                    name
                )
            })?;
            actual_names.insert(utf8_name.to_string());
            names.push(name.to_owned());
        }
        let manifest_bytes = if actual_names.contains(PANEL_FACE_SHEET_MANIFEST_NAME) {
            let mut manifest = openat(
                directory,
                PANEL_FACE_SHEET_MANIFEST_NAME,
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map(File::from)
            .map_err(rustix_io)
            .context(
                "Failed to open prior panel face-sheet manifest without following a symlink",
            )?;
            let mut bytes = Vec::new();
            manifest
                .read_to_end(&mut bytes)
                .context("Failed to read prior panel face-sheet manifest")?;
            Some(bytes)
        } else {
            None
        };
        let artifacts = validate_prior_panel_inventory(&actual_names, manifest_bytes.as_deref())?;
        for (file_name, binding) in artifacts {
            let mut artifact = openat(
                directory,
                file_name.as_str(),
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map(File::from)
            .map_err(rustix_io)
            .with_context(|| {
                format!(
                    "Failed to open prior panel face-sheet artifact '{file_name}' without following a symlink"
                )
            })?;
            anyhow::ensure!(
                artifact.metadata()?.is_file(),
                "prior panel face-sheet artifact '{file_name}' is not a regular file"
            );

            let mut hasher = Sha256::new();
            let mut size = 0u64;
            let mut buffer = [0u8; 64 * 1024];
            loop {
                let read = artifact.read(&mut buffer).with_context(|| {
                    format!("Failed to read prior panel face-sheet artifact '{file_name}'")
                })?;
                if read == 0 {
                    break;
                }
                size = size
                    .checked_add(read as u64)
                    .context("prior panel face-sheet artifact byte count exceeds u64")?;
                hasher.update(&buffer[..read]);
            }
            anyhow::ensure!(
                size == binding.artifact_size_bytes,
                "prior panel face-sheet artifact '{file_name}' does not match manifest artifact_size_bytes"
            );
            let digest = format!("sha256:{:x}", hasher.finalize());
            anyhow::ensure!(
                digest == binding.artifact_digest,
                "prior panel face-sheet artifact '{file_name}' does not match manifest artifact_digest"
            );
        }
        Ok(names)
    }

    fn remove_owned_panel_entries(directory: &File) -> Result<()> {
        for name in owned_panel_entry_names(directory)? {
            unlinkat(directory, &name, AtFlags::empty())
                .map_err(rustix_io)
                .context("Failed to remove retired panel artifact entry")?;
        }
        Ok(())
    }

    let output = normalized_artifact_output_root(output);
    std::fs::create_dir_all(&output)
        .with_context(|| format!("Failed to create {}", output.display()))?;
    let output_directory = open_directory(&output)?;
    let output_identity = directory_identity(&output_directory)?;
    let panels_path = output.join(PANELS_NAME);
    let staged_path = output.join(STAGED_NAME);
    let backup_path = output.join(BACKUP_NAME);

    let prior_panels_directory = match child_type(&output_directory, PANELS_NAME, &panels_path)? {
        Some(kind) if kind.is_dir() => Some(open_child_directory(
            &output_directory,
            PANELS_NAME,
            &panels_path,
        )?),
        Some(kind) if kind.is_symlink() => anyhow::bail!(
            "Failed to anchor artifact directory '{}' without following a symlink",
            panels_path.display()
        ),
        Some(_) => anyhow::bail!(
            "panel face-sheet target '{}' is not a directory",
            panels_path.display()
        ),
        None => None,
    };
    let prior_panels_identity = prior_panels_directory
        .as_ref()
        .map(directory_identity)
        .transpose()?;
    if let Some(prior_panels) = &prior_panels_directory {
        owned_panel_entry_names(prior_panels)?;
    }
    for (name, path) in [(STAGED_NAME, &staged_path), (BACKUP_NAME, &backup_path)] {
        if child_type(&output_directory, name, path)?.is_some() {
            anyhow::bail!(
                "panel face-sheet publication found stale owned path '{}'",
                path.display()
            );
        }
    }

    match mkdirat(
        &output_directory,
        STAGED_NAME,
        Mode::RWXU | Mode::RGRP | Mode::XGRP | Mode::ROTH | Mode::XOTH,
    ) {
        Ok(()) => {}
        Err(error) => {
            return Err(rustix_io(error))
                .with_context(|| format!("Failed to create {}", staged_path.display()));
        }
    }
    let staged_directory = open_child_directory(&output_directory, STAGED_NAME, &staged_path)?;
    let staged_identity = directory_identity(&staged_directory)?;

    let staged = (|| -> Result<()> {
        for sheet in prepared {
            let staged_artifact_path = staged_path.join(&sheet.file_name);
            let file = openat(
                &staged_directory,
                sheet.file_name.as_str(),
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::RUSR | Mode::WUSR,
            )
            .map(File::from)
            .map_err(rustix_io)
            .with_context(|| format!("Failed to create {}", staged_artifact_path.display()))?;
            if !file.metadata()?.is_file() {
                anyhow::bail!(
                    "staged panel face sheet '{}' is not a regular file",
                    staged_artifact_path.display()
                );
            }
            let mut file = file;
            write_sheet(&mut file, sheet)
                .with_context(|| format!("Failed to write {}", staged_artifact_path.display()))?;
            file.sync_all()
                .with_context(|| format!("Failed to sync {}", staged_artifact_path.display()))?;
        }
        fsync(&staged_directory)
            .map_err(rustix_io)
            .with_context(|| format!("Failed to sync {}", staged_path.display()))?;
        Ok(())
    })();
    if let Err(error) = staged {
        clean_staged_directory(&output_directory, &staged_directory, prepared);
        return Err(error);
    }

    let mut staged_is_unpublished = true;
    let published = (|| -> Result<()> {
        let live_output = open_directory(&output)?;
        if directory_identity(&live_output)? != output_identity {
            anyhow::bail!("authorized artifact output directory changed before panel publication");
        }
        let live_staged = open_child_directory(&live_output, STAGED_NAME, &staged_path)?;
        if directory_identity(&live_staged)? != staged_identity {
            anyhow::bail!("staged panel artifact directory changed before publication");
        }
        match (
            prior_panels_identity,
            child_type(&live_output, PANELS_NAME, &panels_path)?,
        ) {
            (Some(expected), Some(kind)) if kind.is_dir() => {
                let live_panels = open_child_directory(&live_output, PANELS_NAME, &panels_path)?;
                if directory_identity(&live_panels)? != expected {
                    anyhow::bail!("authorized panel artifact directory changed before publication");
                }
            }
            (None, None) => {}
            _ => anyhow::bail!("authorized panel artifact path changed before publication"),
        }

        let moved_prior = prior_panels_directory.is_some();
        let retired_name: &str = if moved_prior {
            #[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
            {
                renameat_with(
                    &output_directory,
                    STAGED_NAME,
                    &output_directory,
                    PANELS_NAME,
                    RenameFlags::EXCHANGE,
                )
                .map_err(rustix_io)
                .with_context(|| format!("Failed to exchange {}", panels_path.display()))?;
                staged_is_unpublished = false;
                STAGED_NAME
            }
            #[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
            {
                anyhow::bail!(
                    "existing panel artifact set replacement requires an atomic exchange filesystem primitive on this platform"
                )
            }
        } else {
            #[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
            {
                renameat_with(
                    &output_directory,
                    STAGED_NAME,
                    &output_directory,
                    PANELS_NAME,
                    RenameFlags::NOREPLACE,
                )
                .map_err(rustix_io)
                .with_context(|| {
                    format!(
                        "Failed to publish {} without replacing an entry that appeared concurrently",
                        panels_path.display()
                    )
                })?;
                staged_is_unpublished = false;
                ""
            }
            #[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
            {
                anyhow::bail!(
                    "fresh panel publication requires an atomic no-replace filesystem primitive on this platform"
                )
            }
        };

        fsync(&output_directory)
            .map_err(rustix_io)
            .with_context(|| format!("Failed to sync {}", output.display()))?;

        let live_output = open_directory(&output)?;
        if directory_identity(&live_output)? != output_identity {
            anyhow::bail!("authorized artifact output directory changed during panel publication");
        }
        let live_panels = open_child_directory(&live_output, PANELS_NAME, &panels_path)?;
        if directory_identity(&live_panels)? != staged_identity {
            anyhow::bail!("published panel artifact directory changed during publication");
        }

        if let Some(prior_panels) = &prior_panels_directory {
            remove_owned_panel_entries(prior_panels)?;
            unlinkat(&output_directory, retired_name, AtFlags::REMOVEDIR)
                .map_err(rustix_io)
                .with_context(|| {
                    format!(
                        "Failed to remove retired panel artifact directory '{}'",
                        output.join(retired_name).display()
                    )
                })?;
            fsync(&output_directory)
                .map_err(rustix_io)
                .with_context(|| format!("Failed to sync {}", output.display()))?;
        }
        Ok(())
    })();
    if let Err(error) = published {
        if staged_is_unpublished
            && child_type(&output_directory, STAGED_NAME, &staged_path)
                .ok()
                .flatten()
                .is_some()
        {
            clean_staged_directory(&output_directory, &staged_directory, prepared);
        }
        return Err(error);
    }

    Ok(prepared
        .iter()
        .map(|sheet| panels_path.join(&sheet.file_name))
        .collect())
}

#[cfg(not(unix))]
fn write_prepared_panel_face_sheets(
    output: &Path,
    prepared: &[PreparedPanelArtifact],
) -> Result<Vec<PathBuf>> {
    // The portable fallback supports fresh publication only. Existing panel
    // artifact set replacement requires Unix anchored filesystem operations;
    // a path-based fallback cannot safely prove ownership across replacement.
    let output = normalized_artifact_output_root(output);
    if std::fs::symlink_metadata(&output).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        anyhow::bail!("authorized artifact output may not be a symlink");
    }
    std::fs::create_dir_all(&output)
        .with_context(|| format!("Failed to create {}", output.display()))?;
    const PANELS_NAME: &str = "panels";
    const STAGED_NAME: &str = ".computwin-panels-v1.staged";
    const BACKUP_NAME: &str = ".computwin-panels-v1.backup";

    let panels_path = output.join(PANELS_NAME);
    let staged_path = output.join(STAGED_NAME);
    let backup_path = output.join(BACKUP_NAME);
    if std::fs::symlink_metadata(&panels_path)
        .is_ok_and(|metadata| metadata.file_type().is_symlink())
    {
        anyhow::bail!("authorized panel artifact directory may not be a symlink");
    }
    match std::fs::symlink_metadata(&panels_path) {
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => anyhow::bail!(
            "existing panel artifact set replacement requires Unix anchored filesystem operations"
        ),
        Ok(_) => anyhow::bail!(
            "panel face-sheet target '{}' is not a directory",
            panels_path.display()
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(error)
                .with_context(|| format!("Failed to preflight {}", panels_path.display()));
        }
    }
    for reserved in [&staged_path, &backup_path] {
        match std::fs::symlink_metadata(reserved) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Ok(_) => anyhow::bail!(
                "panel face-sheet publication found stale owned path '{}'",
                reserved.display()
            ),
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Failed to preflight {}", reserved.display()));
            }
        }
    }
    let output_canonical = output
        .canonicalize()
        .with_context(|| format!("Failed to resolve {}", output.display()))?;
    std::fs::create_dir(&staged_path)
        .with_context(|| format!("Failed to create {}", staged_path.display()))?;
    let staged_canonical = staged_path
        .canonicalize()
        .with_context(|| format!("Failed to resolve {}", staged_path.display()))?;
    if staged_canonical.parent() != Some(output_canonical.as_path()) {
        let _ = std::fs::remove_dir(&staged_path);
        anyhow::bail!("staged panel artifact directory escapes the authorized output root");
    }

    let stage_result = (|| -> Result<()> {
        for sheet in prepared {
            let staged_artifact_path = staged_path.join(&sheet.file_name);
            let mut staged_artifact = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&staged_artifact_path)
                .with_context(|| format!("Failed to create {}", staged_artifact_path.display()))?;
            write_sheet(&mut staged_artifact, sheet)
                .with_context(|| format!("Failed to write {}", staged_artifact_path.display()))?;
            staged_artifact
                .sync_all()
                .with_context(|| format!("Failed to sync {}", staged_artifact_path.display()))?;
        }
        Ok(())
    })();
    if let Err(error) = stage_result {
        return Err(error.context(format!(
            "staged panel artifact data was retained at '{}'",
            staged_path.display()
        )));
    }

    if output
        .canonicalize()
        .with_context(|| format!("Failed to resolve {}", output.display()))?
        != output_canonical
    {
        anyhow::bail!(
            "authorized artifact output directory changed before panel publication; staged data was retained at '{}'",
            staged_path.display()
        );
    }

    match std::fs::symlink_metadata(&panels_path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Ok(_) => {
            anyhow::bail!(
                "panel face-sheet target '{}' appeared before publication; staged data was retained at '{}'",
                panels_path.display(),
                staged_path.display()
            );
        }
        Err(error) => {
            return Err(error)
                .with_context(|| format!("Failed to recheck {}", panels_path.display()));
        }
    };
    if let Err(error) = std::fs::rename(&staged_path, &panels_path) {
        return Err(error).with_context(|| {
            format!(
                "Failed to publish {}; staged data was retained at '{}'",
                panels_path.display(),
                staged_path.display()
            )
        });
    }

    Ok(prepared
        .iter()
        .map(|sheet| panels_path.join(&sheet.file_name))
        .collect())
}

fn public_cable_id(cable: &MvCable) -> &str {
    cable.id.as_str()
}

struct ArtifactEndpoint<'a> {
    device: &'a str,
    port: Cow<'a, str>,
    /// The rack that carries the owner of a fabric terminal, which no device or panel row
    /// states (RT-ARCH-803). `None` for a device port or a panel face.
    terminal_rack: Option<&'a str>,
}

impl ArtifactEndpoint<'_> {
    /// The vendor faceplate label of this end's port, or empty where the specification does
    /// not number it (RT-ARCH-813). The label is never derived from the port name.
    fn faceplate_label<'v>(&self, view: &'v MaterializedView) -> &'v str {
        view.faceplate_labels
            .get(self.port.as_ref())
            .map_or("", String::as_str)
    }

    /// The rack and rack unit of this end: the owner's placement, else the rack that carries it.
    fn location(&self, view: &MaterializedView) -> (String, String) {
        let (rack, u) = labels::endpoint_location(view, self.device);
        match self.terminal_rack {
            Some(above) if rack.is_empty() => (above.to_owned(), u),
            _ => (rack, u),
        }
    }
}

/// The owner of a fabric terminal: the part a cord ends on (a UPS, a PDU, a power inlet, a
/// board, a package, a die) and the rack that carries it, if any.
#[derive(Debug, Clone, Copy)]
struct ArtifactTerminalOwner<'a> {
    owner: &'a str,
    rack: Option<&'a str>,
}

/// Exact indices consumed by construction-artifact egress.
///
/// The trusted witness proves the materialization pass, but artifact egress
/// still checks every fact it dereferences. This makes the writer fail closed
/// if a future validator version accidentally admits incomplete or
/// contradictory physical evidence.
#[derive(Debug)]
struct ArtifactFacts<'a> {
    connector_indices: HashMap<&'a ConnectorId, usize>,
    port_owners: HashMap<&'a str, ArtifactPortOwner<'a>>,
    panel_indices: HashMap<&'a str, usize>,
    panel_port_owners: HashMap<&'a str, ArtifactPanelPortOwner>,
    /// Fabric terminals by vertex path, which a cable end names as it names a device port.
    terminal_owners: HashMap<String, ArtifactTerminalOwner<'a>>,
}

#[derive(Debug, Clone, Copy)]
struct ArtifactPanelPortOwner {
    panel_index: usize,
    position: u32,
    side: PanelSide,
}

#[derive(Debug, Clone, Copy)]
struct ArtifactPortOwner<'a> {
    device_index: usize,
    port: &'a fabric_model::PortDef,
}

impl<'a> ArtifactFacts<'a> {
    fn validate(view: &'a MaterializedView) -> Result<Self> {
        work_observation::facts_validated();
        let mut port_owners = HashMap::new();
        let mut device_paths = BTreeSet::new();
        for (device_index, device) in view.devices.iter().enumerate() {
            if device.path.trim().is_empty() {
                anyhow::bail!("artifact egress requires a non-empty typed device identity");
            }
            if !device_paths.insert(device.path.as_str()) {
                anyhow::bail!(
                    "artifact egress found duplicate typed device identity '{}'",
                    device.path
                );
            }
            match &device.node_kind {
                NodeKind::Switch | NodeKind::Gpu | NodeKind::NvSwitch => {
                    if device.device_type != "switch"
                        || device.tier.as_deref().is_none_or(str::is_empty)
                    {
                        anyhow::bail!(
                            "artifact egress device '{}' has contradictory typed switch kind/type/tier evidence",
                            device.path
                        );
                    }
                }
                NodeKind::Compute => {
                    if device.device_type != "compute" || device.tier.is_some() {
                        anyhow::bail!(
                            "artifact egress device '{}' has contradictory typed compute kind/type/tier evidence",
                            device.path
                        );
                    }
                }
                ref kind => {
                    anyhow::bail!(
                        "artifact egress device '{}' carries non-device hierarchy kind {:?}",
                        device.path,
                        kind
                    );
                }
            }
            let expected_interface_ports =
                usize::try_from(device.num_ports).with_context(|| {
                    format!(
                        "artifact egress device '{}' interface count does not fit this platform",
                        device.path
                    )
                })?;
            if device.ports.len() != expected_interface_ports {
                anyhow::bail!(
                    "artifact egress device '{}' declares {} interface ports but preserves {} exact PortDefs",
                    device.path,
                    device.num_ports,
                    device.ports.len()
                );
            }
            if !matches!(device.node_kind, NodeKind::Compute) && !device.nvlink_ports.is_empty() {
                anyhow::bail!(
                    "artifact egress non-compute device '{}' carries a compute NVLink port bank",
                    device.path
                );
            }
            for (expected_index, port) in device.ports.iter().enumerate() {
                let expected_index = u32::try_from(expected_index).with_context(|| {
                    format!(
                        "artifact egress device '{}' interface ordinal overflows u32",
                        device.path
                    )
                })?;
                if port.index != expected_index {
                    anyhow::bail!(
                        "artifact egress device '{}' interface PortDef '{}' has index {}, expected {}",
                        device.path,
                        port.path,
                        port.index,
                        expected_index
                    );
                }
            }
            for (expected_index, port) in device.nvlink_ports.iter().enumerate() {
                let expected_index = u32::try_from(expected_index).with_context(|| {
                    format!(
                        "artifact egress device '{}' NVLink ordinal overflows u32",
                        device.path
                    )
                })?;
                if port.index != expected_index {
                    anyhow::bail!(
                        "artifact egress device '{}' NVLink PortDef '{}' has index {}, expected {}",
                        device.path,
                        port.path,
                        port.index,
                        expected_index
                    );
                }
            }
            for port in device.all_ports() {
                if port.path.trim().is_empty() {
                    anyhow::bail!(
                        "artifact egress device '{}' has an empty PortDef identity",
                        device.path
                    );
                }
                if let Some(previous) =
                    port_owners.insert(port.path.as_str(), ArtifactPortOwner { device_index, port })
                {
                    anyhow::bail!(
                        "artifact egress PortDef identity '{}' is owned by both '{}' and '{}'",
                        port.path,
                        view.devices[previous.device_index].path,
                        device.path
                    );
                }
            }
        }

        let mut panel_indices = HashMap::new();
        let mut panel_port_owners = HashMap::new();
        for (panel_index, panel) in view.panels.iter().enumerate() {
            if panel.id.trim().is_empty() {
                anyhow::bail!("artifact egress requires a non-empty typed panel identity");
            }
            if panel_indices
                .insert(panel.id.as_str(), panel_index)
                .is_some()
            {
                anyhow::bail!(
                    "artifact egress found duplicate typed panel identity '{}'",
                    panel.id
                );
            }
            if panel.port_indexing == PanelPortIndexing::Ordered {
                for (side, ports, capacity) in [
                    (PanelSide::Front, &panel.ports_front, panel.positions),
                    (
                        PanelSide::Back,
                        &panel.ports_back,
                        panel.back_positions.unwrap_or(panel.positions),
                    ),
                ] {
                    if capacity == 0 || ports.len() != capacity as usize {
                        anyhow::bail!(
                            "artifact egress ordered panel '{}' {} inventory does not match capacity {}",
                            panel.id, side.as_str(), capacity
                        );
                    }
                    for (position, identity) in ports.iter().enumerate() {
                        if identity.trim().is_empty()
                            || port_owners.contains_key(identity.as_str())
                            || panel_port_owners
                                .insert(
                                    identity.as_str(),
                                    ArtifactPanelPortOwner {
                                        panel_index,
                                        position: position as u32,
                                        side,
                                    },
                                )
                                .is_some()
                        {
                            anyhow::bail!(
                                "artifact egress panel '{}' has empty or multiply owned terminal identity '{}'",
                                panel.id, identity
                            );
                        }
                    }
                }
            }
        }

        let mut terminal_owners = HashMap::new();
        if let Some(topology) = &view.internal_topology {
            let hierarchy = fabric_model::types::GraphHierarchyIndex::build(&topology.hierarchy)
                .map_err(|error| anyhow::anyhow!("artifact egress hierarchy: {error}"))?;
            let owners = topology
                .fabric_terminal_owners(&hierarchy)
                .map_err(|error| anyhow::anyhow!("artifact egress fabric terminal: {error}"))?;
            for (path, owner) in owners {
                let rack = fabric_model::cable_naming::owner_rack(&hierarchy, owner)
                    .map_err(|error| anyhow::anyhow!("artifact egress fabric terminal: {error}"))?;
                if port_owners.contains_key(path.as_str())
                    || panel_port_owners.contains_key(path.as_str())
                    || terminal_owners
                        .insert(path.clone(), ArtifactTerminalOwner { owner, rack })
                        .is_some()
                {
                    anyhow::bail!(
                        "artifact egress fabric terminal '{path}' is also a port or another terminal"
                    );
                }
            }
        }

        let mut connector_indices = HashMap::new();
        for (connector_index, connector) in view.connectors.iter().enumerate() {
            if connector_indices
                .insert(&connector.id, connector_index)
                .is_some()
            {
                anyhow::bail!(
                    "artifact egress found duplicate connector identity '{}'",
                    connector.id
                );
            }
        }
        for connector in &view.connectors {
            if connector.connector_type.trim().is_empty()
                || connector.connector_type.trim() != connector.connector_type
            {
                anyhow::bail!(
                    "artifact egress connector '{}' has a missing or non-canonical connector type",
                    connector.id
                );
            }
            if connector.capacity == 0 {
                anyhow::bail!(
                    "artifact egress connector '{}' has zero physical capacity",
                    connector.id
                );
            }

            match (&connector.bind_port, &connector.id) {
                (Some(bind_port), _) => {
                    if let Some(owner) = panel_port_owners.get(bind_port.as_str()) {
                        let panel = &view.panels[owner.panel_index];
                        // Ordered schedules declare one profile per position.
                        let expected = match owner.side {
                            PanelSide::Front => panel.front_connector_type_at(owner.position),
                            PanelSide::Back => panel.back_connector_type_at(owner.position),
                        }
                        .unwrap_or(&panel.connector_type);
                        if connector.connector_type != expected {
                            anyhow::bail!(
                                "artifact egress panel terminal '{}' connector '{}' contradicts declared '{}'",
                                bind_port, connector.connector_type, expected
                            );
                        }
                    } else if !port_owners.contains_key(bind_port.as_str())
                        && !terminal_owners.contains_key(bind_port.as_str())
                    {
                        anyhow::bail!(
                            "artifact egress connector '{}' references unknown exact PortDef identity '{}'",
                            connector.id,
                            bind_port
                        );
                    }
                }
                (None, ConnectorId::PanelFace(face)) => {
                    let panel_index = panel_indices
                        .get(face.panel_path.as_str())
                        .copied()
                        .ok_or_else(|| {
                            anyhow::anyhow!(
                                "artifact egress connector '{}' references unknown exact panel '{}'",
                                connector.id,
                                face.panel_path
                            )
                        })?;
                    let panel = &view.panels[panel_index];
                    let capacity = match face.side {
                        PanelSide::Front => panel.positions,
                        PanelSide::Back => panel.back_positions.unwrap_or(panel.positions),
                    };
                    if panel.port_indexing == PanelPortIndexing::Ordered {
                        anyhow::bail!(
                            "artifact egress ordered panel '{}' requires an exact terminal binding",
                            panel.id
                        );
                    }
                    if face.position >= capacity {
                        anyhow::bail!(
                            "artifact egress connector '{}' position {} exceeds panel '{}' capacity {}",
                            connector.id,
                            face.position,
                            face.panel_path,
                            capacity
                        );
                    }
                }
                (None, ConnectorId::Direct(_) | ConnectorId::Opaque(_)) => {
                    anyhow::bail!(
                        "artifact egress connector '{}' has no exact PortDef binding",
                        connector.id
                    );
                }
            }
        }

        let facts = Self {
            connector_indices,
            port_owners,
            panel_indices,
            panel_port_owners,
            terminal_owners,
        };
        let mut public_cable_ids = BTreeSet::new();
        // RT-ARCH-105: each assembly keeps one identity distinct from every
        // binary cable, and every mated terminal resolves to an exact face.
        for assembly in &view.cable_assemblies {
            assembly
                .validate_shape()
                .map_err(|error| anyhow::anyhow!("artifact egress {error}"))?;
            if !public_cable_ids.insert(assembly.id.as_str()) {
                anyhow::bail!(
                    "artifact egress found duplicate cable assembly identity '{}'",
                    assembly.id
                );
            }
            for terminal in &assembly.terminals {
                if let fabric_model::cable_assembly::AssemblyTermination::Mated {
                    bind_port, ..
                } = &terminal.termination
                {
                    facts.assembly_endpoint(view, bind_port)?;
                }
            }
        }
        for cable in &view.cables {
            let cable_id = public_cable_id(cable);
            if cable_id.trim().is_empty() || cable_id.trim() != cable_id {
                anyhow::bail!(
                    "artifact egress cable '{}' has a missing or non-canonical public identity",
                    cable.id
                );
            }
            if !public_cable_ids.insert(cable_id) {
                anyhow::bail!("artifact egress found duplicate public cable identity '{cable_id}'");
            }
            if cable.connector_a == cable.connector_b {
                anyhow::bail!(
                    "artifact egress cable '{cable_id}' uses the same connector at both ends"
                );
            }
            if cable.strand_count == 0 {
                anyhow::bail!("artifact egress cable '{cable_id}' has zero strands");
            }
            if let Some(length_m) = cable.length_m {
                if !length_m.is_finite() || length_m <= 0.0 {
                    anyhow::bail!(
                        "artifact egress cable '{cable_id}' has invalid exact length {length_m}"
                    );
                }
            }

            let a = facts.connector(view, &cable.connector_a)?;
            let b = facts.connector(view, &cable.connector_b)?;
            facts.cable_endpoint(view, &cable.connector_a)?;
            facts.cable_endpoint(view, &cable.connector_b)?;
            if a.capacity != b.capacity || u16::from(a.capacity) != cable.strand_count {
                anyhow::bail!(
                    "artifact egress cable '{cable_id}' connector capacities ({}, {}) contradict strand count {}",
                    a.capacity,
                    b.capacity,
                    cable.strand_count
                );
            }
            if a.medium != Some(cable.medium) || b.medium != Some(cable.medium) {
                anyhow::bail!(
                    "artifact egress cable '{cable_id}' connector media contradict cable medium"
                );
            }
            if a.mate_key.as_deref() != Some(cable.mate_key.as_str())
                || b.mate_key.as_deref() != Some(cable.mate_key.as_str())
            {
                anyhow::bail!(
                    "artifact egress cable '{cable_id}' connector mate keys contradict its exact mate key"
                );
            }
        }

        Ok(facts)
    }

    fn connector(
        &self,
        view: &'a MaterializedView,
        connector_id: &ConnectorId,
    ) -> Result<&'a MvConnector> {
        let index = self
            .connector_indices
            .get(connector_id)
            .copied()
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "artifact egress cable references missing connector '{}'",
                    connector_id
                )
            })?;
        view.connectors.get(index).ok_or_else(|| {
            anyhow::anyhow!(
                "artifact egress connector index for '{}' is corrupt",
                connector_id
            )
        })
    }

    fn connector_type(
        &self,
        view: &'a MaterializedView,
        connector_id: &ConnectorId,
    ) -> Result<&'a str> {
        Ok(self.connector(view, connector_id)?.connector_type.as_str())
    }

    fn panel_face(&self, connector: &MvConnector) -> Option<ArtifactPanelPortOwner> {
        if let Some(identity) = &connector.bind_port {
            return self.panel_port_owners.get(identity.as_str()).copied();
        }
        match &connector.id {
            ConnectorId::PanelFace(face) => Some(ArtifactPanelPortOwner {
                panel_index: *self.panel_indices.get(face.panel_path.as_str())?,
                position: face.position,
                side: face.side,
            }),
            _ => None,
        }
    }

    /// Exact device or panel face of one mated cable-assembly terminal.
    fn assembly_endpoint(
        &self,
        view: &'a MaterializedView,
        bind_port: &'a str,
    ) -> Result<ArtifactEndpoint<'a>> {
        if let Some(owner) = self.panel_port_owners.get(bind_port) {
            return Ok(ArtifactEndpoint {
                device: &view.panels[owner.panel_index].id,
                port: Cow::Borrowed(bind_port),
                terminal_rack: None,
            });
        }
        if let Some(terminal) = self.terminal_owners.get(bind_port) {
            return Ok(ArtifactEndpoint {
                device: terminal.owner,
                port: Cow::Borrowed(bind_port),
                terminal_rack: terminal.rack,
            });
        }
        let owner = self.port_owners.get(bind_port).copied().ok_or_else(|| {
            anyhow::anyhow!(
                "artifact egress cable assembly terminal references unknown exact PortDef identity '{bind_port}'"
            )
        })?;
        Ok(ArtifactEndpoint {
            device: view.devices[owner.device_index].path.as_str(),
            port: Cow::Borrowed(owner.port.path.as_str()),
            terminal_rack: None,
        })
    }

    fn cable_endpoint(
        &self,
        view: &'a MaterializedView,
        connector_id: &ConnectorId,
    ) -> Result<ArtifactEndpoint<'a>> {
        let connector = self.connector(view, connector_id)?;
        if let Some(bind_port) = &connector.bind_port {
            if let Some(owner) = self.panel_port_owners.get(bind_port.as_str()) {
                return Ok(ArtifactEndpoint {
                    device: &view.panels[owner.panel_index].id,
                    port: Cow::Borrowed(bind_port),
                    terminal_rack: None,
                });
            }
            if let Some(terminal) = self.terminal_owners.get(bind_port.as_str()) {
                return Ok(ArtifactEndpoint {
                    device: terminal.owner,
                    port: Cow::Borrowed(bind_port),
                    terminal_rack: terminal.rack,
                });
            }
            let owner = self
                .port_owners
                .get(bind_port.as_str())
                .copied()
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "artifact egress connector '{}' references unknown exact PortDef identity '{}'",
                        connector.id,
                        bind_port
                    )
                })?;
            let device = view.devices.get(owner.device_index).ok_or_else(|| {
                anyhow::anyhow!(
                    "artifact egress device index for connector '{}' is corrupt",
                    connector.id
                )
            })?;
            return Ok(ArtifactEndpoint {
                device: device.path.as_str(),
                port: Cow::Borrowed(owner.port.path.as_str()),
                terminal_rack: None,
            });
        }

        let ConnectorId::PanelFace(face) = &connector.id else {
            anyhow::bail!(
                "artifact egress connector '{}' has no exact PortDef binding",
                connector.id
            );
        };
        let panel_index = self
            .panel_indices
            .get(face.panel_path.as_str())
            .copied()
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "artifact egress connector '{}' references unknown exact panel '{}'",
                    connector.id,
                    face.panel_path
                )
            })?;
        let panel = view.panels.get(panel_index).ok_or_else(|| {
            anyhow::anyhow!(
                "artifact egress panel index for connector '{}' is corrupt",
                connector.id
            )
        })?;
        Ok(ArtifactEndpoint {
            device: panel.id.as_str(),
            port: Cow::Owned(format!("p{}.{}", face.position, face.side.as_str())),
            terminal_rack: None,
        })
    }
}

fn materialized_panel_positions(
    view: &MaterializedView,
    facts: &ArtifactFacts<'_>,
) -> Result<BTreeMap<String, BTreeMap<u32, [String; 4]>>> {
    let mut mate_map: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (idx, connector) in view.connectors.iter().enumerate() {
        if let Some(mate_key) = &connector.mate_key {
            mate_map.entry(mate_key.clone()).or_default().push(idx);
        }
    }

    let mut panel_positions: BTreeMap<String, BTreeMap<u32, [String; 4]>> = BTreeMap::new();
    for (idx, connector) in view.connectors.iter().enumerate() {
        let Some(face) = facts.panel_face(connector) else {
            continue;
        };
        let Some(mate_key) = &connector.mate_key else {
            continue;
        };
        let mates = mate_map.get(mate_key).ok_or_else(|| {
            anyhow::anyhow!(
                "artifact egress panel connector '{}' has an unindexed mate key '{}'",
                connector.id,
                mate_key
            )
        })?;
        if mates.len() != 2 {
            anyhow::bail!(
                "artifact egress mate key '{}' has {} connectors; exactly two are required",
                mate_key,
                mates.len()
            );
        }
        let mate_idx = mates
            .iter()
            .copied()
            .find(|mate_idx| *mate_idx != idx)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "artifact egress panel connector '{}' has no distinct mate",
                    connector.id
                )
            })?;
        let mate_connector = view.connectors.get(mate_idx).ok_or_else(|| {
            anyhow::anyhow!(
                "artifact egress mate index for connector '{}' is corrupt",
                connector.id
            )
        })?;

        let endpoint = facts.cable_endpoint(view, &mate_connector.id)?;
        let fields = panel_positions
            .entry(view.panels[face.panel_index].id.clone())
            .or_default()
            .entry(face.position)
            .or_insert_with(|| [String::new(), String::new(), String::new(), String::new()]);
        match face.side {
            PanelSide::Front => {
                fields[0] = endpoint.device.to_string();
                fields[1] = endpoint.port.into_owned();
            }
            PanelSide::Back => {
                fields[2] = endpoint.device.to_string();
                fields[3] = endpoint.port.into_owned();
            }
        }
    }

    ensure_all_panel_rows(view, &mut panel_positions);
    Ok(panel_positions)
}

fn ensure_all_panel_rows(
    view: &MaterializedView,
    panel_positions: &mut BTreeMap<String, BTreeMap<u32, [String; 4]>>,
) {
    for panel in &view.panels {
        let positions_map = panel_positions.entry(panel.id.clone()).or_default();
        for pos in 0..panel
            .positions
            .max(panel.back_positions.unwrap_or(panel.positions))
        {
            positions_map
                .entry(pos)
                .or_insert_with(|| [String::new(), String::new(), String::new(), String::new()]);
        }
    }
}

/// Test-only counts of [`ArtifactFacts::validate`] calls and BOM enumerations
/// (RT-ARCH-762). Its `#[cfg(test)]` items stay after all production code:
/// the RT-ARCH-361 scanner reads a file only up to its first `#[cfg(test)]`.
mod work_observation {
    #[cfg(not(test))]
    #[inline(always)]
    pub(crate) fn facts_validated() {}

    #[cfg(not(test))]
    #[inline(always)]
    pub(crate) fn bom_rows_built() {}

    #[cfg(test)]
    thread_local! {
        static COUNTS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
    }

    #[cfg(test)]
    pub(crate) fn facts_validated() {
        COUNTS.with(|counts| counts.set((counts.get().0 + 1, counts.get().1)));
    }

    #[cfg(test)]
    pub(crate) fn bom_rows_built() {
        COUNTS.with(|counts| counts.set((counts.get().0, counts.get().1 + 1)));
    }

    /// `(facts validations, BOM enumerations)` on this thread during `run`.
    #[cfg(test)]
    pub(crate) fn count(run: impl FnOnce()) -> (usize, usize) {
        COUNTS.with(|counts| counts.set((0, 0)));
        run();
        COUNTS.with(std::cell::Cell::get)
    }
}

#[cfg(test)]
pub(crate) mod test_fixtures {
    use fabric_model::{FabricDef, MaterializedView, Provenance, Unverified};

    /// An empty validated view, admitted through fabric-trust only (no
    /// engine dependency under this crate's sources, RT-ARCH-257).
    pub(crate) fn empty_validated_view() -> super::ValidatedMaterializedView {
        let catalog =
            fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin().unwrap();
        let root = fabric_trust::validate_fabricdef_root(
            fabric_trust::FabricDefRootSource::Generated,
            &catalog,
            Unverified::new(
                FabricDef::default(),
                Provenance::with_source("test", "fabric"),
            ),
        )
        .unwrap();
        let view: MaterializedView = serde_json::from_value(serde_json::json!({
            "units": "m", "racks": [], "panels": [], "connectors": [], "cables": [],
            "strands": [], "bundles": [], "bom": []
        }))
        .unwrap();
        fabric_trust::validate_materialized_view(
            &root,
            Unverified::new(view, Provenance::with_source("test", "view")),
        )
        .unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_model::schema::NodeKind;
    use fabric_model::{CableMedium, MvDevice, PortDef, PortDirection};
    use fabric_reconcile::{Evidence, Lens};

    #[test]
    fn artifact_set_validates_facts_once_and_builds_bom_rows_once() {
        let view = test_fixtures::empty_validated_view();
        let resolve = |_: &BomLine| -> Result<ResolvedCost> {
            Ok(ResolvedCost {
                part_key: None,
                part_number: None,
                unit_price: None,
                currency: "USD".into(),
            })
        };
        let options = ArtifactOptions {
            cable_schedule: true,
            bom: true,
            labels: true,
            face_sheets: true,
            work_orders: false,
        };
        let counts = work_observation::count(|| {
            prepare_artifact_set(ArtifactSetRequest {
                view: &view,
                plan: None,
                classification: None,
                options: &options,
                pricing: Some(PricingInput {
                    resolve: &resolve,
                    catalog_digest: format!("sha256:{}", "0".repeat(64)),
                    catalog_media_type: "application/json".into(),
                }),
                caller_files: Vec::new(),
            })
            .unwrap();
        });
        assert_eq!(counts, (1, 1), "(facts validations, BOM enumerations)");
        let dir = tempfile::tempdir().unwrap();
        let counts = work_observation::count(|| {
            generate_validated_costed_bom(&view, resolve, dir.path()).unwrap();
        });
        assert_eq!(counts, (1, 1), "(facts validations, BOM enumerations)");
    }

    fn empty_view() -> MaterializedView {
        MaterializedView {
            source_origins: None,
            internal_topology: None,
            device_geometry: Default::default(),
            device_rack_placements: Default::default(),
            faceplate_labels: Default::default(),
            rack_elevation_absences: Default::default(),
            rack_equipment: Vec::new(),
            units: "m".into(),
            racks: Vec::new(),
            panels: Vec::new(),
            devices: Vec::new(),
            connectors: Vec::new(),
            cables: Vec::new(),
            cable_assemblies: Vec::new(),
            binary_cable_position_maps: Default::default(),
            strands: Vec::new(),
            bundles: Vec::new(),
            cable_classes: BTreeMap::new(),
            cable_overrides: Vec::new(),
            trunk_overrides: Vec::new(),
            trunk_groups: Vec::new(),
            bom: Vec::new(),
            transceivers: Vec::new(),
            facility: None,
            pathways: Vec::new(),
            cable_routes: Vec::new(),
            power_domains: Vec::new(),
            route_policies: Vec::new(),
            constraint_results: Vec::new(),
        }
    }

    fn connector(
        id: ConnectorId,
        connector_type: &str,
        capacity: u8,
        bind_port: Option<&str>,
    ) -> MvConnector {
        MvConnector {
            id,
            connector_type: connector_type.into(),
            capacity,
            bind_port: bind_port.map(str::to_string),
            parent: None,
            parent_index: None,
            position: None,
            mate_key: Some("CAB-1".into()),
            bundle: None,
            label: None,
            position_labels: None,
            part: None,
            medium: Some(CableMedium::Fiber),
        }
    }

    fn cable(a: ConnectorId, b: ConnectorId) -> MvCable {
        MvCable {
            id: "internal-cable-1".into(),
            connector_a: a,
            connector_b: b,
            strand_count: 2,
            length_m: Some(3.5),
            length_unknown: None,
            bundle: None,
            mate_key: "CAB-1".into(),
            part: None,
            medium: CableMedium::Fiber,
            cable_class: None,
            weight_kg_per_m: None,
            total_weight_kg: None,
            weight_source: None,
            polarity: None,
        }
    }

    fn add_device_with_ports(view: &mut MaterializedView, paths: &[&str]) {
        view.devices.push(MvDevice {
            hardware_facts: None,
            path: "typed-owner".into(),
            name: "typed-owner".into(),
            device_type: "switch".into(),
            node_kind: NodeKind::Switch,
            tier: Some("leaf".into()),
            rack_id: None,
            num_ports: paths.len() as u32,
            ports: paths
                .iter()
                .enumerate()
                .map(|(index, path)| PortDef {
                    index: index as u32,
                    path: (*path).into(),
                    direction: PortDirection::Fabric,
                })
                .collect(),
            nvlink_ports: Vec::new(),
            position: None,
            height_u: Some(1),
            part: None,
        });
    }

    fn ordered_panel_view() -> MaterializedView {
        let mut view = empty_view();
        add_device_with_ports(&mut view, &["device-terminal"]);
        view.panels.push(
            serde_json::from_value(serde_json::json!({
                "id":"panel-owner", "rack_id":"rack", "positions":1,
                "connector_type":"LcDuplex", "panel_type":"configured",
                "label":null, "height_u":1, "port_indexing":"ordered",
                "ports_front":["arbitrary.dot/opaque[3]"],
                "ports_back":["not-a-child-of-panel"]
            }))
            .unwrap(),
        );
        let a = ConnectorId::Opaque("cable-end-a".into());
        let b = ConnectorId::Opaque("cable-end-b".into());
        view.connectors = vec![
            connector(a.clone(), "LcDuplex", 2, Some("arbitrary.dot/opaque[3]")),
            connector(b.clone(), "LcDuplex", 2, Some("device-terminal")),
        ];
        view.cables.push(cable(a, b));
        view
    }

    #[test]
    fn native_ordered_panel_bindings_preserve_exact_ownership_and_face_sheets() {
        let view = ordered_panel_view();
        let facts = ArtifactFacts::validate(&view).expect("authored ordered panel terminal");
        let endpoint = facts.cable_endpoint(&view, &view.connectors[0].id).unwrap();
        assert_eq!(endpoint.device, "panel-owner");
        assert_eq!(endpoint.port, "arbitrary.dot/opaque[3]");
        let rows = materialized_panel_positions(&view, &facts).unwrap();
        assert_eq!(
            rows["panel-owner"][&0],
            ["typed-owner", "device-terminal", "", ""]
        );
        let mut back = view.clone();
        back.connectors[0].bind_port = Some("not-a-child-of-panel".into());
        let facts = ArtifactFacts::validate(&back).unwrap();
        let rows = materialized_panel_positions(&back, &facts).unwrap();
        assert_eq!(
            rows["panel-owner"][&0],
            ["", "", "typed-owner", "device-terminal"]
        );
    }

    fn face_sheet_rows(view: &MaterializedView) -> Vec<Vec<String>> {
        let facts = ArtifactFacts::validate(view).unwrap();
        let positions = materialized_panel_positions(view, &facts).unwrap();
        let panel = &view.panels[0];
        let bytes = panel_face_sheet_bytes(view, panel, positions.get(&panel.id)).unwrap();
        csv::Reader::from_reader(bytes.as_slice())
            .records()
            .map(|row| row.unwrap().iter().map(str::to_owned).collect())
            .collect()
    }

    #[test]
    fn face_sheet_rows_carry_authored_terminals_for_ordered_panels() {
        let mut view = ordered_panel_view();
        view.panels[0].back_positions = Some(2);
        view.panels[0].ports_back.push("opaque-final-back".into());
        let rows = face_sheet_rows(&view);
        let panel = &view.panels[0];
        assert_eq!(rows.len(), 2);
        for (pos, row) in rows.iter().enumerate() {
            assert_eq!(row[0], "panel-owner");
            assert_eq!(row[1], "rack");
            assert_eq!(row[2], "", "no rack-U placement");
            assert_eq!(row[3], pos.to_string());
            assert_eq!(
                row[4],
                panel.ports_front.get(pos).cloned().unwrap_or_default()
            );
            assert_eq!(row[8], panel.ports_back[pos]);
            assert_eq!(row[5], "", "no numbering, so no faceplate label");
            assert_eq!(row[9], "", "no numbering, so no faceplate label");
        }
        assert_eq!(rows[0][6..8], ["typed-owner", "device-terminal"]);

        // A numbered terminal prints its label beside the authored terminal.
        let front = view.panels[0].ports_front[0].clone();
        view.faceplate_labels.insert(front.clone(), "F1".into());
        let rows = face_sheet_rows(&view);
        assert_eq!(
            (rows[0][4].as_str(), rows[0][5].as_str()),
            (front.as_str(), "F1")
        );
        assert_eq!(rows[1][5], "");

        // A legacy-indexed panel has no authored terminals to print, even if
        // its port lists are not empty: they are not ordered terminals.
        let mut legacy = empty_view();
        legacy.panels.push(
            serde_json::from_value(serde_json::json!({
                "id":"legacy-panel", "rack_id":"rack", "positions":1,
                "connector_type":"LcDuplex", "panel_type":"patch",
                "label":null, "height_u":1, "port_indexing":"panel_face_ids",
                "ports_front":["legacy-front"], "ports_back":["legacy-back"]
            }))
            .unwrap(),
        );
        let rows = face_sheet_rows(&legacy);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][0], "legacy-panel");
        assert_eq!(rows[0][4], "");
        assert_eq!(rows[0][8], "");
        // Not ordered terminals, so even a label recorded for the name is not printed.
        legacy
            .faceplate_labels
            .insert("legacy-front".into(), "F1".into());
        assert_eq!(face_sheet_rows(&legacy)[0][5], "");
    }

    #[test]
    fn native_ordered_panel_back_capacity_preserves_last_face() {
        let mut view = ordered_panel_view();
        view.panels[0].back_positions = Some(2);
        view.panels[0].ports_back.push("opaque-final-back".into());
        view.connectors[0].bind_port = Some("opaque-final-back".into());
        let facts = ArtifactFacts::validate(&view).unwrap();
        let rows = materialized_panel_positions(&view, &facts).unwrap();
        assert_eq!(rows["panel-owner"].len(), 2);
        assert_eq!(
            rows["panel-owner"][&1],
            ["", "", "typed-owner", "device-terminal"]
        );
    }

    #[test]
    fn native_ordered_panel_invalid_identities_and_face_facts_fail_closed() {
        for mutation in 0..6 {
            let mut view = ordered_panel_view();
            match mutation {
                0 => view.connectors[0].bind_port = Some("panel-owner/fake-port".into()),
                1 => view.panels[0].ports_back = view.panels[0].ports_front.clone(),
                2 => view.panels[0].ports_front.clear(),
                3 => view.panels[0].ports_front[0] = "device-terminal".into(),
                4 => view.panels[0].front_connector = Some("Mpo12".into()),
                5 => view.panels[0].ports_front[0] = "".into(),
                _ => unreachable!(),
            }
            assert!(
                ArtifactFacts::validate(&view).is_err(),
                "mutation {mutation}"
            );
        }
    }

    #[test]
    fn artifact_preflight_rejects_duplicate_connector_identity() {
        let id = fabric_model::connector_id::direct("port-a", "port-b");
        let mut view = empty_view();
        view.connectors = vec![
            connector(id.clone(), "LcDuplex", 2, None),
            connector(id, "LcDuplex", 2, None),
        ];

        let error = ArtifactFacts::validate(&view).expect_err("duplicate must fail");
        assert!(error.to_string().contains("duplicate connector identity"));
    }

    #[test]
    fn artifact_preflight_rejects_missing_cable_endpoint() {
        let a = fabric_model::connector_id::direct("port-a", "port-b");
        let b = fabric_model::connector_id::direct("port-b", "port-a");
        let mut view = empty_view();
        view.cables.push(cable(a, b));

        let error = ArtifactFacts::validate(&view).expect_err("missing endpoint must fail");
        assert!(error.to_string().contains("missing connector"));
    }

    #[test]
    fn artifact_preflight_rejects_unbound_direct_connector() {
        let mut view = empty_view();
        view.connectors.push(connector(
            fabric_model::connector_id::direct("port-a", "port-b"),
            "LcDuplex",
            2,
            None,
        ));

        let error = ArtifactFacts::validate(&view).expect_err("unbound connector must fail");
        assert!(error.to_string().contains("no exact PortDef binding"));
    }

    /// A cable has a connector per end (RT-ARCH-974): two ends of different spellings and the
    /// same capacity are one cord, as a C13 connector and a C14 plug are.
    #[test]
    fn artifact_preflight_accepts_ends_of_different_connectors_and_equal_capacity() {
        let a = fabric_model::connector_id::direct("port-a", "port-b");
        let b = fabric_model::connector_id::direct("port-b", "port-a");
        let mut view = empty_view();
        add_device_with_ports(&mut view, &["port-a", "port-b"]);
        view.connectors = vec![
            connector(a.clone(), "LcDuplex", 2, Some("port-a")),
            connector(b.clone(), "Mpo8", 2, Some("port-b")),
        ];
        view.cables.push(cable(a, b));

        ArtifactFacts::validate(&view).expect("different spellings of equal capacity are one cord");
    }

    /// The ends of one cable still carry one capacity: a 3-position end against a 2-position end
    /// is refused.
    #[test]
    fn artifact_preflight_rejects_ends_of_different_capacity() {
        let a = fabric_model::connector_id::direct("port-a", "port-b");
        let b = fabric_model::connector_id::direct("port-b", "port-a");
        let mut view = empty_view();
        add_device_with_ports(&mut view, &["port-a", "port-b"]);
        view.connectors = vec![
            connector(a.clone(), "LcDuplex", 2, Some("port-a")),
            connector(b.clone(), "Mpo8", 3, Some("port-b")),
        ];
        view.cables.push(cable(a, b));

        let error = ArtifactFacts::validate(&view).expect_err("capacity mismatch must fail");
        assert!(error.to_string().contains("connector capacities"));
    }

    #[test]
    fn artifact_preflight_rejects_non_finite_length() {
        let a = fabric_model::connector_id::direct("port-a", "port-b");
        let b = fabric_model::connector_id::direct("port-b", "port-a");
        let mut view = empty_view();
        add_device_with_ports(&mut view, &["port-a", "port-b"]);
        view.connectors = vec![
            connector(a.clone(), "LcDuplex", 2, Some("port-a")),
            connector(b.clone(), "LcDuplex", 2, Some("port-b")),
        ];
        let mut invalid = cable(a, b);
        invalid.length_m = Some(f64::NAN);
        view.cables.push(invalid);

        let error = ArtifactFacts::validate(&view).expect_err("invalid length must fail");
        assert!(error.to_string().contains("invalid exact length"));
    }

    fn bom_part(number: &str) -> PartSpec {
        PartSpec {
            manufacturer: "RackTwin".into(),
            part_number: number.into(),
            sku: Some("SKU".into()),
            vendor: Some("Vendor".into()),
            model: Some("Model".into()),
            description: Some("description".into()),
            uom: "ea".into(),
            qty: 1,
            tags: vec!["tag".into()],
            unit_price: Some(1.0),
            currency: Some("USD".into()),
        }
    }

    fn bom_instance(component: &str) -> bom::BomInstance {
        bom::BomInstance {
            component: component.into(),
            item: BomLine {
                category: "cable".into(),
                specification: Some("spec".into()),
                part: Some(bom_part("PART")),
                role: Some("role".into()),
                connector_a: Some("1xLcDuplex".into()),
                connector_b: Some("1xLcDuplex".into()),
                medium: Some(CableMedium::Fiber),
                strands: Some(2),
                length_m: Some(3.5),
                form_factor: Some("OSFP".into()),
                capacity_bps: Some(800_000_000_000),
                height_u: Some(1),
                title: None,
                quantity: 1,
            },
        }
    }

    /// RT-ARCH-757: one line per printed procurement identity. Every printed
    /// field splits lines; part quantity is summed, never keyed.
    #[test]
    fn bom_lines_merge_only_items_with_identical_procurement_identity() {
        type Mutation = fn(&mut BomLine);
        let mutations: [(&str, Mutation); 18] = [
            ("category", |l| l.category = "rack".into()),
            ("specification", |l| l.specification = Some("other".into())),
            ("part_status", |l| l.part = None),
            ("manufacturer", |l| {
                l.part.as_mut().unwrap().manufacturer = "Other".into()
            }),
            ("part_number", |l| {
                l.part.as_mut().unwrap().part_number = "OTHER".into()
            }),
            ("model", |l| l.part.as_mut().unwrap().model = None),
            ("vendor", |l| l.part.as_mut().unwrap().vendor = None),
            ("sku", |l| l.part.as_mut().unwrap().sku = None),
            ("uom", |l| l.part.as_mut().unwrap().uom = "m".into()),
            ("role", |l| l.role = Some("other".into())),
            ("connector_a", |l| l.connector_a = Some("1xMpo8".into())),
            ("connector_b", |l| l.connector_b = Some("1xMpo8".into())),
            ("medium", |l| l.medium = Some(CableMedium::Copper)),
            ("strands", |l| l.strands = Some(8)),
            ("length_m", |l| l.length_m = Some(3.5000000000000004)),
            ("form_factor", |l| l.form_factor = Some("QSFP-DD".into())),
            ("capacity_gbps", |l| l.capacity_bps = Some(400_000_000_000)),
            ("height_u", |l| l.height_u = Some(2)),
        ];
        for (field, mutate) in mutations {
            let mut other = bom_instance("b");
            mutate(&mut other.item);
            let lines = bom::bom_lines(&[bom_instance("a"), other]).expect(field);
            assert_eq!(lines.len(), 2, "{field} must split lines");
        }
        let lines = bom::bom_lines(&[bom_instance("a"), bom_instance("b")]).unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].quantity, 2);

        let mut three = bom_instance("b");
        three.item.part.as_mut().unwrap().qty = 3;
        three.item.quantity = 3;
        let lines = bom::bom_lines(&[bom_instance("a"), three]).unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].quantity, 4);
        assert_eq!(lines[0].part.as_ref().unwrap().qty, 1, "qty is normalized");
    }

    fn bound_cable_view() -> MaterializedView {
        let a = fabric_model::connector_id::direct("port-a", "port-b");
        let b = fabric_model::connector_id::direct("port-b", "port-a");
        let mut view = empty_view();
        add_device_with_ports(&mut view, &["port-a", "port-b"]);
        view.connectors = vec![
            connector(a.clone(), "LcDuplex", 2, Some("port-a")),
            connector(b.clone(), "LcDuplex", 2, Some("port-b")),
        ];
        let mut bound = cable(a, b);
        bound.part = Some(bom_part("CABLE-PART"));
        view.bom.push(fabric_model::materialized::MvBomItem {
            id: format!("cable:{}", bound.id),
            category: "cable".into(),
            component: bound.id.clone(),
            part: bom_part("CABLE-PART"),
            length_m: bound.length_m,
        });
        view.cables.push(bound);
        view
    }

    /// RT-ARCH-757: the enumeration fails closed unless it accounts for every
    /// engine BOM row exactly.
    #[test]
    fn bom_instances_reject_materialized_bom_rows_they_do_not_account_for() {
        let view = bound_cable_view();
        let facts = ArtifactFacts::validate(&view).unwrap();
        let instances = bom::bom_instances(&view, &facts).expect("faithful view");
        assert!(instances
            .iter()
            .any(|instance| instance.component == "internal-cable-1"));

        let mut ghost = bound_cable_view();
        let mut extra = ghost.bom[0].clone();
        extra.id = "compute:ghost".into();
        extra.category = "compute".into();
        extra.component = "ghost".into();
        ghost.bom.push(extra);
        let facts = ArtifactFacts::validate(&ghost).unwrap();
        let error = bom::bom_instances(&ghost, &facts).expect_err("phantom row");
        assert!(format!("{error:#}").contains("ghost"), "{error:#}");

        let mut missing = bound_cable_view();
        missing.bom.clear();
        let facts = ArtifactFacts::validate(&missing).unwrap();
        let error = bom::bom_instances(&missing, &facts).expect_err("missing row");
        assert!(
            format!("{error:#}").contains("internal-cable-1"),
            "{error:#}"
        );
    }

    /// RT-ARCH-757: unprinted part metadata must agree within one printed line.
    #[test]
    fn bom_lines_reject_contradictory_part_metadata_under_one_printed_identity() {
        let mut one = bom_instance("dc.leaf0");
        one.item.category = "switch".into();
        let mut two = bom_instance("dc.leaf1");
        two.item.category = "switch".into();
        two.item.part.as_mut().unwrap().unit_price = Some(2.0);
        let error = bom::bom_lines(&[one, two]).expect_err("contradictory metadata");
        let text = format!("{error:#}");
        assert!(
            text.contains("dc.leaf0") && text.contains("dc.leaf1"),
            "{text}"
        );
    }

    fn view_lines(view: &MaterializedView) -> Vec<BomLine> {
        let facts = ArtifactFacts::validate(view).expect("valid exact BOM facts");
        bom::bom_lines(&bom::bom_instances(view, &facts).unwrap()).unwrap()
    }

    #[test]
    fn bom_line_preserves_exact_cable_length_and_connectors() {
        let a = fabric_model::connector_id::direct("port-a", "port-b");
        let b = fabric_model::connector_id::direct("port-b", "port-a");
        let mut view = empty_view();
        add_device_with_ports(&mut view, &["port-a", "port-b"]);
        view.connectors = vec![
            connector(a.clone(), "LcDuplex", 2, Some("port-a")),
            connector(b.clone(), "LcDuplex", 2, Some("port-b")),
        ];
        let mut exact = cable(a, b);
        exact.length_m = Some(3.74);
        view.cables.push(exact);

        let lines = view_lines(&view);
        let cable = lines
            .iter()
            .find(|line| line.category == "cable")
            .expect("cable line");
        assert_eq!(cable.length_m, Some(3.74));
        assert_eq!(cable.connector_a.as_deref(), Some("1xLcDuplex"));
        assert_eq!(cable.connector_b.as_deref(), Some("1xLcDuplex"));
        assert_eq!(cable.medium, Some(CableMedium::Fiber));
        assert_eq!(cable.strands, Some(2));
    }

    /// RT-ARCH-112: panels with the same front profile but a different back
    /// profile are distinct procurement lines; symmetric fallback is unchanged.
    #[test]
    fn bom_panel_lines_distinguish_both_face_profiles() {
        let mut view = empty_view();
        let panel = |id: &str, back: serde_json::Value| -> fabric_model::MvPatchPanel {
            let mut value = serde_json::json!({
                "id": id, "rack_id": "rack", "positions": 2,
                "connector_type": "Mpo16", "panel_type": "breakout",
                "label": null, "height_u": 1,
                "ports_front": [], "ports_back": []
            });
            value
                .as_object_mut()
                .unwrap()
                .extend(back.as_object().unwrap().clone());
            serde_json::from_value(value).unwrap()
        };
        view.panels = vec![
            panel(
                "p-mpo8",
                serde_json::json!({"front_connector": "Mpo16", "back_connector": "Mpo8", "back_positions": 4}),
            ),
            panel(
                "p-lc",
                serde_json::json!({"front_connector": "Mpo16", "back_connector": "LcDuplex", "back_positions": 16}),
            ),
            panel(
                "p-mpo8-twin",
                serde_json::json!({"front_connector": "Mpo16", "back_connector": "Mpo8", "back_positions": 4}),
            ),
            panel("p-symmetric", serde_json::json!({})),
        ];
        let lines = view_lines(&view);
        let panels: Vec<_> = lines
            .iter()
            .filter(|line| line.category == "patch_panel_chassis")
            .map(|line| {
                (
                    line.connector_a.as_deref().unwrap(),
                    line.connector_b.as_deref().unwrap(),
                    line.quantity,
                )
            })
            .collect();
        assert_eq!(
            panels,
            [
                ("2xMpo16", "16xLcDuplex", 1),
                ("2xMpo16", "2xMpo16", 1),
                ("2xMpo16", "4xMpo8", 2),
            ]
        );
    }

    /// RT-ARCH-107: an ordered schedule has no single side profile, so the
    /// BOM line names each side's exact run-length profile sequence.
    #[test]
    fn bom_scheduled_panel_line_names_every_face_profile() {
        let mut view = empty_view();
        let mut segments = vec![
            serde_json::json!({"front_position":0,"front_connector":"Mpo8",
            "back_start":0,"back_positions":4,"back_connector":"LcDuplex"}),
        ];
        for i in 1..5 {
            segments.push(
                serde_json::json!({"front_position":i,"front_connector":"LcDuplex",
                "back_start":i + 3,"back_positions":1,"back_connector":"LcDuplex"}),
            );
        }
        view.panels = vec![serde_json::from_value(serde_json::json!({
            "id": "p-sched", "rack_id": "rack", "positions": 5,
            "connector_type": "Mpo8", "panel_type": "scheduled",
            "label": null, "height_u": 1, "back_positions": 8,
            "wiring": {"type":"schedule","format":fabric_model::schema::PANEL_SCHEDULE_FORMAT,"segments":segments},
            "ports_front": [], "ports_back": []
        }))
        .unwrap()];
        let lines = view_lines(&view);
        let [line] = &lines
            .iter()
            .filter(|line| line.category == "patch_panel_chassis")
            .collect::<Vec<_>>()[..]
        else {
            panic!("one panel line")
        };
        assert_eq!(line.connector_a.as_deref(), Some("1xMpo8+4xLcDuplex"));
        assert_eq!(line.connector_b.as_deref(), Some("8xLcDuplex"));
        assert_eq!(line.specification.as_deref(), Some("scheduled"));
    }

    fn work_order_plan() -> ReconcilePlan {
        ReconcilePlan {
            generated_at: chrono::Utc::now(),
            lens: Lens::Mixed,
            diffs: vec![
                Diff::Missing {
                    related: Vec::new(),
                    description: "Planned link is not installed yet".into(),
                    desired_src: "dc/sw0/p4".into(),
                    desired_dst: "dc/n4/nic0".into(),
                    run: None,
                },
                Diff::Unexpected {
                    related: Vec::new(),
                    description: "Unplanned link was observed".into(),
                    observed_src: "dc/sw9/p0".into(),
                    observed_dst: "dc/n99/nic0".into(),
                    cable_id: Some("CAB-999".into()),
                    evidence: Evidence::import_now("test"),
                    run: None,
                },
            ],
            summary: DiffSummary {
                missing: 1,
                unexpected: 1,
                total_desired: 1,
                total_observed: 1,
                ..DiffSummary::default()
            },
        }
    }

    /// An approved plan minted from real inputs and proven fresh against them.
    fn validated_work_order_plan() -> ValidatedReconcilePlan {
        use chrono::TimeZone;
        use fabric_model::{ComputeDef, ConnectionDef, FabricDef, SwitchDef};
        use fabric_reconcile::codec::Sha256Digest;
        use fabric_reconcile::receipt::{
            CurrentPlanInputs, DesiredStateDigest, ReconcilePlanDocument, ReconcilePolicy,
        };
        use fabric_reconcile::ReconcileLinkScope;

        let fabric = |links: u32| {
            let mut fabric = FabricDef::new("work-orders");
            fabric.add_switch(SwitchDef {
                name: "sw0".into(),
                path: "dc/sw0".into(),
                tier: "leaf".into(),
                num_ports: 2,
                ports: (0..2)
                    .map(|i| PortDef {
                        index: i,
                        path: format!("dc/sw0/p{i}"),
                        direction: PortDirection::Down,
                    })
                    .collect(),
                ..Default::default()
            });
            for i in 0..2 {
                fabric.add_compute(ComputeDef {
                    name: format!("n{i}"),
                    path: format!("dc/n{i}"),
                    num_nics: 1,
                    ports: vec![PortDef {
                        index: 0,
                        path: format!("dc/n{i}/nic0"),
                        direction: PortDirection::Up,
                    }],
                    ..Default::default()
                });
            }
            for i in 0..links {
                fabric.add_connection(ConnectionDef {
                    src_path: format!("dc/sw0/p{i}"),
                    dst_path: format!("dc/n{i}/nic0"),
                    positions: 2,
                    length_nm: Some(fabric_model::Length::from_cm(300).unwrap()),
                    length_unknown: None,
                    cable_name: Some(format!("CAB-{i}")),
                    segment_cable_ids: Vec::new(),
                    bundle_name: None,
                    medium: CableMedium::Fiber,
                    mate_key: None,
                    polarity: None,
                });
            }
            fabric
        };
        let at = chrono::Utc.with_ymd_and_hms(2026, 10, 2, 0, 0, 0).unwrap();
        let desired = fabric(2);
        let mut evidence = Evidence::import_now("cutsheet");
        evidence.last_seen = at;
        let mut observed =
            fabric_reconcile::fabric_to_observed(&fabric(1), evidence).expect("observed");
        observed.gathered_at = at;
        let inputs = CurrentPlanInputs {
            desired: fabric_reconcile::receipt::DesiredInput::Flat(&desired),
            desired_digest: DesiredStateDigest(Sha256Digest::of(b"desired work-order fixture")),
            observed: &observed,
        };
        let policy = ReconcilePolicy {
            lens: Lens::Mixed,
            link_scope: ReconcileLinkScope::ExternalOnly,
            stale_days: 90,
        };
        ReconcilePlanDocument::mint(&inputs, policy, at)
            .expect("mint")
            .approve("operator", at)
            .expect("approve")
            .validate_operational(&inputs)
            .expect("approved fresh plan is operational")
    }

    #[test]
    fn work_order_generation_is_owned_by_artifact_egress() {
        let dir = tempfile::tempdir().expect("temp output");
        let validated = validated_work_order_plan();
        let path = generate_work_orders(&validated, dir.path()).expect("work orders");
        let csv = std::fs::read_to_string(path).expect("read work orders");

        assert!(csv.contains("WO-0001,INSTALL,high"), "{csv}");
        assert_eq!(csv.lines().count(), 2, "{csv}");
    }

    #[test]
    fn work_order_rows_cover_every_diff_kind() {
        let csv =
            String::from_utf8(work_order_bytes(&work_order_plan(), None, None).expect("bytes"))
                .expect("utf-8");

        assert!(csv.contains("WO-0001,INSTALL,high"));
        assert!(csv.contains("WO-0002,INVESTIGATE,medium"));
        assert_eq!(csv.lines().count(), 3);
    }

    #[test]
    fn invalid_work_order_facts_fail_before_output_creation() {
        let mut plan = work_order_plan();
        let Diff::Missing { description, .. } = &mut plan.diffs[0] else {
            unreachable!("fixture first diff is missing")
        };
        description.clear();
        // Public egress renders these bytes before creating any output.
        let error = work_order_bytes(&plan, None, None).expect_err("invalid plan must fail");

        assert!(error.to_string().contains("incomplete exact"));
    }

    #[test]
    fn change_confirmed_drift_is_issued_as_planned_work() {
        // RT-ARCH-767: the HEAD change's install is work, labeled with it.
        let plan = work_order_plan();
        let expected = StructuralDelta {
            links_added: vec![("dc/sw0/p4".into(), "dc/n4/nic0".into())],
            links_removed: Vec::new(),
            links_changed: Vec::new(),
            ..Default::default()
        };
        let planned = PlannedChangeClassification {
            expected: None,
            change_id: "chg-head".into(),
            classification: classify_plan_drift_against_expected(&plan, &expected, None),
        };
        let rows = work_order_rows(&plan, Some(&planned)).expect("rows");
        let summary: Vec<_> = rows
            .iter()
            .map(|row| {
                (
                    row.order_id.as_str(),
                    row.action,
                    row.priority,
                    row.reason,
                    row.change_id,
                )
            })
            .collect();
        assert_eq!(
            summary,
            [
                (
                    "WO-0001",
                    "INSTALL",
                    "high",
                    "planned_change",
                    Some("chg-head")
                ),
                ("WO-0002", "INVESTIGATE", "medium", "unexpected_drift", None),
            ]
        );
        let csv = String::from_utf8(work_order_bytes(&plan, Some(&planned), None).expect("bytes"))
            .expect("utf-8");
        assert!(
            csv.lines().nth(1).is_some_and(
                |line| line.starts_with("WO-0001,INSTALL,high,planned_change,chg-head,")
            ),
            "{csv}"
        );
    }

    /// Exhaustive labeling oracle (RT-ARCH-767): one diff per kind and per
    /// membership of its link in the HEAD change's added, removed and changed
    /// sets. The expected row is written from the table, independently of
    /// `current_confirmed_drift_keys`.
    #[test]
    fn work_order_labels_follow_the_head_change_for_every_kind_and_membership() {
        let mut diffs = Vec::new();
        let mut expected = StructuralDelta::default();
        // (kind, mask, source, destination)
        let mut cases = Vec::new();
        for kind in 0..4u8 {
            for mask in 0..8u8 {
                let source = format!("dc/k{kind}m{mask}/p0");
                let destination = format!("dc/k{kind}m{mask}/p1");
                let description = format!("diff kind {kind} mask {mask}");
                diffs.push(match kind {
                    0 => Diff::Missing {
                        related: Vec::new(),
                        description,
                        desired_src: source.clone(),
                        desired_dst: destination.clone(),
                        run: None,
                    },
                    1 => Diff::Unexpected {
                        related: Vec::new(),
                        description,
                        observed_src: source.clone(),
                        observed_dst: destination.clone(),
                        cable_id: None,
                        evidence: Evidence::import_now("test"),
                        run: None,
                    },
                    2 => Diff::Conflict {
                        description,
                        desired_src: source.clone(),
                        desired_dst: destination.clone(),
                        field: "length_m".into(),
                        desired_value: "1.00".into(),
                        observed_value: "2.00".into(),
                        evidence: Evidence::import_now("test"),
                        run: None,
                    },
                    _ => Diff::Stale {
                        description,
                        observed_src: source.clone(),
                        observed_dst: destination.clone(),
                        days_since_seen: 120,
                        evidence: Evidence::import_now("test"),
                    },
                });
                let link = (source.clone(), destination.clone());
                if mask & 1 != 0 {
                    expected.links_added.push(link.clone());
                }
                if mask & 2 != 0 {
                    expected.links_removed.push(link.clone());
                }
                if mask & 4 != 0 {
                    expected.links_changed.push(link);
                }
                cases.push((kind, mask, source, destination));
            }
        }
        let plan = ReconcilePlan {
            generated_at: chrono::Utc::now(),
            lens: Lens::Mixed,
            diffs,
            summary: DiffSummary::default(),
        };
        let planned = PlannedChangeClassification {
            expected: None,
            change_id: "chg-head".into(),
            classification: classify_plan_drift_against_expected(&plan, &expected, None),
        };
        for classified in [true, false] {
            let rows = work_order_rows(&plan, classified.then_some(&planned)).expect("rows");
            assert_eq!(rows.len(), 32);
            for (index, (row, (kind, mask, source, destination))) in
                rows.iter().zip(&cases).enumerate()
            {
                let (added, removed, changed) = (mask & 1 != 0, mask & 2 != 0, mask & 4 != 0);
                let (action, priority, planned_row) = match kind {
                    0 => ("INSTALL", "high", added),
                    1 if removed && classified => ("REMOVE", "high", true),
                    1 => ("INVESTIGATE", "medium", false),
                    2 => ("CORRECT", "high", changed),
                    _ => ("VERIFY", "low", false),
                };
                let planned_row = planned_row && classified;
                let reason = match (kind, classified, planned_row) {
                    (3, _, _) => "stale_evidence",
                    (_, false, _) => "unclassified",
                    (_, true, true) => "planned_change",
                    (_, true, false) => "unexpected_drift",
                };
                let case = format!("kind {kind} mask {mask} classified {classified}");
                assert_eq!(row.order_id, format!("WO-{:04}", index + 1), "{case}");
                assert_eq!(
                    (row.action, row.priority, row.reason),
                    (action, priority, reason),
                    "{case}"
                );
                assert_eq!(row.change_id, planned_row.then_some("chg-head"), "{case}");
                assert_eq!(
                    (row.source, row.destination),
                    (source.as_str(), destination.as_str()),
                    "{case}"
                );
            }
        }
    }

    #[test]
    fn work_orders_without_a_change_classification_are_unclassified() {
        let dir = tempfile::tempdir().expect("temp output");
        let path = generate_work_orders(&validated_work_order_plan(), dir.path()).expect("write");
        let csv = std::fs::read_to_string(path).expect("read");
        let mut lines = csv.lines();
        assert_eq!(
            lines.next(),
            Some(
                "order_id,action,priority,reason,change_id,description,source,destination,\
                 cable_id,assembly,source_label,destination_label,length_m"
            )
        );
        // A standalone plan carries no view, so the cable columns are empty.
        assert!(
            lines.next().is_some_and(|line| line
                .starts_with("WO-0001,INSTALL,high,unclassified,,")
                && line.ends_with(",,,,,")),
            "{csv}"
        );
    }

    #[test]
    fn panel_manifest_format_v1_is_read_and_any_other_is_rejected() {
        let manifest = |manifest_format: &str, filename_encoding: &str| {
            serde_json::to_vec(&serde_json::json!({
                "manifest_format": manifest_format,
                "filename_encoding": filename_encoding,
                "entries": []
            }))
            .unwrap()
        };
        let (format, encoding) = (
            "computwin.panel-face-sheet-manifest.v1",
            "computwin.panel-face-sheet-filename.v1",
        );
        assert!(panel_manifest_owned_artifacts(&manifest(format, encoding)).is_ok());
        for other in [
            "computwin.panel-face-sheet-manifest.v2",
            "racktwin.panel-face-sheet-manifest.v1",
            "",
        ] {
            let error = panel_manifest_owned_artifacts(&manifest(other, encoding)).unwrap_err();
            assert_eq!(
                error.to_string(),
                format!(
                    "unsupported panel face-sheet manifest format: found {other}, accepted {format}"
                )
            );
        }
        for other in [
            "computwin.panel-face-sheet-filename.v2",
            "racktwin.panel-face-sheet-filename.v1",
            "",
        ] {
            let error = panel_manifest_owned_artifacts(&manifest(format, other)).unwrap_err();
            assert_eq!(
                error.to_string(),
                format!(
                    "unsupported panel face-sheet filename encoding format: found {other}, \
                     accepted {encoding}"
                )
            );
        }
        assert!(preflight_panel_face_sheet_file_name(&format!(
            "panel-id-v2-sha256-{}.csv",
            "a".repeat(64)
        ))
        .is_err());
    }

    /// RT-ARCH-040: stable `panel-id-v1-sha256` vectors, computed independently
    /// as SHA-256(domain || u64_be(len) || utf8(id)).
    #[test]
    fn panel_face_sheet_filename_encoding_matches_stable_vectors() {
        let vectors = [
            (
                "panel-a",
                "c6f286eed0c93c1a0845f7a1b6d9b9c07869565b2c22ee827f8e3d40b6dd3d1a",
            ),
            (
                "../escape",
                "e441691488c9d022328999c69caabb7a2b66e9557f385c6aecc185d85d017b19",
            ),
            (
                "CON",
                "57467b1c6d14b16201ec1185409e007988254fc779b80b3dc4076b3c93636e18",
            ),
            (
                "caf\u{e9}",
                "c581ec86760fc6ac3de12a3f4a5e4eb23709ae738f915dcf8a5680b7fc87dbde",
            ),
            (
                "cafe\u{301}",
                "0313d96107972736ebf085a5bf55ef6bef4ba5e0faa0280cb8ac8eb2138c2e40",
            ),
        ];
        for (panel_id, hex) in vectors {
            assert_eq!(
                encode_panel_face_sheet_filename(panel_id).unwrap(),
                format!("panel-id-v1-sha256-{hex}.csv"),
                "{panel_id:?}"
            );
        }
    }

    #[test]
    fn classify_plan_drift_and_work_orders_confirm_planned_conflict_and_unexpected_runs() {
        let changed_run = fabric_reconcile::delta::LinkRun {
            term: "rack".into(),
            row: "c_chg".into(),
            context: vec!["racks[0]".into()],
            count: 3,
        };
        let removed_run = fabric_reconcile::delta::LinkRun {
            term: "rack".into(),
            row: "c_rem".into(),
            context: vec!["racks[0]".into()],
            count: 2,
        };
        let plan = ReconcilePlan {
            generated_at: chrono::Utc::now(),
            lens: Lens::Mixed,
            diffs: vec![
                Diff::Conflict {
                    description: "cable length mismatch x 3".into(),
                    desired_src: "racks[0]/s0/nic0".into(),
                    desired_dst: "racks[0]/tor/p0".into(),
                    field: "length_m".into(),
                    desired_value: "3.00".into(),
                    observed_value: "1.00".into(),
                    evidence: Evidence::import_now("test"),
                    run: Some(changed_run.clone()),
                },
                Diff::Unexpected {
                    description: "removed cable x 2".into(),
                    observed_src: "racks[0]/s0/nic1".into(),
                    observed_dst: "racks[0]/tor/p1".into(),
                    cable_id: None,
                    evidence: Evidence::import_now("test"),
                    related: Vec::new(),
                    run: Some(removed_run.clone()),
                },
            ],
            summary: DiffSummary::default(),
        };
        let expected = StructuralDelta {
            runs_changed: vec![changed_run],
            runs_removed: vec![removed_run],
            ..Default::default()
        };
        let classification = classify_plan_drift_against_expected(&plan, &expected, None);
        assert_eq!(classification.confirmed.appeared.len(), 2);
        assert!(classification.unexpected.appeared.is_empty());

        let planned = PlannedChangeClassification {
            change_id: "chg-head".into(),
            classification,
            expected: Some((expected, None)),
        };
        let rows = work_order_rows(&plan, Some(&planned)).unwrap();
        assert_eq!(rows[0].action, "CORRECT");
        assert_eq!(rows[0].reason, WORK_ORDER_REASON_PLANNED_CHANGE);
        assert_eq!(rows[1].action, "REMOVE");
        assert_eq!(rows[1].reason, WORK_ORDER_REASON_PLANNED_CHANGE);
    }
}
