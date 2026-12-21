//! Composition-root producer for term-model manufacturing bundles (RT-ARCH-257, RT-ARCH-1041).
//!
//! `fabric-artifacts` is layer 3 of the trusted construction base and must not depend on the
//! production engine. The CLI opens the sealed term model, derives one record per authored part
//! type and renders the projections through B10a's term writers; the artifact crate re-checks
//! every digest and compares the companion and every file.
//!
//! One function renders the projections ([`render`]) and two sinks take them: the staging files of
//! an export ([`BuilderSink`]) and the digests of an import ([`DigestSink`]), so the bytes an
//! import expects are the bytes an export wrote. Nothing lists a placement: parts are per term
//! with the stored placement count, cables stream one row each.
use anyhow::{ensure, Context, Result};
use fabric_artifacts::{
    ImportedTermModel, PanelRecord, PartRecord, StreamedFile, TermManufacturingFacts,
    TermManufacturingProducer, TermSetBuilder, TermUpstream,
};
use fabric_engine::model_store::{physical, Seal, StoredModel};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Opens the sealed term model of a bundle with the production engine.
///
/// D3: with `anchor_source`, the model is admitted only when the authored project builds the same
/// physical model again (`rebuild_matching`, the rebuild `validate --sources` does: the same
/// `model_id`, the same rows); an unanchored model and any mismatch are refused. Without it the
/// open is the source-free diagnostic reopen and the caller must not present the bundle as
/// source-anchored.
#[derive(Default)]
pub(crate) struct EngineTermProducer {
    pub(crate) anchor_source: Option<PathBuf>,
}

impl TermManufacturingProducer for EngineTermProducer {
    fn facts(&self, model_file: &Path, seal: &[u8]) -> Result<TermManufacturingFacts> {
        let seal = Seal::from_json(seal)?;
        let stored = open_model(model_file, &seal, self.anchor_source.as_deref())?;
        let upstream = upstream_of(&seal);
        let scratch = tempfile::tempdir().context("create a scratch directory")?;
        let mut sink = DigestSink::default();
        let (rendered, _) = render(&stored.model, &upstream, scratch.path(), &mut sink)?;
        let projections = rendered
            .into_iter()
            .map(|(name, file)| (name, file.digest))
            .collect();
        Ok(TermManufacturingFacts {
            parts: derive_parts(&stored)?,
            projections,
            upstream_digest: upstream.digest()?,
        })
    }
}

fn upstream_of(seal: &Seal) -> TermUpstream {
    TermUpstream {
        model_sha256: format!("sha256:{}", seal.sha256),
        model_id: seal.model_id.clone(),
    }
}

/// D3: the anchor is the term rebuild `validate --sources` does: the authored project builds the
/// same term model again (same `model_id`, same rows) under the constraint mode the model records.
fn open_model(model_file: &Path, seal: &Seal, anchor: Option<&Path>) -> Result<StoredModel> {
    let db = physical::open_sealed(model_file, seal)?;
    let stored = physical::load_primary(&db)?;
    if let Some(source) = anchor {
        let scratch = tempfile::tempdir()?;
        crate::snapshot_compiler::rebuild_matching_saved(
            source,
            scratch.path(),
            stored.optical_budgets()?.constraints,
            seal,
            &stored,
        )
        .context("the authored source inputs differ from the sealed physical model")?;
    }
    Ok(stored)
}

/// Admit the authored anchor of the sealed model a workspace holds.
pub(crate) fn admit_term_anchor_of(
    term: &fabric_workspace::TermModel,
    source: &Path,
) -> Result<()> {
    let scratch = tempfile::tempdir().context("create a scratch directory")?;
    let model_file = scratch.path().join("model.sqlite");
    std::fs::write(&model_file, term.model_bytes())?;
    let seal = Seal::from_json(term.seal_bytes())?;
    open_model(&model_file, &seal, Some(source)).map(|_| ())
}

