//! Term-model-backed manufacturing review bundles (RT-ARCH-1041). CSV remains a projection;
//! changing a design requires editing its authored source and regenerating.
//!
//! The bundle carries the sealed term model (`model.sqlite` and its seal, bound by digest), never a
//! flat snapshot. This crate is layer 3 of the trusted construction base and does not depend on the
//! engine: a composition root implements [`TermManufacturingProducer`] (it opens the sealed model,
//! derives one record per authored part type and the digest of every projection, streaming each
//! projection through a hasher), and this crate re-checks every digest, compares the companion,
//! compares the digest of every projection file with the derived one, and checks the membership.
//! Nothing here holds a projection in memory or lists a placement.
use crate::{CallerArtifactFile, StreamedFile, TermSetBuilder};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

/// The schedule/BOM projection files whose digests the companion records.
pub const MANUFACTURING_PROJECTION_NAMES: [&str; 5] = [
    "cable_schedule.csv",
    "bom.csv",
    "validated_materialized_bom.csv",
    "validated_materialized_bom.receipt.json",
    "cable_assembly_schedule.csv",
];
pub(crate) const COMPANION_NAME: &str = "manufacturing.v1.json";
/// Format of the manufacturing companion document.
pub const MANUFACTURING_COMPANION_FORMAT: &str = "computwin.native-manufacturing.v1";
pub(crate) const COMPANION_FORMAT: &str = MANUFACTURING_COMPANION_FORMAT;
pub(crate) const MODEL_NAME: &str = "manufacturing-model.sqlite";
/// Schema kind of the manufacturing sealed term model file.
pub const MANUFACTURING_NATIVE_MODEL_SCHEMA_KIND: &str = "computwin.manufacturing-term-model.v1";
pub(crate) const MODEL_KIND: &str = MANUFACTURING_NATIVE_MODEL_SCHEMA_KIND;
pub(crate) const SEAL_NAME: &str = "manufacturing-model.seal.json";
/// Schema kind of the manufacturing sealed term model's seal file.
pub const MANUFACTURING_NATIVE_MODEL_INTEGRITY_SCHEMA_KIND: &str =
    "computwin.manufacturing-term-model-seal.v1";
pub(crate) const SEAL_KIND: &str = MANUFACTURING_NATIVE_MODEL_INTEGRITY_SCHEMA_KIND;
/// Schema kind of the manufacturing cable-schedule projection.
pub const MANUFACTURING_CABLE_SCHEDULE_SCHEMA_KIND: &str =
    "computwin.manufacturing-cable-schedule.projection.v1";
pub(crate) const SCHEDULE_KIND: &str = MANUFACTURING_CABLE_SCHEDULE_SCHEMA_KIND;

