//! Cut-sheet column mapping: CSV header names to canonical field names.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::tier_error::TierError;

/// The canonical internal field names that the engine recognizes.
///
/// Users map their CSV column names to these canonical names via [`FieldMapping`].
pub const CANONICAL_FIELDS: &[(&str, &str)] = &[
    ("cable_id", "Unique cable identifier (required)"),
    ("a_device", "A-side device name (required)"),
    ("a_port", "A-side port name (required)"),
    (
        "a_type",
        "A-side port type: interface, front_port, rear_port",
    ),
    ("b_device", "B-side device name (required)"),
    ("b_port", "B-side port name (required)"),
    (
        "b_type",
        "B-side port type: interface, front_port, rear_port",
    ),
    (
        "connector_a",
        "Connector of the A end of the cable, e.g. Mpo12, LcDuplex",
    ),
    (
        "connector_b",
        "Connector of the B end of the cable, e.g. Mpo12, LcDuplex",
    ),
    ("strands", "Authoritative physical strand/fiber count"),
    ("length_m", "Cable length in meters"),
    ("cable_type", "Cable media type, e.g. patch, trunk"),
    ("bundle", "Bundle or pathway name"),
    ("status", "Cable status: active, planned, decommissioned"),
    ("medium", "Physical medium of the row: fiber or copper"),
];
/// Maps CSV column names to the engine's canonical internal field names.
///
/// This allows importing cut-sheets from any source (NetBox, Device42, custom Excel exports)
/// regardless of their column naming conventions.
///
/// # Example JSON
/// ```json
/// {"field_map": {
///   "origin_switch": "a_device",
///   "origin_port": "a_port",
///   "destination_switch": "b_device",
///   "destination_port": "b_port",
///   "circuit_id": "cable_id",
///   "media": "connector_a",
///   "distance_meters": "length_m"
/// }}
/// ```
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FieldMapping {
    /// Maps CSV column name (key) → canonical internal field name (value).
    /// Keys are matched case-insensitively with hyphens/spaces normalized to underscores.
    #[serde(default)]
    pub field_map: HashMap<String, String>,
}
impl FieldMapping {
    /// Create a new empty field mapping.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a single mapping: csv_column → canonical_field.
    pub fn add(&mut self, csv_column: impl Into<String>, canonical_field: impl Into<String>) {
        self.field_map
            .insert(csv_column.into(), canonical_field.into());
    }

    /// Load a field mapping from a JSON file.
    ///
    /// Expected format:
    /// ```json
    /// {"field_map": {"csv_column_name": "canonical_field"}}
    /// ```
    pub fn from_json_file(path: &std::path::Path) -> Result<Self, TierError> {
        let contents = std::fs::read_to_string(path).map_err(|e| {
            TierError::CutSheet(format!("failed to read field mapping file: {}", e))
        })?;
        Self::from_json(&contents)
    }

    /// Load a field mapping from a JSON string.
    pub fn from_json(json: &str) -> Result<Self, TierError> {
        serde_json::from_str(json)
            .map_err(|e| TierError::CutSheet(format!("invalid field mapping JSON: {}", e)))
    }

    /// Build from an iterator of "csv_col=canonical_field" pairs (for CLI --map flags).
    pub fn from_pairs(pairs: impl IntoIterator<Item = impl AsRef<str>>) -> Result<Self, TierError> {
        let mut mapping = Self::new();
        for pair in pairs {
            let s = pair.as_ref();
            let (k, v) = s.split_once('=').ok_or_else(|| {
                TierError::CutSheet(format!(
                    "invalid field mapping '{}': expected 'csv_column=canonical_field'",
                    s
                ))
            })?;
            let canonical = v.trim();
            // Validate the canonical field name
            if !CANONICAL_FIELDS.iter().any(|(name, _)| *name == canonical) {
                return Err(TierError::CutSheet(format!(
                    "unknown canonical field '{}' in mapping '{}'. Valid fields: {}",
                    canonical,
                    s,
                    CANONICAL_FIELDS
                        .iter()
                        .map(|(n, _)| *n)
                        .collect::<Vec<_>>()
                        .join(", ")
                )));
            }
            mapping.add(k.trim().to_string(), canonical.to_string());
        }
        Ok(mapping)
    }