/// The manufacturing bundle of a sealed term model, rendered into the staging directory of the
/// set: the model and its seal, the companion, the schedule with its companion column, the BOM
/// and the validated BOM with its receipt.
pub(crate) fn prepare_term_manufacturing_set(
    term: &fabric_workspace::TermModel,
    anchor_source: Option<&PathBuf>,
    caller_files: &[fabric_artifacts::CallerArtifactFile],
    stage_parent: &Path,
) -> Result<fabric_artifacts::PreparedArtifactSet> {
    std::fs::create_dir_all(stage_parent)
        .with_context(|| format!("create {}", stage_parent.display()))?;
    let scratch = tempfile::Builder::new()
        .prefix("computwin-model-")
        .tempdir_in(stage_parent)
        .context("create a scratch directory for the term model")?;
    let model_file = scratch.path().join("model.sqlite");
    std::fs::write(&model_file, term.model_bytes())?;
    let seal = Seal::from_json(term.seal_bytes())?;
    let stored = open_model(&model_file, &seal, anchor_source.map(PathBuf::as_path))?;
    crate::term_artifacts::check_term_cable_contracts(&stored.model)?;
    crate::term_artifacts::check_term_part_contracts(&stored.model)?;
    let parts = derive_parts(&stored)?;
    let upstream = upstream_of(&seal);
    let options = fabric_artifacts::ArtifactOptions {
        cable_schedule: true,
        bom: true,
        labels: false,
        face_sheets: false,
        work_orders: false,
    };
    let mut set = TermSetBuilder::new(&upstream, &options, stage_parent)?;
    let (projections, coverage) = render(
        &stored.model,
        &upstream,
        stage_parent,
        &mut BuilderSink { set: &mut set },
    )?;
    set.set_bom_coverage(coverage);
    fabric_artifacts::add_manufacturing_files(
        &mut set,
        &model_file,
        term.seal_bytes(),
        &upstream.digest()?,
        &parts,
        &projections,
        caller_files,
    )?;
    set.finish()
}

/// Verify a bundle directory and return the sealed term model its new workspace is seeded from.
pub(crate) fn import_bundle(
    directory: &Path,
    anchor_source: Option<&PathBuf>,
) -> Result<ImportedTermModel> {
    fabric_artifacts::import_manufacturing_set(
        directory,
        &EngineTermProducer {
            anchor_source: anchor_source.cloned(),
        },
    )
}

// ---------------------------------------------------------------------------------------------
// The projections

/// Takes a rendered projection: a file of an export, or the digest of an import.
trait Sink {
    fn streamed(
        &mut self,
        name: &str,
        kind: &str,
        produce: &mut dyn FnMut(&mut dyn Write) -> Result<()>,
    ) -> Result<StreamedFile>;
    fn bytes(&mut self, name: &str, kind: &str, bytes: Vec<u8>) -> Result<StreamedFile>;
}

struct BuilderSink<'a> {
    set: &'a mut TermSetBuilder,
}

impl Sink for BuilderSink<'_> {
    fn streamed(
        &mut self,
        name: &str,
        kind: &str,
        produce: &mut dyn FnMut(&mut dyn Write) -> Result<()>,
    ) -> Result<StreamedFile> {
        self.set
            .add_streamed(name, kind, None, &TermSetBuilder::VIEW_INPUTS, |out| {
                produce(out)
            })
    }
    fn bytes(&mut self, name: &str, kind: &str, bytes: Vec<u8>) -> Result<StreamedFile> {
        let file = digest_of(&bytes);
        self.set
            .add_bytes(name, kind, bytes, &TermSetBuilder::VIEW_INPUTS)?;
        Ok(file)
    }
}

/// Hashes what is written and keeps nothing.
#[derive(Default)]
struct DigestSink;

struct HashWriter {
    hasher: Sha256,
    size: u64,
}

impl Write for HashWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.hasher.update(buf);
        self.size += buf.len() as u64;
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn digest_of(bytes: &[u8]) -> StreamedFile {
    StreamedFile {
        size_bytes: bytes.len() as u64,
        digest: format!("sha256:{:x}", Sha256::digest(bytes)),
    }
}

impl Sink for DigestSink {
    fn streamed(
        &mut self,
        _name: &str,
        _kind: &str,
        produce: &mut dyn FnMut(&mut dyn Write) -> Result<()>,
    ) -> Result<StreamedFile> {
        let mut writer = HashWriter {
            hasher: Sha256::new(),
            size: 0,
        };
        produce(&mut writer)?;
        Ok(StreamedFile {
            size_bytes: writer.size,
            digest: format!("sha256:{:x}", writer.hasher.finalize()),
        })
    }
    fn bytes(&mut self, _name: &str, _kind: &str, bytes: Vec<u8>) -> Result<StreamedFile> {
        Ok(digest_of(&bytes))
    }
}

