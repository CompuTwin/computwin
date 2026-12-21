//! Strict byte bindings for offline generated authoring inputs.
//!
//! This module parses and checks declarations only. It has no process API and
//! never executes a generator.

use crate::root::ExactValue;
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};

pub const GENERATION_LOCK_FORMAT: &str = "computwin.offline-generation-lock.v1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GenerationLockRole {
    Generator,
    Input,
    Output,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenerationLockFile {
    pub path: String,
    pub sha256: String,
    pub role: GenerationLockRole,
}

impl GenerationLockFile {
    pub fn verify(&self, bytes: &[u8]) -> Result<()> {
        ensure!(
            format!("{:x}", Sha256::digest(bytes)) == self.sha256,
            "generation lock {:?} digest differs at {}",
            self.role,
            self.path
        );
        Ok(())
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LockedGenerator {
    path: String,
    sha256: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GenerationLockDocument {
    format: String,
    runtime_contract: String,
    generator: LockedGenerator,
    mapping_source: String,
    inputs: BTreeMap<String, String>,
    outputs: BTreeMap<String, String>,
    admission: String,
}

/// Parse the complete document and return its uniquely named byte claims.
pub fn parse_generation_lock(bytes: &[u8]) -> Result<Vec<GenerationLockFile>> {
    // ExactValue rejects duplicate keys recursively before typed map decoding.
    let _: ExactValue = serde_json::from_slice(bytes).context("invalid exact generation lock")?;
    let lock: GenerationLockDocument =
        serde_json::from_slice(bytes).context("invalid generation lock schema")?;
    fabric_model::format_id::admit_format("generation lock", &lock.format, GENERATION_LOCK_FORMAT)
        .map_err(anyhow::Error::msg)?;
    for (field, value) in [
        ("runtime_contract", lock.runtime_contract.as_str()),
        ("mapping_source", lock.mapping_source.as_str()),
        ("admission", lock.admission.as_str()),
    ] {
        ensure!(!value.trim().is_empty(), "generation lock {field} is empty");
    }
    ensure!(!lock.inputs.is_empty(), "generation lock inputs are empty");
    ensure!(
        !lock.outputs.is_empty(),
        "generation lock outputs are empty"
    );

    let mut files = Vec::with_capacity(1 + lock.inputs.len() + lock.outputs.len());
    files.push(GenerationLockFile {
        path: lock.generator.path,
        sha256: lock.generator.sha256,
        role: GenerationLockRole::Generator,
    });
    files.extend(
        lock.inputs
            .into_iter()
            .map(|(path, sha256)| GenerationLockFile {
                path,
                sha256,
                role: GenerationLockRole::Input,
            }),
    );
    files.extend(
        lock.outputs
            .into_iter()
            .map(|(path, sha256)| GenerationLockFile {
                path,
                sha256,
                role: GenerationLockRole::Output,
            }),
    );

    let mut paths = BTreeSet::new();
    for file in &files {
        validate_canonical_relative_path(&file.path, "generation lock file")?;
        validate_sha256(&file.sha256)?;
        ensure!(
            paths.insert(file.path.as_str()),
            "duplicate generation lock role path {}",
            file.path
        );
    }
    Ok(files)
}

pub fn validate_lock_declaration(path: &str, root: &str) -> Result<()> {
    validate_canonical_relative_path(path, "generation lock path")?;
    ensure!(!root.is_empty(), "generation lock root is empty");
    ensure!(
        !Path::new(root).is_absolute() && !root.contains(['\\', '\0']),
        "generation lock root must be relative"
    );
    ensure!(
        Path::new(root).components().all(|component| matches!(
            component,
            Component::CurDir | Component::ParentDir | Component::Normal(_)
        )),
        "generation lock root has unsupported components"
    );
    Ok(())
}

fn validate_canonical_relative_path(path: &str, field: &str) -> Result<()> {
    ensure!(!path.is_empty(), "{field} is empty");
    ensure!(
        !Path::new(path).is_absolute() && !path.contains(['\\', '\0']),
        "{field} must be relative"
    );
    ensure!(
        path.split('/')
            .all(|component| !component.is_empty() && component != "." && component != ".."),
        "{field} must be canonical"
    );
    ensure!(
        Path::new(path)
            .components()
            .all(|component| matches!(component, Component::Normal(_))),
        "{field} has unsupported components"
    );
    Ok(())
}

fn validate_sha256(value: &str) -> Result<()> {
    ensure!(
        value.len() == 64
            && value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "generation lock digest must be 64 lowercase hexadecimal characters"
    );
    Ok(())
}
