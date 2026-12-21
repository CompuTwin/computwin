//! Portable captured bytes. Equality to a claimed input closure is not HDL replay.
use crate::{
    constraints::ConstraintScript,
    generation_lock::{parse_generation_lock, validate_lock_declaration},
    project::Manifest,
    root::StructuralRoot,
    specification::{ComponentSpecification, SpecificationRegistry},
};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapturedInput {
    /// Original canonical identity, used only as a label; never opened by this module.
    pub identity: String,
    pub bytes: Vec<u8>,
}

/// The captured-project format; any other token is rejected.
pub const CAPTURE_FORMAT: &str = "computwin.captured-project.v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapturedProject {
    pub format: String,
    pub manifest_identity: String,
    pub inputs: Vec<CapturedInput>,
}

/// Private construction and no serialization: only a relative captured-byte binding.
/// This is not evidence that the captured root arose from these HDL sources.
#[derive(Debug)]
pub struct CapturedSpecificationBinding {
    _checked: (),
}
impl CapturedSpecificationBinding {
    pub fn scope(&self) -> &'static str {
        "captured_specification_registry_relative_to_structural_root"
    }
}

impl CapturedProject {
    /// Check the exact claimed closure and declared file bindings, without filesystem access.
    /// Actual HDL dependency completeness still requires hermetic elaborator replay.
    pub fn scripts(
        &self,
        root: &StructuralRoot,
        manifest: &Manifest,
    ) -> Result<Vec<ConstraintScript>> {
        let declared = self.declared_bytes(root, manifest)?;
        manifest
            .constraints
            .iter()
            .map(|label| {
                Ok(ConstraintScript {
                    path: label.clone(),
                    source: String::from_utf8(declared[label.as_str()].to_vec())
                        .context("constraint source is not UTF-8")?,
                })
            })
            .collect()
    }

    /// Bind the complete claimed registry to exact captured declarations, without invoking
    /// the producer binder or granting source-language/refinement authority.
    pub fn bind_specifications(
        &self,
        root: &StructuralRoot,
        manifest: &Manifest,
        claimed: &BTreeMap<String, ComponentSpecification>,
    ) -> Result<CapturedSpecificationBinding> {
        let declared = self.declared_bytes(root, manifest)?;
        let mut registry = SpecificationRegistry::default();
        for label in &manifest.specifications {
            let bytes = declared[label.as_str()];
            // Reject duplicate JSON keys even inside generic maps before typed decoding.
            let _: crate::root::ExactValue = serde_json::from_slice(bytes)?;
            registry.merge(SpecificationRegistry::from_json(
                std::str::from_utf8(bytes).context("specification source is not UTF-8")?,
            )?)?;
        }
        ensure!(
            &registry.components == claimed,
            "specification registry differs from captured declarations"
        );
        Ok(CapturedSpecificationBinding { _checked: () })
    }