    /// Resolve a raw CSV header to a canonical field name.
    /// Returns the user-mapped canonical name if found, otherwise falls back to built-in normalization.
    pub fn resolve(&self, raw_header: &str) -> &'static str {
        // Normalize the incoming header for lookup
        let normalized = raw_header.trim().to_lowercase().replace(['-', ' '], "_");

        // Check user mapping first (case-insensitive, normalized)
        if let Some(canonical) = self.field_map.get(&normalized) {
            return leak_canonical(canonical);
        }
        // Also check with the original trimmed header (preserving case) for exact matches
        let trimmed = raw_header.trim();
        if let Some(canonical) = self.field_map.get(trimmed) {
            return leak_canonical(canonical);
        }

        // Fall back to built-in normalization
        builtin_normalize(&normalized)
    }
}
/// Built-in normalization of a pre-lowercased, underscore-normalized header string.
pub fn builtin_normalize(normalized: &str) -> &'static str {
    match normalized {
        "cable_id" | "cableid" | "cable" | "id" | "cable_name" => "cable_id",
        "from_device" | "a_device" | "a_side_device" | "side_a_device" | "device_a"
        | "source_device" | "src_device" => "a_device",
        "from_port" | "a_port" | "a_side_port" | "side_a_port" | "port_a" | "source_port"
        | "src_port" | "a_interface" => "a_port",
        "a_type" | "a_side_type" | "side_a_type" | "a_port_type" | "source_type" => "a_type",
        "to_device" | "b_device" | "b_side_device" | "side_b_device" | "device_b"
        | "dest_device" | "dst_device" | "destination_device" => "b_device",
        "to_port" | "b_port" | "b_side_port" | "side_b_port" | "port_b" | "dest_port"
        | "dst_port" | "b_interface" | "destination_port" => "b_port",
        "b_type" | "b_side_type" | "side_b_type" | "b_port_type" | "dest_type" => "b_type",
        "connector_a" | "a_connector" | "a_side_connector" | "side_a_connector"
        | "connector_type_a" | "a_connector_type" | "source_connector" | "src_connector" => {
            "connector_a"
        }
        "connector_b"
        | "b_connector"
        | "b_side_connector"
        | "side_b_connector"
        | "connector_type_b"
        | "b_connector_type"
        | "dest_connector"
        | "dst_connector"
        | "destination_connector" => "connector_b",
        // The retired single column (RT-ARCH-974): resolved only so that a sheet carrying it is
        // refused by name, never read.
        "connector_type" | "media_type" | "cable_connector" => "connector_type",
        "strands" | "strand_count" | "fibers" | "fiber_count" => "strands",
        "length" | "length_m" | "cable_length" | "length_meters" => "length_m",
        "cable_type" | "media" | "fiber_type" => "cable_type",
        "bundle" | "bundle_name" | "pathway" | "conduit" => "bundle",
        "status" | "cable_status" => "status",
        "medium" | "cable_medium" => "medium",
        _ => "unknown",
    }
}
/// Convert a canonical field name string to a &'static str.
/// Uses a fixed table to avoid leaking memory.
fn leak_canonical(canonical: &str) -> &'static str {
    match canonical {
        "cable_id" => "cable_id",
        "a_device" => "a_device",
        "a_port" => "a_port",
        "a_type" => "a_type",
        "b_device" => "b_device",
        "b_port" => "b_port",
        "b_type" => "b_type",
        "connector_a" => "connector_a",
        "connector_b" => "connector_b",
        "connector_type" => "connector_type",
        "strands" => "strands",
        "length_m" => "length_m",
        "cable_type" => "cable_type",
        "bundle" => "bundle",
        "status" => "status",
        "medium" => "medium",
        _ => "unknown",
    }
}