/// One source-bound part type: recorded once per authored part (a term), never per placement.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartRecord {
    pub kind: String,
    pub specification_id: String,
    pub specification_revision: String,
    pub specification_digest: String,
    /// How many times the part is placed: the stored placement count of its term, never a listing.
    pub placements: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binary_map: Option<fabric_model::binary_cable_map::BinaryCablePositionMap>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panel: Option<PanelRecord>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelRecord {
    pub front: Vec<String>,
    pub back: Vec<String>,
    pub mapping: Vec<usize>,
    pub inventory: Value,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PartQuantity {
    specification_id: String,
    specification_revision: String,
    specification_digest: String,
    /// The sum of the placements of the part types that share this specification.
    quantity: u64,
    terms: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Companion {
    format: String,
    evidence_level: String,
    model_digest: String,
    upstream_digest: String,
    parts: BTreeMap<String, PartRecord>,
    manufacturing_bom: Vec<PartQuantity>,
    projections: BTreeMap<String, String>,
}

/// What a composition root derives from a sealed term model for a manufacturing bundle.
pub struct TermManufacturingFacts {
    /// One record per source-bound part type (term label to record).
    pub parts: BTreeMap<String, PartRecord>,
    /// The digest (`sha256:<hex>`) of each projection by relative path
    /// ([`MANUFACTURING_PROJECTION_NAMES`]) as rendered from the term model.
    pub projections: BTreeMap<String, String>,
    /// The digest of the upstream receipt the bundle's input binds (the chain over the sealed
    /// term model).
    pub upstream_digest: String,
}

/// Opens a sealed term model and derives its manufacturing facts. Implemented above this crate
/// (RT-ARCH-257); it verifies the model file against the seal with the engine's rules.
pub trait TermManufacturingProducer {
    fn facts(&self, model_file: &Path, seal: &[u8]) -> Result<TermManufacturingFacts>;
}

#[cfg(test)]
fn exact_digest(bytes: &[u8]) -> String {
    crate::exact_sha256_digest(bytes)
}

/// The seal names the file's digest; a mismatch is the engine's own integrity refusal.
fn check_seal_digest(model_digest: &str, seal: &[u8]) -> Result<()> {
    let seal: Value = serde_json::from_slice(seal).context("read the manufacturing model seal")?;
    ensure!(
        seal["sha256"].as_str() == Some(model_digest.trim_start_matches("sha256:")),
        "system model integrity mismatch"
    );
    Ok(())
}

fn check_parts(parts: &BTreeMap<String, PartRecord>) -> Result<()> {
    ensure!(
        !parts.is_empty(),
        "manufacturing requires a supported native panel or mapped binary cable"
    );
    for (term, part) in parts {
        ensure!(
            part.specification_digest.starts_with("sha256:")
                && part.specification_digest.len() == 71
                && (part.binary_map.is_some() != part.panel.is_some()),
            "manufacturing part {term} is not one source-bound binary cable or panel"
        );
    }
    Ok(())
}

fn companion(
    model_digest: &str,
    upstream_digest: &str,
    parts: &BTreeMap<String, PartRecord>,
    projections: &BTreeMap<String, String>,
) -> Result<Companion> {
    ensure!(
        projections
            .keys()
            .all(|name| MANUFACTURING_PROJECTION_NAMES.contains(&name.as_str())),
        "manufacturing companion digests only schedule/BOM projections"
    );
    let mut groups: BTreeMap<(&str, &str, &str), (u64, Vec<String>)> = BTreeMap::new();
    for (term, part) in parts {
        let group = groups
            .entry((
                &part.specification_id,
                &part.specification_revision,
                &part.specification_digest,
            ))
            .or_default();
        group.0 = group
            .0
            .checked_add(part.placements)
            .context("a part is placed more than u64 times")?;
        group.1.push(term.clone());
    }
    let manufacturing_bom = groups
        .into_iter()
        .map(|((id, revision, digest), (quantity, terms))| PartQuantity {
            specification_id: id.into(),
            specification_revision: revision.into(),
            specification_digest: digest.into(),
            quantity,
            terms,
        })
        .collect();
    Ok(Companion {
        format: COMPANION_FORMAT.into(),
        evidence_level: "diagnostic_only".into(),
        model_digest: model_digest.into(),
        upstream_digest: upstream_digest.into(),
        parts: parts.clone(),
        manufacturing_bom,
        projections: projections.clone(),
    })
}

fn projection_kind(name: &str) -> Result<&'static str> {
    Ok(match name {
        "cable_schedule.csv" => SCHEDULE_KIND,
        "bom.csv" => crate::artifact_set::BOM_SCHEMA_KIND,
        "validated_materialized_bom.csv" => {
            crate::artifact_set::VALIDATED_MATERIALIZED_BOM_SCHEMA_KIND
        }
        "validated_materialized_bom.receipt.json" => crate::MATERIALIZED_BOM_RECEIPT_FORMAT,
        "cable_assembly_schedule.csv" => crate::artifact_set::CABLE_ASSEMBLY_SCHEDULE_SCHEMA_KIND,
        name => anyhow::bail!("unsupported manufacturing artifact {name}"),
    })
}

/// Add the files that make `set` a manufacturing bundle: the sealed term model (copied from
/// `model_file` into its staging file as it is digested), its seal, the companion, and the
/// caller's authority file. `projections` are the digests of the projection files already added
/// to `set` (by [`MANUFACTURING_PROJECTION_NAMES`]).
pub fn add_manufacturing_files(
    set: &mut TermSetBuilder,
    model_file: &Path,
    seal: &[u8],
    upstream_digest: &str,
    parts: &BTreeMap<String, PartRecord>,
    projections: &BTreeMap<String, StreamedFile>,
    caller_files: &[CallerArtifactFile],
) -> Result<()> {
    check_parts(parts)?;
    for file in caller_files {
        ensure!(
            file.relative_path == "authority.json",
            "unsupported manufacturing caller metadata"
        );
        validate_authority(&file.bytes)?;
    }
    let inputs = TermSetBuilder::VIEW_INPUTS;
    let model = set.add_streamed(MODEL_NAME, MODEL_KIND, None, &inputs, |out| {
        let mut file = std::fs::File::open(model_file)
            .with_context(|| format!("open {}", model_file.display()))?;
        std::io::copy(&mut file, out)?;
        Ok(())
    })?;
    check_seal_digest(&model.digest, seal)?;
    set.add_bytes(SEAL_NAME, SEAL_KIND, seal.to_vec(), &inputs)?;
    let digests = projections
        .iter()
        .map(|(name, file)| (name.clone(), file.digest.clone()))
        .collect();
    let companion = companion(&model.digest, upstream_digest, parts, &digests)?;
    set.add_bytes(
        COMPANION_NAME,
        COMPANION_FORMAT,
        serde_json::to_vec_pretty(&companion)?,
        &inputs,
    )?;
    set.add_caller_files(caller_files)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DiagnosticAuthority {
    schema_version: u32,
    policy: String,
    evidence_level: String,
    policy_satisfied: bool,
}
fn validate_authority(bytes: &[u8]) -> Result<()> {
    let value: DiagnosticAuthority = fabric_model::codec::decode_json(
        bytes,
        fabric_model::codec::DocumentContext::new("manufacturing_authority", "1"),
    )?;
    ensure!(
        value.schema_version == 1
            && value.policy == "diagnostic_review"
            && value.evidence_level == "diagnostic_only"
            && value.policy_satisfied,
        "manufacturing bundles carry diagnostic review authority only"
    );
    Ok(())
}

/// The sealed term model of a verified bundle: the file the new workspace is seeded from, and its
/// seal.
pub struct ImportedTermModel {
    pub model_file: PathBuf,
    pub seal: Vec<u8>,
}

/// Verify a complete term-model-backed artifact set and return its sealed model. The companion
/// and the digest of every projection file are compared with what the producer derives from the
/// sealed model; coherent rehashing cannot turn edited CSV rows into a changed design.
pub fn import_manufacturing_set(
    directory: &Path,
    producer: &dyn TermManufacturingProducer,
) -> Result<ImportedTermModel> {
    let verified = crate::verify_artifact_set(directory, &Default::default())?;
    let read = |name: &str| {
        std::fs::read(directory.join(name))
            .with_context(|| format!("manufacturing bundle requires {name}"))
    };
    let entry_digest = |name: &str| -> Result<String> {
        verified
            .entries
            .iter()
            .find(|entry| entry.relative_path == name)
            .map(|entry| entry.digest.clone())
            .with_context(|| format!("manufacturing bundle requires {name}"))
    };
    let seal = read(SEAL_NAME)?;
    let model_digest = entry_digest(MODEL_NAME)?;
    check_seal_digest(&model_digest, &seal)?;
    let model_file = directory.join(MODEL_NAME);
    let facts = producer
        .facts(&model_file, &seal)
        .context("manufacturing requires a valid sealed term model")?;
    check_parts(&facts.parts)?;
    let actual: Companion = fabric_model::codec::decode_json(
        &read(COMPANION_NAME)?,
        fabric_model::codec::DocumentContext::new("native_manufacturing", "1"),
    )?;
    let expected = companion(
        &model_digest,
        &facts.upstream_digest,
        &facts.parts,
        &facts.projections,
    )?;
    let mut membership: BTreeSet<String> = facts.projections.keys().cloned().collect();
    membership.extend([COMPANION_NAME.into(), MODEL_NAME.into(), SEAL_NAME.into()]);
    if verified
        .entries
        .iter()
        .any(|entry| entry.relative_path == "authority.json")
    {
        validate_authority(&read("authority.json")?)?;
        membership.insert("authority.json".into());
    }
    ensure!(verified.entries.iter().map(|entry| entry.relative_path.clone()).collect::<BTreeSet<_>>() == membership,
        "manufacturing bundle must contain exactly its complete source, companion and schedule/BOM projections");
    for entry in &verified.entries {
        let expected_kind = match entry.relative_path.as_str() {
            COMPANION_NAME => COMPANION_FORMAT,
            MODEL_NAME => MODEL_KIND,
            SEAL_NAME => SEAL_KIND,
            "authority.json" => crate::EGRESS_AUTHORITY_SCHEMA_KIND,
            name => projection_kind(name)?,
        };
        ensure!(
            entry.schema_kind == expected_kind,
            "manufacturing artifact {} requires schema {expected_kind}, found {}",
            entry.relative_path,
            entry.schema_kind
        );
    }
    for (name, expected) in &facts.projections {
        ensure!(
            &entry_digest(name)? == expected,
            "manufacturing artifact {name} differs from its complete source-derived projection"
        );
    }
    ensure!(
        actual == expected,
        "manufacturing companion differs from its sealed term model or complete projections"
    );
    crate::verify_artifact_set(
        directory,
        &crate::ArtifactSetExpectations {
            upstream_receipt_digest: Some(facts.upstream_digest.clone()),
            ..Default::default()
        },
    )?;
    Ok(ImportedTermModel { model_file, seal })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(binary: bool, panel: bool) -> PartRecord {
        PartRecord {
            kind: "binary_cable".into(),
            specification_id: "s".into(),
            specification_revision: "1".into(),
            specification_digest: format!("sha256:{}", "0".repeat(64)),
            placements: 2,
            binary_map: binary.then(|| unreachable!("no map is built in this test")),
            panel: panel.then(|| PanelRecord {
                front: vec![],
                back: vec![],
                mapping: vec![],
                inventory: Value::Null,
            }),
        }
    }

    #[test]
    fn a_seal_that_names_another_file_digest_is_refused_by_name() {
        let seal = serde_json::to_vec(&serde_json::json!({"sha256": "00"})).unwrap();
        let error = check_seal_digest(&exact_digest(b"model"), &seal)
            .unwrap_err()
            .to_string();
        assert!(error.contains("system model integrity mismatch"), "{error}");
        let good = serde_json::to_vec(
            &serde_json::json!({"sha256": exact_digest(b"model").trim_start_matches("sha256:")}),
        )
        .unwrap();
        check_seal_digest(&exact_digest(b"model"), &good).unwrap();
    }

    #[test]
    fn parts_are_counted_by_placements_and_a_part_is_exactly_one_kind() {
        assert!(check_parts(&BTreeMap::new()).is_err());
        // A part with neither a map nor a panel record is refused.
        assert!(check_parts(&BTreeMap::from([("t".into(), part(false, false))])).is_err());
        let parts = BTreeMap::from([
            ("a".to_owned(), part(false, true)),
            ("b".to_owned(), part(false, true)),
        ]);
        check_parts(&parts).unwrap();
        let companion = companion("sha256:m", "sha256:u", &parts, &BTreeMap::new()).unwrap();
        // Two part types of one specification, two placements each: one line of four.
        assert_eq!(companion.manufacturing_bom.len(), 1);
        assert_eq!(companion.manufacturing_bom[0].quantity, 4);
        assert_eq!(companion.manufacturing_bom[0].terms, ["a", "b"]);
    }

    #[test]
    fn a_foreign_projection_name_is_refused() {
        let error = companion(
            "sha256:m",
            "sha256:u",
            &BTreeMap::new(),
            &BTreeMap::from([("costed_bom.csv".to_owned(), "sha256:x".to_owned())]),
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("only schedule/BOM projections"), "{error}");
    }
}