    fn declared_bytes<'a>(
        &'a self,
        root: &StructuralRoot,
        manifest: &'a Manifest,
    ) -> Result<BTreeMap<&'a str, &'a [u8]>> {
        manifest
            .resource_budgets
            .validate()
            .map_err(anyhow::Error::msg)?;
        root.validate_with_limits(crate::root::RootLimits::default())?;
        crate::project::check_manifest_format("captured manifest", &manifest.format)
            .map_err(anyhow::Error::msg)?;
        fabric_model::format_id::admit_format("capture", &self.format, CAPTURE_FORMAT)
            .map_err(anyhow::Error::msg)?;
        let total = self
            .inputs
            .iter()
            .try_fold(0usize, |n, input| n.checked_add(input.bytes.len()));
        ensure!(
            total.is_some_and(|n| n <= 256 * 1024 * 1024),
            "captured input byte limit exceeded"
        );
        let mut bytes = BTreeMap::new();
        for input in &self.inputs {
            ensure!(
                normalize(&input.identity)? == input.identity,
                "noncanonical captured identity"
            );
            ensure!(
                bytes
                    .insert(input.identity.as_str(), input.bytes.as_slice())
                    .is_none(),
                "duplicate captured identity"
            );
        }
        let mut expected = BTreeMap::new();
        for input in &root.design.evidence.inputs {
            let identity = input
                .path
                .to_str()
                .context("non-UTF-8 captured input identity")?;
            ensure!(
                expected.insert(identity, &input.sha256).is_none(),
                "duplicate root input identity"
            );
        }
        ensure!(
            bytes.keys().eq(expected.keys()),
            "captured input closure differs from root claim"
        );
        for (identity, content) in &bytes {
            ensure!(
                format!("{:x}", Sha256::digest(content)) == *expected[identity],
                "captured input digest differs at {identity}"
            );
        }
        let manifest_bytes = bytes
            .get(self.manifest_identity.as_str())
            .context("missing captured manifest")?;
        let _: crate::root::ExactValue = serde_json::from_slice(manifest_bytes)?;
        let captured_manifest: Manifest = serde_json::from_slice(manifest_bytes)?;
        ensure!(
            &captured_manifest == manifest,
            "manifest differs from captured bytes"
        );
        ensure!(
            manifest.top == root.design.top,
            "manifest top differs from structural root"
        );
        let parent = self
            .manifest_identity
            .rsplit_once('/')
            .context("manifest identity has no parent")?
            .0;
        validate_generation_locks(parent, manifest, &bytes)?;
        let mut labels = BTreeSet::new();
        let mut declared = BTreeMap::new();
        for label in manifest
            .sources
            .iter()
            .chain(&manifest.specifications)
            .chain(&manifest.constraints)
        {
            ensure!(!label.starts_with('/'), "declared input must be relative");
            ensure!(labels.insert(label), "duplicate declared input label");
            let identity = normalize(&format!("{parent}/{label}"))?;
            let content = bytes
                .get(identity.as_str())
                .context("declared input missing or requires unsupported filesystem alias")?;
            declared.insert(label.as_str(), *content);
        }
        Ok(declared)
    }
}

fn validate_generation_locks(
    manifest_parent: &str,
    manifest: &Manifest,
    bytes: &BTreeMap<&str, &[u8]>,
) -> Result<()> {
    let mut locks = BTreeSet::new();
    for declaration in &manifest.generation_locks {
        validate_lock_declaration(&declaration.path, &declaration.root)?;
        let root = normalize(&format!("{manifest_parent}/{}", declaration.root))?;
        let lock = normalize(&format!("{manifest_parent}/{}", declaration.path))?;
        ensure!(
            within(&root, &lock),
            "generation lock is outside its declared root"
        );
        ensure!(
            locks.insert(lock.clone()),
            "duplicate generation lock declaration"
        );
        let lock_bytes = bytes
            .get(lock.as_str())
            .context("captured generation lock is missing")?;
        for file in parse_generation_lock(lock_bytes)? {
            let identity = normalize(&format!("{root}/{}", file.path))?;
            ensure!(
                within(&root, &identity),
                "generation lock reference escapes its declared root: {}",
                file.path
            );
            ensure!(
                identity != lock,
                "generation lock cannot name itself as a referenced file"
            );
            let content = bytes
                .get(identity.as_str())
                .context("captured generation lock reference is missing")?;
            file.verify(content)?;
        }
    }
    Ok(())
}

fn within(root: &str, identity: &str) -> bool {
    root == "/"
        || identity == root
        || identity
            .strip_prefix(root)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

// Captured native paths use POSIX canonical identities. Resolve relative labels
// lexically; never consult the old filesystem or guess a symlink's destination.
fn normalize(path: &str) -> Result<String> {
    ensure!(
        path.starts_with('/') && !path.contains('\0'),
        "unsupported captured path identity"
    );
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                ensure!(parts.pop().is_some(), "captured path escapes root");
            }
            _ => parts.push(part),
        }
    }
    Ok(format!("/{}", parts.join("/")))
}
