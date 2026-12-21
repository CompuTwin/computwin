//! Opt-in, source-free Lean replay for a named domain and failed physical cables.
mod checker;
mod graph;
mod search;
pub(crate) use graph::requested;

use anyhow::{bail, ensure, Context, Result};
use fabric_engine::model_store::{Seal, StoredModel};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::Path;

pub(crate) const CERTIFICATE_PATH: &str = "trust/survivability.json";
const FORMAT: &str = "computwin.survivable-reachability.v1";
const ASSUMPTIONS: &str = concat!(
    "Bidirectional physical cable lanes and stored switch crossbar forwarding. Routing is unrestricted. ",
    "Each failed cable placement removes every lane it carries; forwarding and all other cables remain available."
);

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Proof {
    binding: Value,
    witness: search::Witness,
}

fn binding(
    stored: &StoredModel,
    seal: &Seal,
    req: &graph::Requirement,
    facts: &graph::Facts,
) -> Result<Value> {
    let graph_digest = format!(
        "{}{}",
        fabric_trust::native_term_certificate::TERM_GRAPH_PREFIX,
        stored.graph.certificate_digest()
    );
    Ok(json!({
        "format": FORMAT,
        "requirement": req,
        "model_id": seal.model_id,
        "model_sha256": seal.sha256,
        "graph_digest": graph_digest,
        "projected_facts_sha256": format!("{:x}", Sha256::digest(serde_json::to_vec(facts)?)),
        "theorem": checker::THEOREM,
        "theorem_source_sha256": format!("{:x}", Sha256::digest(checker::LIBRARY.as_bytes())),
        "lean_version": checker::RELEASE,
        "lean_revision": checker::REVISION,
        "assumptions": ASSUMPTIONS
    }))
}

/// Issue evidence only after the caller reopened the sealed output.
pub(crate) fn certify(dir: &Path, reopened: &StoredModel, seal: &Seal) -> Result<()> {
    fabric_engine::term_graph::hold_to_derivation(reopened)?;
    let mut proofs = Vec::new();
    for req in graph::requirements(reopened)? {
        let facts = graph::project(reopened, &req)?;
        match search::find(&facts, req.budget)? {
            search::Candidate::Routes(witness) => {
                checker::verify(&facts, &req, &witness)?;
                eprintln!(
                    "Proved {} survives any {} physical cable failure(s) ({} terminals, Lean {}).",
                    req.domain,
                    req.budget,
                    req.members.len(),
                    checker::RELEASE
                );
                proofs.push(Proof {
                    binding: binding(reopened, seal, &req, &facts)?,
                    witness,
                });
            }
            search::Candidate::Cut {
                source,
                failed,
                side,
            } => {
                checker::verify_cut(&facts, &req, source, &failed, &side)?;
                let names: Vec<_> = failed.into_iter().map(|c| &facts.cables[c]).collect();
                bail!(
                    "verified disconnecting failure set for {}: {names:?} separates {} from {}",
                    req.domain,
                    facts.vertices[source],
                    facts.vertices[facts.members[0]]
                );
            }
        }
    }
    ensure!(
        !proofs.is_empty(),
        "unresolved required survivability proof"
    );
    std::fs::write(dir.join(CERTIFICATE_PATH), serde_json::to_vec(&proofs)?)?;
    Ok(())
}

pub(crate) fn inspect(dir: &Path, stored: &StoredModel, seal: &Seal) -> Result<Option<Value>> {
    let path = dir.join(CERTIFICATE_PATH);
    if !graph::requested(stored) {
        ensure!(
            !path.exists(),
            "stale survivability certificate: model has no such authored requirement"
        );
        return Ok(None);
    }
    let proofs: Vec<Proof> = serde_json::from_slice(
        &std::fs::read(path).context("missing required survivability proof")?,
    )?;
    fabric_engine::term_graph::hold_to_derivation(stored)?;
    let requirements = graph::requirements(stored)?;
    ensure!(
        !requirements.is_empty() && proofs.len() == requirements.len(),
        "missing or surplus required survivability proofs"
    );
    let mut output = Vec::new();
    for (proof, req) in proofs.iter().zip(requirements) {
        let facts = graph::project(stored, &req)?;
        ensure!(
            proof.binding == binding(stored, seal, &req, &facts)?,
            "stale survivability proof: requirement, sealed model, graph, projected facts, theorem or toolchain changed"
        );
        let axioms = checker::verify(&facts, &req, &proof.witness)?;
        output.push(json!({
            "status": "proved",
            "domain": req.domain,
            "terminals": req.members.len(),
            "members": req.members,
            "failure_budget": req.budget,
            "physical_cables": facts.cables.len(),
            "assumptions": ASSUMPTIONS,
            "theorem": checker::THEOREM,
            "axioms": axioms,
            "lean": checker::RELEASE,
            "model_id": seal.model_id,
            "graph_digest": proof.binding["graph_digest"],
            "projected_facts_sha256": proof.binding["projected_facts_sha256"],
            "requirement_id": req.clause["id"]
        }));
    }
    Ok(Some(json!(output)))
}
