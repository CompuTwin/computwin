//! RT-ARCH-1042: the checked certificate of a sealed term model, from the verified model file.
//!
//! The facts the certificate binds are read from the stored model (`evidence_of`): the digest of
//! its sources, of its stored bindings, of its stored graph tables and its model id. The graph
//! tables are held to their derivation from the primary rows first
//! (`term_graph::hold_to_derivation`), so a table altered and resealed is refused under the graph
//! binding's name. Admission is one rebuild of the term model from the sources by the term entry
//! (decision D3): the rebuilt model gives the digests the certificate is held to.
//!
//! Nothing here reads a flat view, a flat graph or the flat project format.
mod report;
pub use report::bridges::{rederive_bridges, rederive_bridges_and_isolation};
pub use report::cable_reach::rederive_cable_reach;
pub use report::degree::rederive_uniform_degree;
pub use report::powered_direct::{
    rederive_power_budget_evidence, rederive_power_budget_policy, rederive_wired_findings,
};
pub use report::reachability::rederive_reachability;
pub use report::{
    rederive_saved_report, verify_admitted_saved_report, verify_primary_saved_report,
    verify_saved_report,
};

use anyhow::{Context, Result};
use fabric_engine::model_store::{StoredModel, ELABORATION_FACT};
use fabric_trust::native_certificate::{
    AnchorAdmission, NativeCheckOutcome, NativeDesignCertificate, NativeElaborationFacts,
};
use fabric_trust::native_term_certificate as term;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

/// Published marker for a checked term artifact.
pub const AUTHORITY_MARKER: &str = "trust/authority.json";

pub(crate) fn marker_claims_checked(
    marker: &[u8],
    model_format: fabric_model::format_id::SystemModelFormat,
) -> Result<bool> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Authority {
        schema_version: u32,
        system_model_format: fabric_model::format_id::SystemModelFormat,
        policy: String,
        evidence_level: String,
        policy_satisfied: bool,
    }
    let authority: Authority =
        serde_json::from_slice(marker).context("invalid term-model authority marker")?;
    let checked = authority.evidence_level == "checked";
    anyhow::ensure!(
        authority.schema_version == 1
            && authority.system_model_format == model_format
            && matches!(
                authority.policy.as_str(),
                "require_checked" | "diagnostic_review"
            )
            && matches!(
                authority.evidence_level.as_str(),
                "checked" | "diagnostic_only"
            )
            && authority.policy_satisfied == (authority.policy == "diagnostic_review" || checked),
        "invalid term-model authority marker"
    );
    Ok(checked)
}