/// Render the projections of the manufacturing bundle of `model` into `sink`, from B10a's term
/// writers: the schedule one row per cable (streamed, marked with the companion column), the BOM
/// by term times placements, the validated BOM and its receipt over the sealed model. The
/// assembly schedule carries all terminal states when the model places a harness.
fn render(
    model: &fabric_model::normalized::Model,
    upstream: &TermUpstream,
    spill_parent: &Path,
    sink: &mut dyn Sink,
) -> Result<(
    BTreeMap<String, StreamedFile>,
    fabric_artifacts::BomCoverage,
)> {
    use fabric_artifacts::{
        BOM_SCHEMA_KIND, MATERIALIZED_BOM_RECEIPT_FORMAT, VALIDATED_MATERIALIZED_BOM_SCHEMA_KIND,
    };
    let mut files = BTreeMap::new();
    files.insert(
        "cable_schedule.csv".to_owned(),
        sink.streamed(
            "cable_schedule.csv",
            fabric_artifacts::MANUFACTURING_CABLE_SCHEDULE_SCHEMA_KIND,
            &mut |out| {
                crate::term_artifacts::write_term_cable_schedule(model, out, spill_parent, true)
                    .map(|_| ())
            },
        )?,
    );
    if crate::term_artifacts::has_assemblies(model) {
        let name = "cable_assembly_schedule.csv";
        files.insert(
            name.to_owned(),
            sink.streamed(
                name,
                fabric_artifacts::CABLE_ASSEMBLY_SCHEDULE_SCHEMA_KIND,
                &mut |out| {
                    crate::term_artifacts::write_term_assembly_schedule(model, out).map(|_| ())
                },
            )?,
        );
    }
    let kinds = crate::term_artifacts::term_cable_kinds(model)?;
    let lines = crate::term_artifacts::term_bom_lines(model, &kinds)?;
    files.insert(
        "bom.csv".to_owned(),
        sink.bytes(
            "bom.csv",
            BOM_SCHEMA_KIND,
            fabric_artifacts::bom_csv_bytes(&lines)?,
        )?,
    );
    let mut coverage = fabric_artifacts::BomCoverage::default();
    let validated = sink.streamed(
        "validated_materialized_bom.csv",
        VALIDATED_MATERIALIZED_BOM_SCHEMA_KIND,
        &mut |out| {
            (_, coverage) =
                crate::term_artifacts::write_term_validated_bom(model, out, spill_parent)?;
            Ok(())
        },
    )?;
    files.insert(
        "validated_materialized_bom.receipt.json".to_owned(),
        sink.bytes(
            "validated_materialized_bom.receipt.json",
            MATERIALIZED_BOM_RECEIPT_FORMAT,
            upstream.bom_receipt(&validated.digest, validated.size_bytes)?,
        )?,
    );
    files.insert("validated_materialized_bom.csv".to_owned(), validated);
    Ok((files, coverage))
}

// ---------------------------------------------------------------------------------------------
// The part records

/// The specification a term is bound to, from the stored bindings.
fn specification_of(
    stored: &StoredModel,
    binding: &str,
) -> Result<fabric_verilog::specification::ComponentSpecification> {
    let key = stored
        .bindings
        .bindings
        .get(binding)
        .and_then(|value| value["specification_id"].as_str())
        .context("a stored binding names no specification")?;
    let spec = stored
        .bindings
        .specifications
        .get(key)
        .with_context(|| format!("the stored bindings hold no specification {key}"))?;
    Ok(serde_json::from_value(spec.clone())?)
}

