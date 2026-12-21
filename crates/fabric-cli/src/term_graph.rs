//! The sealed normalized system model and compatibility checks for older archives.
//!
//! An older seal can bind an additional graph digest. Readers authenticate that graph
//! when present and can replay its lowering from source. New builds publish the SQLite
//! model and its trust records. Queries derive the requested views from that model.
use anyhow::{Context, Result};
use fabric_engine::model_store::{Seal, StoredModel};
use fabric_graph::FabricGraph;
use std::path::Path;

#[cfg(test)]
std::thread_local! {
    static COMPANION_OPEN_ATTEMPTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Count actual attempts to read a declared companion, including a trace
/// that admits its columns without opening a FabricGraph.
#[cfg(test)]
pub(crate) fn companion_open_attempts_on_this_thread() -> usize {
    COMPANION_OPEN_ATTEMPTS.get()
}

/// The model file and its seal, relative to the build directory.
pub(crate) use fabric_engine::model_store::{MODEL_FILE, SEAL_FILE};

/// Seal bytes for a new publication consisting of the SQLite pair alone.
pub(crate) fn detached_publication_seal(seal: &Seal, original: Vec<u8>) -> Result<Vec<u8>> {
    if seal.graph.is_none() {
        return Ok(original);
    }
    let mut detached = seal.clone();
    detached.graph = None;
    detached.to_json()
}

pub(crate) fn verify_model_pair_with<T>(
    dir: &Path,
    reader: &str,
    verify: impl FnOnce(&Path, &Seal) -> Result<T>,
) -> Result<(Seal, T)> {
    let model = dir.join(MODEL_FILE);
    anyhow::ensure!(
        model.is_file(),
        "{reader} input has no sealed term model (model.sqlite)"
    );
    let seal = Seal::from_json(&std::fs::read(dir.join(SEAL_FILE)).with_context(|| {
        format!("{reader} input has no model integrity seal (trust/model.sqlite.json)")
    })?)?;
    let store = verify(&model, &seal)?;
    Ok((seal, store))
}

/// A directory that holds a sealed term model, or an incomplete build
/// directory whose seal or authority marker selects term admission.
pub(crate) fn is_sealed_term_model(dir: &Path) -> bool {
    dir.join(MODEL_FILE).is_file()
        || dir.join(SEAL_FILE).is_file()
        || crate::cmd::declared_system_model_format(dir)
            .ok()
            .flatten()
            .is_some_and(|fmt| fmt.is_normalized_sqlite())
}

/// Locate the directory containing a sealed model given the directory or its SQLite file.
pub(crate) fn sealed_term_model_dir(input: &Path) -> Option<&Path> {
    let dir = explicit_term_model_dir(input).unwrap_or(input);
    is_sealed_term_model(dir).then_some(dir)
}

/// The sidecar directory of an explicit SQLite input, even if the pair is missing.
pub(crate) fn explicit_term_model_dir(input: &Path) -> Option<&Path> {
    (!input.is_dir() && input.file_name().is_some_and(|name| name == MODEL_FILE)).then(|| {
        input
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
    })
}

/// The file names that make a graph directory: the graph format files and the receipt.
fn graph_entries_present(dir: &Path) -> Vec<&'static str> {
    fabric_graph::GRAPH_FORMAT_FILES
        .iter()
        .copied()
        .chain(["lower.receipt.json"])
        .filter(|name| dir.join(name).exists())
        .collect()
}

/// `validate <dir>` on the graph of a term model: the seal records the contract hash of the graph
/// written at build, and the graph files must still have it. A seal that records none means the
/// build wrote no graph, and none may be there.
pub(crate) fn verify_graph(dir: &Path, seal: &Seal) -> Result<()> {
    verify_graph_opened(dir, seal).map(drop)
}

/// [`verify_graph`], giving the graph it opened and held to the seal (`None` when the seal records
/// none), so a reader of the graph (`view`) opens it once.
pub(crate) fn verify_graph_opened(dir: &Path, seal: &Seal) -> Result<Option<FabricGraph>> {
    verify_companion_with(dir, seal, |dir| FabricGraph::open(dir))
}

pub(crate) fn verify_trace_columns(
    dir: &Path,
    seal: &Seal,
) -> Result<Option<fabric_graph::GraphColumns>> {
    verify_companion_with(dir, seal, fabric_graph::GraphColumns::admit_trace_artifact)
}