pub(crate) fn verify_captured_authority(
    stored: &StoredModel,
    model_id: &str,
    certificate: &[u8],
) -> Result<bool> {
    let certificate =
        serde_json::from_slice(certificate).context("invalid checked-model certificate")?;
    check(&certificate, stored, model_id, None)
        .context("the native certificate did not re-derive")?;
    verify_saved_report(stored)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The digest of the sources in the sealed table's primary-key order.
fn source_digest(stored: &StoredModel) -> String {
    let mut hash = Sha256::new();
    let mut sources: Vec<_> = stored.sources.iter().collect();
    sources.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    for source in sources {
        for part in [&source.path, &source.sha256, &source.kind] {
            hash.update((part.len() as u64).to_le_bytes());
            hash.update(part.as_bytes());
        }
    }
    hex(&hash.finalize())
}

/// The digest of the stored bindings (specifications, bindings and the binding id of each term).
fn bindings_digest(stored: &StoredModel) -> Result<String> {
    let bytes = serde_json::to_vec(&(
        &stored.bindings.specifications,
        &stored.bindings.bindings,
        stored
            .bindings
            .terms
            .iter()
            .map(|(term, id)| (term.0, id))
            .collect::<std::collections::BTreeMap<u32, &String>>(),
    ))?;
    Ok(hex(&Sha256::digest(bytes)))
}

fn elaboration_of(stored: &StoredModel) -> Result<NativeElaborationFacts> {
    let fact = stored
        .producer
        .get(ELABORATION_FACT)
        .with_context(|| format!("the sealed model has no `{ELABORATION_FACT}` fact"))?;
    let field = |name: &str| {
        fact.get(name)
            .and_then(|v| v.as_str())
            .map(str::to_owned)
            .with_context(|| format!("the `{ELABORATION_FACT}` fact has no `{name}`"))
    };
    Ok(NativeElaborationFacts {
        profile: field("profile")?,
        tool_version: field("tool_version")?,
        constraints_profile: field("constraints_profile")?,
    })
}

/// The authored facts present that the certificate does not re-derive: the producer facts and
/// root facts that are non-empty, and the tables of the facts it does not check.
fn diagnostic_slices(stored: &StoredModel) -> Vec<String> {
    use fabric_engine::model_store::{
        HOP_BOUNDS_FACT, LATENCY_BOUNDS_FACT, LINK_REQUESTS_FACT, PLACEMENT_FRAME_CONSTRAINTS_FACT,
        RACK_UNIT_CONSTRAINTS_FACT,
    };
    use fabric_engine::term_graph::Val;
    use fabric_model::normalized::Table;
    let mut out = BTreeSet::new();
    let present = |value: &serde_json::Value| match value {
        serde_json::Value::Null => false,
        serde_json::Value::Array(a) => !a.is_empty(),
        serde_json::Value::Object(o) => !o.is_empty(),
        _ => true,
    };
    for key in [
        "hop_constraints",
        "bandwidth_constraints",
        "isolation_constraints",
        "power_budgets",
        "latency_bounds",
        "preference_assessments",
        "device_preference_assessments",
        "rack_unit_choice_clauses",
        "service_bindings",
    ] {
        let value = stored
            .producer
            .get(key)
            .or(stored.model.root_facts.get(key));
        if value.is_some_and(present) {
            out.insert(key.to_owned());
        }
    }
    for row in stored.graph.rows("term_fact") {
        if let Some(Val::Text(name)) = row.get(1) {
            // Only scoped request rows add this disclosure. Previously issued
            // certificates did not disclose a root-only link request report.
            if matches!(
                name.as_str(),
                HOP_BOUNDS_FACT
                    | LATENCY_BOUNDS_FACT
                    | LINK_REQUESTS_FACT
                    | PLACEMENT_FRAME_CONSTRAINTS_FACT
                    | RACK_UNIT_CONSTRAINTS_FACT
            ) {
                out.insert(name.clone());
            }
        }
    }
    if stored
        .constraint_declarations()
        .ok()
        .flatten()
        .is_some_and(|declarations| {
            declarations.obligations.iter().any(|clause| {
                clause.property == fabric_design::constraints::ConstraintProperty::AllowedDevices
            })
        })
    {
        out.insert("allowed_devices".to_owned());
    }
    // The optical budget is present when it assessed a link.
    if stored
        .producer
        .get(fabric_engine::model_store::OPTICAL_BUDGETS_FACT)
        .and_then(|v| v.get("classes"))
        .and_then(|v| v.as_array())
        .is_some_and(|a| !a.is_empty())
    {
        out.insert("optical_budgets".to_owned());
    }
    for (key, _) in &stored.model.rows {
        let name = match key.table {
            Table::DeviceHardwareFacts => "device_hardware_facts",
            Table::ComponentStandIns => "component_stand_ins",
            Table::ComponentOmissions => "component_omissions",
            Table::Transceivers => "transceivers",
            table if table.name().starts_with("internal_topology") => "internal_topology",
            _ => continue,
        };
        out.insert(name.to_owned());
    }
    out.into_iter().collect()
}

/// An explicitly unavailable required result never qualifies for checked evidence.
pub fn require_complete_checks(stored: &StoredModel) -> Result<()> {
    if let Some(row) = stored
        .checks
        .iter()
        .find(|row| row["details"]["status"] == "not_computed")
    {
        let name = row["check_name"]
            .as_str()
            .unwrap_or("required design check");
        let reason = row["details"]["reason"]
            .as_str()
            .unwrap_or("missing check evidence");
        anyhow::bail!("native checked certificate refused: {name} was not computed: {reason}");
    }
    Ok(())
}

/// The facts of a stored model the certificate binds. The graph tables are first held to their
/// derivation from the primary rows.
fn evidence_of(stored: &StoredModel, model_id: &str) -> Result<term::TermEvidence> {
    require_complete_checks(stored)?;
    fabric_engine::term_graph::hold_to_derivation(stored)
        .context("the stored graph tables are not the derivation from the rows")?;
    let checked_cable_assemblies =
        fabric_engine::build::assemblies::prove_saved_cable_assemblies(&stored.model)
            .context("the saved cable assembly check failed")?
            .is_some_and(|count| count != 0);
    Ok(term::TermEvidence {
        model_id: model_id.to_owned(),
        source_digest: source_digest(stored),
        bindings_digest: bindings_digest(stored)?,
        graph_digest: stored.graph.certificate_digest(),
        elaboration: elaboration_of(stored)?,
        diagnostic_slices: diagnostic_slices(stored),
        checked_cable_assemblies,
    })
}

/// What a rebuild of the term model from the sources gives for admission.
fn admission_of(rebuilt: &StoredModel) -> Result<AnchorAdmission> {
    require_complete_checks(rebuilt)?;
    Ok(AnchorAdmission {
        source_digest: source_digest(rebuilt),
        bindings_digest: bindings_digest(rebuilt)?,
    })
}

/// Hold the complete source-only folds and report to the independent rebuild.
fn hold_to_source_rebuild(stored: &StoredModel, rebuilt: &StoredModel) -> Result<()> {
    if stored.model != rebuilt.model {
        anyhow::bail!(
            "native checked certificate refused: model rows differ from the rebuild from sources"
        );
    }
    if stored.graph.certificate_digest() != rebuilt.graph.certificate_digest() {
        anyhow::bail!(
            "native checked certificate refused: graph tables differ from the rebuild from sources"
        );
    }
    if stored.checks != rebuilt.checks {
        anyhow::bail!("native checked certificate refused: design checks differ from the rebuild from sources");
    }
    Ok(())
}

/// Mint the certificate of `stored` (whose model id is `model_id`), admitted by `rebuilt`: the
/// same model built again from the sources.
pub fn mint(
    stored: &StoredModel,
    model_id: &str,
    rebuilt: &StoredModel,
) -> Result<NativeDesignCertificate> {
    let evidence = evidence_of(stored, model_id)?;
    hold_to_source_rebuild(stored, rebuilt)?;
    term::mint_term_certificate(&stored.model, &evidence, &admission_of(rebuilt)?)
        .map_err(|error| anyhow::anyhow!("native checked certificate refused: {error}"))
}

/// Re-check the certificate of `stored` from its rows alone; with `rebuilt`, the sources' rebuild
/// admits it as well.
pub fn check(
    certificate: &NativeDesignCertificate,
    stored: &StoredModel,
    model_id: &str,
    rebuilt: Option<&StoredModel>,
) -> Result<NativeCheckOutcome> {
    let evidence = evidence_of(stored, model_id)?;
    if let Some(rebuilt) = rebuilt {
        hold_to_source_rebuild(stored, rebuilt)?;
    }
    let admission = rebuilt.map(admission_of).transpose()?;
    term::check_term_certificate(certificate, &stored.model, &evidence, admission.as_ref())
        .map_err(|error| anyhow::anyhow!("native checked certificate refused: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_engine::model_store::{
        HOP_BOUNDS_FACT, LATENCY_BOUNDS_FACT, PLACEMENT_FRAME_CONSTRAINTS_FACT,
        RACK_UNIT_CONSTRAINTS_FACT,
    };

    fn load_stored(design: &std::path::Path) -> StoredModel {
        use fabric_engine::model_store::physical;
        use fabric_model::optical::ConstraintMode;
        let dir = tempfile::tempdir().unwrap();
        physical::build_archive(design, dir.path(), ConstraintMode::Strict, false).unwrap();
        let (_, db) = physical::open_archive(dir.path()).unwrap();
        physical::load_for_graph(&db).unwrap()
    }

    #[test]
    fn only_scoped_link_requests_add_a_certificate_disclosure() {
        use fabric_engine::model_store::LINK_REQUESTS_FACT;

        let design = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/designs/lane-shuffle-800g/design.v");
        let mut saved = load_stored(&design);
        let before = diagnostic_slices(&saved);
        assert!(!before.iter().any(|slice| slice == LINK_REQUESTS_FACT));
        let legacy = serde_json::json!({"encoding":"computwin.link-requests.v1","realizations":[]});
        saved.producer.insert(LINK_REQUESTS_FACT.into(), legacy);
        assert_eq!(diagnostic_slices(&saved), before);

        let root = i64::from(saved.model.root.0);
        saved
            .graph
            .set_term_fact(root, LINK_REQUESTS_FACT, "{}".into());
        let mut expected = before;
        expected.push(LINK_REQUESTS_FACT.into());
        expected.sort_unstable();
        assert_eq!(diagnostic_slices(&saved), expected);
    }

    #[test]
    fn term_bound_disclosures_follow_the_sealed_fact_names() {
        let design = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/designs/lane-shuffle-800g/design.v");
        let mut saved = load_stored(&design);
        // Isolate the per-term source of the disclosure from the global producer facts.
        saved.producer.clear();
        saved.model.root_facts.clear();
        saved.graph = Default::default();
        let root = i64::from(saved.model.root.0);
        for fact in [
            LATENCY_BOUNDS_FACT,
            HOP_BOUNDS_FACT,
            PLACEMENT_FRAME_CONSTRAINTS_FACT,
            RACK_UNIT_CONSTRAINTS_FACT,
        ] {
            assert!(!diagnostic_slices(&saved).iter().any(|slice| slice == fact));
            saved.graph.set_term_fact(root, fact, "{}".into());
            assert!(diagnostic_slices(&saved).iter().any(|slice| slice == fact));
        }
    }

    #[test]
    fn source_replay_rejects_a_changed_scoped_bound_after_resealing() {
        use fabric_engine::model_store::{physical, MODEL_FILE};
        use fabric_model::optical::ConstraintMode;

        let design = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/designs/lane-shuffle-800g/design.v");
        let dir = tempfile::tempdir().unwrap();
        let valid_dir = dir.path().join("valid");
        let rebuild_dir = dir.path().join("rebuilt");
        physical::build_archive(&design, &valid_dir, ConstraintMode::Strict, false).unwrap();
        physical::build_archive(&design, &rebuild_dir, ConstraintMode::Strict, false).unwrap();
        let (_, valid_db) = physical::open_archive(&valid_dir).unwrap();
        let original = physical::load_for_graph(&valid_db).unwrap();
        let (_, rebuild_db) = physical::open_archive(&rebuild_dir).unwrap();
        let rebuilt = physical::load_for_graph(&rebuild_db).unwrap();
        hold_to_source_rebuild(&original, &rebuilt).unwrap();
        let valid_file = valid_dir.join(MODEL_FILE);
        for (name, field) in [
            (LATENCY_BOUNDS_FACT, "/domains/0/max_ps"),
            (HOP_BOUNDS_FACT, "/0/max"),
        ] {
            let file = dir.path().join(format!("{name}.sqlite"));
            std::fs::copy(&valid_file, &file).unwrap();
            {
                let rw = rusqlite::Connection::open(&file).unwrap();
                let (term, json): (i64, String) = rw
                    .query_row(
                        "select term, result from definition_assessment where name=?1 limit 1",
                        [name],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .unwrap();
                let mut fact: serde_json::Value = serde_json::from_str(&json).unwrap();
                let limit = fact.pointer_mut(field).unwrap();
                *limit = serde_json::Value::from(limit.as_u64().unwrap() + 1);
                let updated =
                    String::from_utf8(fabric_model::canonical_json::to_vec(&fact).unwrap())
                        .unwrap();
                let rows = rw
                    .execute(
                        "update definition_assessment set result=?1 where term=?2 and name=?3",
                        rusqlite::params![updated, term, name],
                    )
                    .unwrap();
                assert_eq!(rows, 1);
            }
            let seal = physical::seal(&file).unwrap();
            let db = physical::open_sealed(&file, &seal).unwrap();
            let reopened = physical::load_for_graph(&db).unwrap();
            let err = hold_to_source_rebuild(&reopened, &rebuilt).unwrap_err();
            assert!(
                err.to_string()
                    .contains("graph tables differ from the rebuild"),
                "{err:#}"
            );
        }
    }
}