/// One record per authored part type: a cable type with a binary position map, and a panel with
/// a profile. A record belongs to a term of the model and carries the term's stored placement
/// count; its size follows the term, never its placements. The map's connector ids are spelled
/// relative to the cable, so one record serves every placement whatever its orientation.
fn derive_parts(stored: &StoredModel) -> Result<BTreeMap<String, PartRecord>> {
    use fabric_engine::build::routes::CableTypeRow;
    use fabric_model::normalized::Table;
    let model = &stored.model;
    let panels = source_panel_shapes(model)?;
    let mut parts = BTreeMap::new();
    for (term, binding) in &stored.bindings.terms {
        let spec = specification_of(stored, binding)?;
        let label = model.terms[term].label.clone();
        let placements = u64::try_from(model.placement_counts.get(term).copied().unwrap_or(0))
            .context("a term is placed more than u64 times")?;
        let record = |binary_map, panel| -> Result<PartRecord> {
            Ok(PartRecord {
                kind: if panel_is(&panel) {
                    "panel"
                } else {
                    "binary_cable"
                }
                .into(),
                specification_id: spec.id.clone(),
                specification_revision: spec.revision.clone(),
                specification_digest: spec_digest(&spec)?,
                placements,
                binary_map,
                panel,
            })
        };
        let map = model
            .rows
            .iter()
            .filter(|(key, _)| key.table == Table::CableTypes && key.term == *term)
            .find_map(|(_, value)| {
                serde_json::from_value::<CableTypeRow>(value.clone())
                    .ok()
                    .and_then(|row| row.binary_map)
            });
        if let Some(map) = map {
            parts.insert(label.clone(), record(Some(map), None)?);
        }
        if let Some(source) = &spec.panel {
            ensure!(spec.lane_groups.is_empty(),
                "manufacturing panel {label}: grouped-lane panel profiles are unsupported; use the original native model");
            let panel = panels.get(term).with_context(|| {
                format!("manufacturing panel {label} has no source-bound inventory")
            })?;
            ensure!(
                panel.panel_type == spec.id,
                "manufacturing panel {label} differs from its bound part type"
            );
            let ports = |ids: &[String]| -> Vec<String> {
                ids.iter()
                    .map(|id| panel_port_name(&panel.id, id))
                    .collect()
            };
            ensure!(panel.positions as usize == source.front.len()
                && panel.back_positions.is_none() && panel.front_connector.is_none()
                && panel.back_connector.is_none()
                && panel.front_ports.as_ref() == Some(&ports(&source.front))
                && panel.back_ports.as_ref() == Some(&ports(&source.back))
                && serde_json::to_value(&panel.wiring)? == serde_json::to_value(&source.wiring)?
                && spec.terminals.iter().all(|t| t.connector.as_deref() == Some(panel.connector_type.as_str())),
                "manufacturing panel {label}: inventory or ordered mapping differs from its bound source specification");
            panel
                .validate_authored_ports()
                .map_err(anyhow::Error::msg)?;
            let inventory = fabric_engine::materialization::panel_inventory(panel, vec![], vec![]);
            parts.insert(
                label,
                record(
                    None,
                    Some(PanelRecord {
                        front: source.front.clone(),
                        back: source.back.clone(),
                        mapping: source.mapping().map_err(|e| anyhow::anyhow!("{e}"))?,
                        inventory: serde_json::to_value(inventory)?,
                    }),
                )?,
            );
        }
    }
    Ok(parts)
}

fn panel_is(panel: &Option<PanelRecord>) -> bool {
    panel.is_some()
}

/// A panel row lives on its containing term. Normalize its port identities to the part
/// type and discard installation coordinates before comparing repeated instances.
fn source_panel_shapes(
    model: &fabric_model::normalized::Model,
) -> Result<BTreeMap<fabric_model::normalized::TermKey, fabric_model::PatchPanelDef>> {
    use fabric_engine::build::{wiring::Structure, LocalCell};
    use fabric_model::normalized::{absolutize_str, relativize_str, Table, REL};
    let index = fabric_reconcile::term_runs::PlacementIndex::new(model);
    let mut panels = BTreeMap::new();
    for (key, value) in model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::Panels)
    {
        let mut panel: fabric_model::PatchPanelDef = serde_json::from_value(value.clone())?;
        let local = if key.term == model.root {
            panel.id.strip_prefix(REL).unwrap_or(&panel.id)
        } else {
            panel
                .id
                .strip_prefix(REL)
                .context("a stored panel must name its placement relative to its containing term")?
        }
        .trim_start_matches('/');
        let resolved = index.resolve_from(key.term, local);
        ensure!(
            resolved.rest.is_empty(),
            "no panel cell at {local} in term {}",
            key.term.0
        );
        let owner = resolved.chain.iter().fold(key.term, |parent, cell| {
            model.child(parent, LocalCell(*cell as u32))
        });
        let name = &model.terms[&owner].label;
        for port in panel
            .front_ports
            .iter_mut()
            .chain(&mut panel.back_ports)
            .flatten()
        {
            let local = relativize_str(port, &panel.id)
                .with_context(|| format!("panel {} does not own port {port}", panel.id))?;
            *port = absolutize_str(&local, name);
        }
        panel.id = name.clone();
        panel.rack_id.clear();
        panel.position_3d = None;
        panel.tray = None;
        panel.label = None;
        if let Some(other) = panels.insert(owner, panel.clone()) {
            ensure!(
                serde_json::to_value(other)? == serde_json::to_value(&panel)?,
                "manufacturing panel {name} has inconsistent part inventory"
            );
        }
    }
    Ok(panels)
}

fn spec_digest(spec: &fabric_verilog::specification::ComponentSpecification) -> Result<String> {
    Ok(format!(
        "sha256:{:x}",
        Sha256::digest(serde_json::to_vec(spec)?)
    ))
}

