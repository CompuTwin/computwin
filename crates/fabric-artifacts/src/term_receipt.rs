//! The receipt of an artifact set made from a sealed term model (RT-ARCH-1030).
//!
//! The flat receipt carries the links of the trust chain over the flat materialized view. A term
//! model has no flat view, so the chain is over the sealed model: link 1 is the seal check (the
//! file digest in, the model id out), link 2 is the materialization contract that the term checks
//! once per cable type and part ([`fabric_trust::check_source_cable_pair`]) keep under the flat
//! obligation's own name, chained on the model id. The fields of the document are the flat
//! receipt's: one format.
use anyhow::{Context, Result};
use sha2::{Digest, Sha256};

/// The obligation and validator of the seal check.
pub const MODEL_SEALED_OBLIGATION: &str = "model.sealed";
pub const MODEL_SEAL_VALIDATOR: &str = "computwin.model-seal.v1";
/// The flat obligation of the materialization contract, kept for the term checks.
const MATERIALIZE_OBLIGATION: &str = "materialize.fabricdef_to_materialized_view";
/// The obligation and validator of the projection that writes one artifact.
const PROJECTION_OBLIGATION: &str = "artifacts.projection";
const PROJECTION_VALIDATOR: &str = "computwin.term-artifacts.v1";
/// The domain of the hash that stands for the term contract checks passing on a model.
const CONTRACTS_DOMAIN: &[u8] = b"computwin.term-contracts.v1";

/// What the sealed model gives a receipt: its file digest and its id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TermUpstream {
    /// `sha256:<hex>` of `model.sqlite`, from the seal.
    pub model_sha256: String,
    /// The model id, from the verified store.
    pub model_id: String,
}

fn link(obligation: &str, validator: &str, in_hash: &str, out_hash: &str) -> serde_json::Value {
    serde_json::json!({
        "obligation": obligation,
        "validator": validator,
        "in_hash": in_hash,
        "out_hash": out_hash,
    })
}

fn sha256_text(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

impl TermUpstream {
    /// The hash of the contract checks passing on this model: the checks are a function of the
    /// sealed model and this tool, so the model id and the tool version name them.
    fn contracts_hash(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(CONTRACTS_DOMAIN);
        hasher.update([0]);
        hasher.update(fabric_trust::TRUST_TOOL_VERSION.as_bytes());
        hasher.update([0]);
        hasher.update(self.model_id.as_bytes());
        format!("sha256:{:x}", hasher.finalize())
    }

    fn links(&self) -> Vec<serde_json::Value> {
        vec![
            link(
                MODEL_SEALED_OBLIGATION,
                MODEL_SEAL_VALIDATOR,
                &self.model_sha256,
                &self.model_id,
            ),
            link(
                MATERIALIZE_OBLIGATION,
                fabric_trust::TRUST_TOOL_VERSION,
                &self.model_id,
                &self.contracts_hash(),
            ),
        ]
    }

    fn document(&self, links: Vec<serde_json::Value>) -> serde_json::Value {
        serde_json::json!({
            "semantics_version": fabric_trust::TRUST_SEMANTICS_VERSION,
            "schema_version": 1,
            "tool_version": fabric_trust::TRUST_TOOL_VERSION,
            "links": links,
        })
    }

    /// `sha256:<hex>` digest of the upstream receipt a set manifest binds, the term form of
    /// `upstream_receipt_digest`.
    pub fn digest(&self) -> Result<String> {
        // serde_json objects are key-sorted, so the bytes are canonical.
        Ok(sha256_text(&serde_json::to_vec(
            &self.document(self.links()),
        )?))
    }

    /// The bytes of `validated_materialized_bom.receipt.json` for the artifact of `size_bytes`
    /// bytes whose digest is `artifact_digest` (`sha256:<hex>`).
    pub fn bom_receipt(&self, artifact_digest: &str, size_bytes: u64) -> Result<Vec<u8>> {
        let mut links = self.links();
        links.push(link(
            PROJECTION_OBLIGATION,
            PROJECTION_VALIDATOR,
            &self.contracts_hash(),
            artifact_digest,
        ));
        let mut json = self.document(links);
        let fields = json.as_object_mut().context("a receipt is an object")?;
        fields.insert(
            "receipt_format".to_owned(),
            crate::MATERIALIZED_BOM_RECEIPT_FORMAT.into(),
        );
        fields.insert(
            "artifact".to_owned(),
            "validated_materialized_bom.csv".into(),
        );
        fields.insert("artifact_media_type".to_owned(), "text/csv".into());
        fields.insert("artifact_digest".to_owned(), artifact_digest.into());
        fields.insert("artifact_size_bytes".to_owned(), size_bytes.into());
        serde_json::to_vec_pretty(&json).context("serialize the validated BOM receipt")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn upstream() -> TermUpstream {
        TermUpstream {
            model_sha256: "sha256:aa".to_owned(),
            model_id: "sha256:bb".to_owned(),
        }
    }

    #[test]
    fn the_receipt_chains_the_seal_the_contracts_and_the_artifact() {
        let digest = sha256_text(b"category\n");
        let bytes = upstream().bom_receipt(&digest, 9).unwrap();
        let receipt: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            receipt["receipt_format"],
            crate::MATERIALIZED_BOM_RECEIPT_FORMAT
        );
        assert_eq!(receipt["artifact_digest"], digest);
        assert_eq!(receipt["artifact_size_bytes"], 9);
        let links = receipt["links"].as_array().unwrap();
        let names: Vec<&str> = links
            .iter()
            .map(|link| link["obligation"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "model.sealed",
                "materialize.fabricdef_to_materialized_view",
                "artifacts.projection"
            ]
        );
        for pair in links.windows(2) {
            assert_eq!(pair[0]["out_hash"], pair[1]["in_hash"], "the links chain");
        }
        assert_eq!(links[0]["in_hash"], "sha256:aa");
        assert_eq!(links[2]["out_hash"], receipt["artifact_digest"]);
    }

    #[test]
    fn the_upstream_digest_names_the_model_and_nothing_else() {
        let a = upstream().digest().unwrap();
        assert_eq!(a, upstream().digest().unwrap());
        let other = TermUpstream {
            model_id: "sha256:cc".to_owned(),
            ..upstream()
        };
        assert_ne!(a, other.digest().unwrap());
    }
}