fn verify_companion_with<G: AsRef<fabric_graph::GraphColumns>>(
    dir: &Path,
    seal: &Seal,
    admit: impl FnOnce(&Path) -> fabric_graph::Result<G>,
) -> Result<Option<G>> {
    let present = graph_entries_present(dir);
    let Some(recorded) = &seal.graph else {
        anyhow::ensure!(
            present.is_empty(),
            "a graph is beside a model whose seal records none: {} (the build wrote no graph for \
             this model)",
            present.join(", ")
        );
        return Ok(None);
    };
    anyhow::ensure!(
        dir.join("meta.json").is_file(),
        "the graph of this model is missing: the seal records graph hash {recorded} and \
         {}/meta.json is not there",
        dir.display()
    );
    #[cfg(test)]
    COMPANION_OPEN_ATTEMPTS.set(COMPANION_OPEN_ATTEMPTS.get() + 1);
    let graph = admit(dir).with_context(|| {
        format!(
            "the graph files of this model changed: the graph in {} cannot be read",
            dir.display()
        )
    })?;
    let columns = graph.as_ref();
    columns
        .verify_retained_files_unchanged()
        .context("the graph files of this model changed while they were read")?;
    let digest = fabric_trust::graph_artifact_snapshot_digest(dir, columns.artifact_snapshot())
        .context("the graph digest of this model cannot be computed")?;
    anyhow::ensure!(
        &digest == recorded,
        "the graph files of this model changed: the graph hash is {digest}, the seal records \
         {recorded}"
    );
    let receipt: serde_json::Value = serde_json::from_slice(
        &std::fs::read(dir.join("lower.receipt.json"))
            .context("the graph of this model has no lowering receipt (lower.receipt.json)")?,
    )
    .context("lower.receipt.json is malformed")?;
    let last = receipt["links"]
        .as_array()
        .and_then(|links| links.last())
        .and_then(|link| link["out_hash"].as_str());
    anyhow::ensure!(
        last == Some(recorded.as_str()),
        "the lowering receipt of this model changed: its last link is {}, the seal records \
         {recorded}",
        last.unwrap_or("missing")
    );
    Ok(Some(graph))
}

/// Diagnostic inventory of the sealed model. Its hierarchy scales with shared definitions.
pub(crate) fn inspect_document(stored: &StoredModel, seal: &Seal) -> Result<serde_json::Value> {
    let inventory = fabric_engine::model_inventory::inventory(&stored.model);
    let counts: serde_json::Map<String, serde_json::Value> = fabric_model::normalized::Table::ALL
        .iter()
        .map(|table| {
            (
                table.name().to_owned(),
                inventory.counts[table].map_or(serde_json::Value::Null, |n| serde_json::json!(n)),
            )
        })
        .collect();
    let not_counted: serde_json::Map<String, serde_json::Value> = inventory
        .reasons
        .iter()
        .map(|(table, reason)| (table.name().to_owned(), serde_json::json!(reason)))
        .collect();
    let mut producer_facts = serde_json::Map::new();
    let mut producer_facts_unavailable = serde_json::Map::new();
    for key in fabric_engine::term_graph::producer_fact_keys(stored) {
        if key == "hierarchy_context" {
            continue;
        }
        match fabric_engine::term_graph::producer_fact(stored, &key) {
            Ok(Some(fact)) => {
                producer_facts.insert(key, fact);
            }
            Ok(None) => {}
            Err(error) => {
                producer_facts_unavailable.insert(key, serde_json::json!(format!("{error:#}")));
            }
        }
    }
    let (terms, hierarchy) = fabric_engine::term_graph::hierarchy_inspection(stored)?;
    match hierarchy {
        Ok(()) => {
            producer_facts.insert(
                "hierarchy_context".into(),
                serde_json::json!({"$ref": "#/terms"}),
            );
        }
        Err(error) => {
            producer_facts_unavailable
                .insert("hierarchy_context".into(), format!("{error:#}").into());
        }
    }
    for &key in fabric_trust::NATIVE_PRODUCER_FACT_KEYS {
        if !producer_facts.contains_key(key) {
            let reason = fabric_engine::term_graph::unstored_fact_reason(key)
                .unwrap_or("This seal has no retained projection for this producer fact.");
            producer_facts_unavailable
                .entry(key.to_owned())
                .or_insert_with(|| reason.into());
        }
    }
    Ok(serde_json::json!({
        "format": "computwin.model.v1",
        "model_id": seal.model_id,
        "tool_version": stored.tool_version,
        "evidence_level": "diagnostic_only",
        "instances": stored.instances,
        "graph": seal.graph,
        "terms": terms,
        "inventory": counts,
        "inventory_not_counted": not_counted,
        "checks": stored.checks,
        "optical_budgets": stored.optical_budgets()?,
        "producer_facts": producer_facts,
        "producer_facts_unavailable": producer_facts_unavailable,
        "sources": stored.sources.iter().map(|source| serde_json::json!({
            "path": source.path,
            "sha256": source.sha256,
            "kind": source.kind,
        })).collect::<Vec<_>>(),
    }))
}

pub(crate) fn write_inspect(
    stored: &StoredModel,
    seal: &Seal,
    proofs: Option<serde_json::Value>,
    out: &mut impl std::io::Write,
) -> Result<()> {
    let mut document = inspect_document(stored, seal)?;
    if let Some(proofs) = proofs {
        document["survivability_proofs"] = proofs;
    }
    serde_json::to_writer_pretty(&mut *out, &document)?;
    out.write_all(b"\n")?;
    Ok(())
}

/// Read the verified normalized model declared by the seal.
pub(crate) fn load_model_pair(dir: &Path, reader: &str) -> Result<(Seal, StoredModel)> {
    verify_model_pair_with(dir, reader, fabric_engine::model_store::read_sealed)
}

pub(crate) fn load_for_inspect(dir: &Path) -> Result<(StoredModel, Seal)> {
    let (seal, stored) = load_model_pair(dir, "inspect")?;
    Ok((stored, seal))
}
