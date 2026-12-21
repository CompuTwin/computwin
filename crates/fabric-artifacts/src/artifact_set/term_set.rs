//! An artifact set made from a sealed term model (RT-ARCH-1030).
//!
//! The flat set renders every file to bytes in memory. A term model's schedule is one row per
//! cable and does not fit, so a file is written to a staging file as it is made, its size and
//! digest taken as the bytes pass, and the commit moves it into place. The manifest is the flat
//! set's: the same entries, families and inputs; only the upstream receipt names the sealed model
//! ([`TermUpstream`]).
use super::*;
use crate::{BomLine, TermUpstream, WorkOrderCable};
use fabric_reconcile::term_diff::UnfoldedDiff;
use sha2::{Digest as _, Sha256};
use std::io::Write;

/// The size and digest of a file written by [`TermSetBuilder::add_streamed`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamedFile {
    pub size_bytes: u64,
    /// `sha256:<hex>`.
    pub digest: String,
}

/// Writes, counting and hashing what passes.
struct HashingWriter<W: Write> {
    inner: W,
    hasher: Sha256,
    size: u64,
}

struct StagedStream {
    relative_path: String,
    path: PathBuf,
    family: &'static Family,
    writer: HashingWriter<std::io::BufWriter<std::fs::File>>,
}

impl StagedStream {
    fn finish(
        mut self,
        subject_id: Option<String>,
        inputs: &[&str],
    ) -> Result<(PreparedFile, StreamedFile)> {
        self.writer.flush()?;
        let file = self
            .writer
            .inner
            .into_inner()
            .map_err(|error| anyhow::anyhow!("flush the staging file: {error}"))?;
        file.sync_all()?;
        let streamed = StreamedFile {
            size_bytes: self.writer.size,
            digest: format!("sha256:{:x}", self.writer.hasher.finalize()),
        };
        let entry = ManifestEntry {
            relative_path: self.relative_path,
            schema_kind: self.family.schema_kind.to_owned(),
            media_type: self.family.media_type.to_owned(),
            exact_import: self.family.exact_import,
            size_bytes: streamed.size_bytes,
            digest: streamed.digest.clone(),
            subject_id,
            inputs: inputs.iter().map(|input| input.to_string()).collect(),
        };
        check_entry_contract(&entry)?;
        Ok((
            PreparedFile {
                entry,
                bytes: Vec::new(),
                staged: Some(self.path),
                family: self.family,
            },
            streamed,
        ))
    }
}

impl<W: Write> Write for HashingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let written = self.inner.write(buf)?;
        self.hasher.update(&buf[..written]);
        self.size += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// One position of a panel face sheet: the terminals of its two faces, their faceplate labels and
/// the device and port cabled to each.
#[derive(Debug, Clone, Default)]
pub struct PanelSheetRow {
    pub position: u32,
    pub front_terminal: String,
    pub front_faceplate: String,
    pub front_device: String,
    pub front_port: String,
    pub back_terminal: String,
    pub back_faceplate: String,
    pub back_device: String,
    pub back_port: String,
}

/// The files of one set under construction.
pub struct TermSetBuilder {
    stage: tempfile::TempDir,
    inputs: BTreeMap<String, InputBinding>,
    files: Vec<PreparedFile>,
    /// Whether the set has face sheets: the manifest of them is written even with no panel.
    face_sheets: bool,
    panel_sheets: Vec<crate::PreparedPanelArtifact>,
    panel_entries: Vec<(String, String, String, u64)>,
    encoded_names: BTreeMap<String, String>,
    plan_digest: Option<String>,
    work_orders_not_written: Option<&'static str>,
    costed: Option<CostedBomSummary>,
    bom_coverage: Option<BomCoverage>,
}

