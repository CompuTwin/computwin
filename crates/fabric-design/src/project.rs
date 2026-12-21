//! Declarative project inputs and source identities; no file discovery or reads.
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

/// Values that may be chosen before ordinary HDL elaboration.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum ParameterValue {
    Integer(i64),
    String(String),
}

/// One offline generation lock and the explicit root for its internal paths.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GenerationLockDeclaration {
    /// Lock file path relative to the design manifest.
    pub path: String,
    /// Root for paths inside the lock, relative to the design manifest.
    pub root: String,
}

/// The one manifest format. Any other value is rejected by [`check_manifest_format`].
pub const MANIFEST_FORMAT: &str = "computwin.design.v1";

/// Accept only [`MANIFEST_FORMAT`]; the message names the format, the version found and the
/// version accepted.
pub fn check_manifest_format(what: &str, found: &str) -> Result<(), String> {
    fabric_model::format_id::admit_format(what, found, MANIFEST_FORMAT)
}

/// Fixed physical-authoring build inputs, relative to the manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub format: String,
    pub top: String,
    pub sources: Vec<String>,
    #[serde(default)]
    pub include_dirs: Vec<String>,
    #[serde(default)]
    pub library_dirs: Vec<String>,
    #[serde(default)]
    pub defines: BTreeMap<String, String>,
    #[serde(default)]
    pub specifications: Vec<String>,
    #[serde(default)]
    pub constraints: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub generation_locks: Vec<GenerationLockDeclaration>,
    /// Vendor pin tables (CSV side inputs) a package specification's terminals are compared with
    /// (RT-ARCH-799 work 5). Absent for every design that supplies none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vendor_pin_tables: Vec<VendorPinTable>,
    #[serde(default)]
    pub parameters: BTreeMap<String, ParameterValue>,
    #[serde(default)]
    pub parameter_domains: BTreeMap<String, Vec<ParameterValue>>,
    #[serde(default)]
    pub objectives: Vec<String>,
    /// Explicit authored build budgets for full-scale designs. Absent fields
    /// keep the engine defaults; a budget only bounds work, never adds facts.
    #[serde(default, skip_serializing_if = "ResourceBudgets::is_default")]
    pub resource_budgets: ResourceBudgets,
}

/// A vendor pin table for one package specification: a CSV of `ball,function`, relative to the
/// manifest. The ball is the package terminal's id and its function is the die port it exports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VendorPinTable {
    pub specification: String,
    pub path: String,
}

/// Optional per-project replacements for the default elaboration, Tcl and
/// resolution resource limits. Every authored value must be positive.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceBudgets {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elaboration_seconds: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elaboration_output_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constraint_seconds: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constraint_commands: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constraint_memory_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constraint_output_bytes: Option<u64>,
    /// Bits one `-glob` or `-regexp` selector may enumerate inside a `current_block` body
    /// (default 1,000,000); over it the query fails and the author selects by name and index.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constraint_pattern_bits: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution_seconds: Option<u64>,
}

impl ResourceBudgets {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Reject zero budgets; a zero would silently disable the build.
    pub fn validate(&self) -> Result<(), String> {
        for (name, value) in [
            ("elaboration_seconds", self.elaboration_seconds),
            ("elaboration_output_bytes", self.elaboration_output_bytes),
            ("constraint_seconds", self.constraint_seconds),
            ("constraint_commands", self.constraint_commands),
            ("constraint_memory_bytes", self.constraint_memory_bytes),
            ("constraint_output_bytes", self.constraint_output_bytes),
            ("constraint_pattern_bits", self.constraint_pattern_bits),
            ("resolution_seconds", self.resolution_seconds),
        ] {
            if value == Some(0) {
                return Err(format!("resource budget {name} must be positive"));
            }
        }
        Ok(())
    }
}

/// A content identity for a file read by this build.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputDigest {
    pub path: PathBuf,
    pub sha256: String,
}