/// Model port identity of a panel port: the owner instance plus the producer's
/// authored-identity escaping of the port id.
fn panel_port_name(owner: &str, id: &str) -> String {
    format!("{owner}/{}", fabric_verilog::identity::escape(id))
}

#[cfg(test)]
mod tests {
    use super::panel_port_name;
    use super::*;

    /// RT-ARCH-1041 law 1, in process: producing a bundle from a sealed term model and importing
    /// it takes no flat expansion on this thread.
    #[test]
    fn producing_and_importing_a_bundle_make_no_flat_expansion() {
        crate::cmd::register();
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let entry = root.join("examples/designs/binary-cable-shuffle/design.v");
        let scratch = tempfile::tempdir().unwrap();
        let model_dir = scratch.path().join("model.graph");
        crate::snapshot_compiler::build_archive(
            &entry,
            &model_dir,
            fabric_model::optical::ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let seal = std::fs::read(model_dir.join("trust/model.sqlite.json")).unwrap();
        let term = fabric_workspace::TermModel::read(
            &model_dir.join("model.sqlite"),
            &seal,
            "manufacturing test",
        )
        .unwrap();

        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let bundle = prepare_term_manufacturing_set(&term, None, &[], scratch.path()).unwrap();
        let bundle_dir = scratch.path().join("bundle");
        bundle.commit(&bundle_dir).unwrap();
        let imported = import_bundle(&bundle_dir, None).unwrap();
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before,
            "the bundle was made or read through a flat expansion"
        );
        assert_eq!(
            std::fs::read(&imported.model_file).unwrap(),
            term.model_bytes()
        );
        assert_eq!(imported.seal, seal);
    }

    #[test]
    fn panel_port_names_use_the_producer_identity_escaping() {
        // Shipped examples only use plain port ids, so the escaping step is
        // pinned here: a raw id containing '/' must not reach the model.
        assert_eq!(panel_port_name("panel", "front/0"), "panel/front%2F0");
        assert_eq!(panel_port_name("panel", "p0"), "panel/p0");
    }

    #[test]
    fn source_panel_shapes_accepts_root_term_panel_without_rel_prefix() {
        use fabric_model::normalized::{Cell, Model, RowKey, Table, Term, TermKey};

        let root = TermKey(0);
        let panel_term = TermKey(1);
        let mut terms = BTreeMap::new();
        terms.insert(
            root,
            Term {
                label: "design".into(),
                variant_of: None,
                reason: None,
            },
        );
        terms.insert(
            panel_term,
            Term {
                label: "rt_panel1".into(),
                variant_of: None,
                reason: None,
            },
        );
        let mut cells = BTreeMap::new();
        cells.insert(
            root,
            vec![Cell {
                name: "p_root".into(),
                child: panel_term,
                specification: Some("spec.panel.v1".into()),
                original_module: "rt_panel1".into(),
                source: "design.v:2".into(),
            }],
        );
        let mut rows = BTreeMap::new();
        rows.insert(
            RowKey {
                term: root,
                table: Table::Panels,
                key: "0".into(),
            },
            serde_json::json!({
                "id": "p_root",
                "rack_id": "r0",
                "positions": 1,
                "connector_type": "LcDuplex",
                "panel_type": "1U",
                "label": null,
                "position_3d": null,
                "part": null,
                "modules": [],
                "accessories": [],
                "front_ports": ["p_root/front/0"],
                "back_ports": ["p_root/back/0"],
            }),
        );
        let model = Model {
            root,
            terms,
            placements: Vec::new(),
            placement_counts: [(root, 1), (panel_term, 1)].into_iter().collect(),
            variant_contexts: BTreeMap::new(),
            contexts: Default::default(),
            context_overrides: Vec::new(),
            rows,
            cells,
            placement_overrides: Vec::new(),
            root_facts: BTreeMap::new(),
            present: Default::default(),
            orders: BTreeMap::new(),
            components_indexed: false,
            ranks: BTreeMap::new(),
        };
        let shapes = source_panel_shapes(&model).unwrap();
        let normalized = shapes.get(&panel_term).unwrap();
        assert_eq!(normalized.id, "rt_panel1");
        assert_eq!(
            normalized.front_ports,
            Some(vec!["rt_panel1/front/0".to_owned()])
        );
        assert_eq!(
            normalized.back_ports,
            Some(vec!["rt_panel1/back/0".to_owned()])
        );
    }
}