impl TermSetBuilder {
    /// The two inputs every term file binds: the sealed model and the options of the set.
    pub const VIEW_INPUTS: [&'static str; 2] = [INPUT_MATERIALIZED_VIEW, INPUT_ARTIFACT_OPTIONS];

    /// A set whose staging directory is made inside `stage_parent`.
    pub fn new(
        upstream: &TermUpstream,
        options: &ArtifactOptions,
        stage_parent: &Path,
    ) -> Result<Self> {
        let mut inputs = BTreeMap::new();
        inputs.insert(
            INPUT_MATERIALIZED_VIEW.to_string(),
            InputBinding {
                kind: MATERIALIZED_VIEW_INPUT_KIND.into(),
                digest: upstream.digest()?,
                media_type: None,
                value: None,
            },
        );
        let face_sheets = options.face_sheets;
        let options = options_value(options);
        inputs.insert(
            INPUT_ARTIFACT_OPTIONS.to_string(),
            InputBinding {
                kind: ARTIFACT_OPTIONS_INPUT_KIND.into(),
                digest: canonical_json_digest(&options)?,
                media_type: None,
                value: Some(options),
            },
        );
        Ok(Self {
            stage: tempfile::Builder::new()
                .prefix("computwin-stage-")
                .tempdir_in(stage_parent)
                .context("create the staging directory of the artifact set")?,
            inputs,
            files: Vec::new(),
            face_sheets,
            panel_sheets: Vec::new(),
            panel_entries: Vec::new(),
            encoded_names: BTreeMap::new(),
            plan_digest: None,
            work_orders_not_written: None,
            costed: None,
            bom_coverage: None,
        })
    }

    /// Add a file written by `produce` straight to its staging file.
    pub fn add_streamed(
        &mut self,
        relative_path: &str,
        schema_kind: &str,
        subject_id: Option<String>,
        inputs: &[&str],
        produce: impl FnOnce(&mut dyn Write) -> Result<()>,
    ) -> Result<StreamedFile> {
        let mut staged = self.open_streamed(relative_path, schema_kind, 0)?;
        produce(&mut staged.writer)?;
        let (file, streamed) = staged.finish(subject_id, inputs)?;
        self.files.push(file);
        Ok(streamed)
    }

    /// Stage the schedule and the labels from one traversal of their shared cable rows.
    pub fn add_cable_schedule_and_labels(
        &mut self,
        produce: impl FnOnce(&mut dyn Write, &mut dyn Write) -> Result<()>,
    ) -> Result<()> {
        let mut schedule =
            self.open_streamed("cable_schedule.csv", CABLE_SCHEDULE_SCHEMA_KIND, 0)?;
        let mut labels = self.open_streamed("cable_labels.csv", CABLE_LABELS_SCHEMA_KIND, 1)?;
        produce(&mut schedule.writer, &mut labels.writer)?;
        let (schedule, _) = schedule.finish(None, &Self::VIEW_INPUTS)?;
        let (labels, _) = labels.finish(None, &Self::VIEW_INPUTS)?;
        self.files.extend([schedule, labels]);
        Ok(())
    }

    fn open_streamed(
        &self,
        relative_path: &str,
        schema_kind: &str,
        offset: usize,
    ) -> Result<StagedStream> {
        let family = family(schema_kind)
            .with_context(|| format!("unregistered artifact schema kind '{schema_kind}'"))?;
        let path = self
            .stage
            .path()
            .join(format!("file-{}", self.files.len() + offset));
        let file = std::fs::File::create(&path)
            .with_context(|| format!("create the staging file of {relative_path}"))?;
        Ok(StagedStream {
            relative_path: relative_path.to_owned(),
            path,
            family,
            writer: HashingWriter {
                inner: std::io::BufWriter::with_capacity(1 << 20, file),
                hasher: Sha256::new(),
                size: 0,
            },
        })
    }

    /// Add a file that is small and already made.
    pub fn add_bytes(
        &mut self,
        relative_path: &str,
        schema_kind: &str,
        bytes: Vec<u8>,
        inputs: &[&str],
    ) -> Result<()> {
        self.files
            .push(prepared(relative_path, schema_kind, bytes, None, inputs)?);
        Ok(())
    }

    /// Add the face sheet of the panel `panel_id`, written to its staging file as the rows come.
    pub fn add_panel_sheet(
        &mut self,
        panel_id: &str,
        rack: &str,
        u: &str,
        rows: impl IntoIterator<Item = Result<PanelSheetRow>>,
    ) -> Result<()> {
        anyhow::ensure!(
            self.face_sheets,
            "a panel face sheet was added to a set that has none"
        );
        let file_name = crate::encode_panel_face_sheet_filename(panel_id)?;
        if let Some(previous) = self
            .encoded_names
            .insert(file_name.clone(), panel_id.to_owned())
        {
            anyhow::bail!(
                "artifact egress panel identities '{previous}' and '{panel_id}' collide at encoded filename '{file_name}'"
            );
        }
        crate::preflight_panel_face_sheet_file_name(&file_name)?;
        let streamed = self.add_streamed(
            &format!("panels/{file_name}"),
            PANEL_FACE_SHEET_SCHEMA_KIND,
            Some(panel_id.to_owned()),
            &Self::VIEW_INPUTS,
            |out| {
                let mut wtr = csv::Writer::from_writer(out);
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
                for row in rows {
                    let row = row?;
                    wtr.write_record([
                        panel_id,
                        rack,
                        u,
                        &row.position.to_string(),
                        &row.front_terminal,
                        &row.front_faceplate,
                        &row.front_device,
                        &row.front_port,
                        &row.back_terminal,
                        &row.back_faceplate,
                        &row.back_device,
                        &row.back_port,
                    ])?;
                }
                wtr.flush()?;
                Ok(())
            },
        )?;
        let staged = self.files.last().and_then(|file| file.staged.clone());
        self.panel_sheets.push(crate::PreparedPanelArtifact {
            panel_id: Some(panel_id.to_owned()),
            file_name: file_name.clone(),
            bytes: Vec::new(),
            staged,
        });
        self.panel_entries.push((
            panel_id.to_owned(),
            file_name,
            streamed.digest,
            streamed.size_bytes,
        ));
        Ok(())
    }

    /// Record the counts measured while emitting the validated BOM of this set.
    pub fn set_bom_coverage(&mut self, coverage: BomCoverage) {
        self.bom_coverage = Some(coverage);
    }

    /// Add `validated_materialized_bom.receipt.json` for the validated BOM `streamed`.
    pub fn add_validated_bom_receipt(
        &mut self,
        upstream: &TermUpstream,
        streamed: &StreamedFile,
    ) -> Result<()> {
        self.add_bytes(
            "validated_materialized_bom.receipt.json",
            crate::MATERIALIZED_BOM_RECEIPT_FORMAT,
            upstream.bom_receipt(&streamed.digest, streamed.size_bytes)?,
            &Self::VIEW_INPUTS,
        )
    }

    /// Add `costed_bom.csv`: the lines of the bill of materials priced as the flat set prices
    /// them, bound to the price list.
    pub fn add_costed_bom(&mut self, lines: &[BomLine], pricing: &PricingInput<'_>) -> Result<()> {
        let catalog_digest = pricing.catalog_digest.clone();
        anyhow::ensure!(
            catalog_digest.starts_with("sha256:") && catalog_digest.len() == 71,
            "pricing catalog digest must be sha256:<64 hex>"
        );
        self.inputs.insert(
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
        self.inputs.insert(
            INPUT_CURRENCY_SEMANTICS.to_string(),
            InputBinding {
                kind: CURRENCY_SEMANTICS_INPUT_KIND.into(),
                digest: canonical_json_digest(&currency)?,
                media_type: None,
                value: Some(currency),
            },
        );
        let (bytes, summary) = crate::costed_bom_of_lines(lines, pricing.resolve)?;
        self.add_bytes(
            "costed_bom.csv",
            COSTED_BOM_SCHEMA_KIND,
            bytes,
            &[
                INPUT_MATERIALIZED_VIEW,
                INPUT_PRICING_CATALOG,
                INPUT_CURRENCY_SEMANTICS,
            ],
        )?;
        self.costed = Some(summary);
        Ok(())
    }

    /// Add `work_orders.csv` as the flat set does: bound to the approved plan, or not written
    /// with the reason. `diffs` gives the diffs of the plan in order, runs unfolded.
    pub fn add_work_orders<'d>(
        &mut self,
        validated: Option<&ValidatedReconcilePlan>,
        classification: Option<&PlannedChangeClassification>,
        diffs: impl FnOnce() -> Result<Box<dyn Iterator<Item = Result<UnfoldedDiff>> + 'd>>,
        designed: &mut dyn FnMut(&str, &str) -> Result<Option<WorkOrderCable>>,
    ) -> Result<()> {
        let Some(validated) = validated else {
            self.work_orders_not_written = Some(WORK_ORDERS_NOT_WRITTEN_NO_PLAN);
            return Ok(());
        };
        let digest = reconcile_plan_digest(validated)?;
        self.inputs.insert(
            INPUT_RECONCILE_PLAN.to_string(),
            InputBinding {
                kind: RECONCILE_PLAN_INPUT_KIND.into(),
                digest: digest.clone(),
                media_type: None,
                value: None,
            },
        );
        self.plan_digest = Some(digest);
        let mut work_inputs = vec![
            INPUT_RECONCILE_PLAN,
            INPUT_MATERIALIZED_VIEW,
            INPUT_ARTIFACT_OPTIONS,
        ];
        if let Some(planned) = classification {
            self.inputs.insert(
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
        // RT-ARCH-767: every diff is work; the classification only labels it.
        if validated.plan().diffs.is_empty() {
            self.work_orders_not_written = Some(WORK_ORDERS_NOT_WRITTEN_NO_DIFFS);
            return Ok(());
        }
        let diffs = diffs()?;
        self.add_streamed(
            "work_orders.csv",
            WORK_ORDERS_SCHEMA_KIND,
            None,
            &work_inputs,
            |out| {
                crate::write_unfolded_work_orders(out, diffs, classification, designed).map(|_| ())
            },
        )?;
        Ok(())
    }

    /// Add the caller-rendered files (`authority.json`) as the flat set does.
    pub fn add_caller_files(&mut self, caller_files: &[CallerArtifactFile]) -> Result<()> {
        if caller_files.is_empty() {
            return Ok(());
        }
        self.inputs.insert(
            INPUT_CALLER_METADATA.to_string(),
            InputBinding {
                kind: CALLER_RENDERED_FILE_INPUT_KIND.into(),
                digest: canonical_json_digest(&serde_json::json!(caller_files
                    .iter()
                    .map(|file| (file.relative_path.clone(), exact_sha256_digest(&file.bytes)))
                    .collect::<BTreeMap<_, _>>()))?,
                media_type: None,
                value: None,
            },
        );
        for file in caller_files {
            anyhow::ensure!(
                matches!(family(&file.schema_kind), Some(Family { path: FamilyPath::Fixed(path), .. }) if *path == file.relative_path)
                    && file.schema_kind == EGRESS_AUTHORITY_SCHEMA_KIND,
                "caller artifact '{}' is not a registered caller-rendered family",
                file.relative_path
            );
            self.add_bytes(
                &file.relative_path,
                &file.schema_kind,
                file.bytes.clone(),
                &[INPUT_CALLER_METADATA],
            )?;
        }
        Ok(())
    }

    /// Bind the manifest: the files in path order, one manifest of the flat set's format.
    pub fn finish(mut self) -> Result<PreparedArtifactSet> {
        let mut panel_sheets = None;
        if self.face_sheets {
            let manifest = crate::panel_face_sheet_manifest_of(
                std::mem::take(&mut self.panel_entries).into_iter().map(Ok),
            )?;
            self.add_bytes(
                &format!("panels/{PANEL_FACE_SHEET_MANIFEST_NAME}"),
                PANEL_FACE_SHEET_MANIFEST_FORMAT,
                manifest.clone(),
                &Self::VIEW_INPUTS,
            )?;
            let mut sheets = std::mem::take(&mut self.panel_sheets);
            sheets.push(crate::PreparedPanelArtifact {
                panel_id: None,
                file_name: PANEL_FACE_SHEET_MANIFEST_NAME.to_string(),
                bytes: manifest,
                staged: None,
            });
            panel_sheets = Some(sheets);
        }
        self.files
            .sort_by(|left, right| left.entry.relative_path.cmp(&right.entry.relative_path));
        for pair in self.files.windows(2) {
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
            inputs: self.inputs,
            entries: self.files.iter().map(|file| file.entry.clone()).collect(),
        };
        let mut manifest_bytes = serde_json::to_vec_pretty(&manifest)
            .context("Failed to serialize artifact set manifest")?;
        manifest_bytes.push(b'\n');
        Ok(PreparedArtifactSet {
            _stage: Some(self.stage),
            files: self.files,
            panel_sheets,
            manifest_bytes,
            plan_digest: self.plan_digest,
            costed: self.costed,
            bom_coverage: self.bom_coverage,
            work_orders_not_written: self.work_orders_not_written,
        })
    }
}
