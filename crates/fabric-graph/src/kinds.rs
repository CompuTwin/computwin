//! GraphIR kind registry: `identity/kinds.json` (RT-ARCH-779).
//!
//! Vertex kind bytes (`vertices/kinds.bin`) and hierarchy kind bytes
//! (`identity/hierarchy.bin` byte 12) are indexes into a per-graph table of
//! kind names with capability flags. Each table lists exactly the kinds the
//! graph uses, in first-use order of the rows that reference them, so the
//! file is a pure function of the graph. Reader rules consult the flags, not
//! the in-memory enum discriminants, which are never persisted. A name outside
//! the built-in vocabulary is a custom kind: it resolves to `NodeType::Other`
//! or `HierarchyKind::Other` and carries the flags it declares.

use std::collections::HashMap;
use std::io::Read;

use serde::{Deserialize, Serialize};

use crate::error::{GraphError, Result};
use crate::identity::{HierarchyKind, HierarchyKindFlags};
use crate::types::{NodeType, VertexKindFlags};
use crate::GraphArtifactSnapshot;

/// Schema tag of `identity/kinds.json`.
pub const KIND_REGISTRY_SCHEMA: &str = "computwin.graphir.kinds.v1";
/// Graph-relative path of the kind registry.
pub const KIND_REGISTRY_FILE: &str = "identity/kinds.json";
/// Kind bytes are `u8`, so each axis lists at most 256 kinds.
pub const MAX_KINDS_PER_AXIS: usize = 256;
const MAX_KIND_NAME_BYTES: usize = 64;

/// Vertex flag vocabulary, sorted.
const VERTEX_FLAGS: [&str; 2] = ["endpoint", "forwarding_hub"];
/// Hierarchy flag vocabulary, sorted.
const HIERARCHY_FLAGS: [&str; 2] = ["forwarding_owner", "owns_ports"];

/// One axis of the registry: vertex kinds or hierarchy kinds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum KindAxis {
    Vertex,
    Hierarchy,
}

impl KindAxis {
    fn label(self) -> &'static str {
        match self {
            Self::Vertex => "vertex",
            Self::Hierarchy => "hierarchy",
        }
    }

    fn vocabulary(self) -> &'static [&'static str; 2] {
        match self {
            Self::Vertex => &VERTEX_FLAGS,
            Self::Hierarchy => &HIERARCHY_FLAGS,
        }
    }

    /// Canonical flag bits of a built-in name, `None` for any other name.
    fn builtin_bits(self, name: &str) -> Option<u8> {
        match self {
            Self::Vertex => NodeType::from_name(name).map(|kind| vertex_bits(kind.capabilities())),
            Self::Hierarchy => {
                HierarchyKind::from_name(name).map(|kind| hierarchy_bits(kind.capabilities()))
            }
        }
    }
}

/// Flag bit `i` is `axis.vocabulary()[i]`.
pub(crate) fn vertex_bits(flags: VertexKindFlags) -> u8 {
    u8::from(flags.endpoint) | u8::from(flags.forwarding_hub) << 1
}

pub(crate) fn vertex_flags(bits: u8) -> VertexKindFlags {
    VertexKindFlags {
        endpoint: bits & 1 != 0,
        forwarding_hub: bits & 2 != 0,
    }
}

pub(crate) fn hierarchy_bits(flags: HierarchyKindFlags) -> u8 {
    u8::from(flags.forwarding_owner) | u8::from(flags.owns_ports) << 1
}

pub(crate) fn hierarchy_flags(bits: u8) -> HierarchyKindFlags {
    HierarchyKindFlags {
        forwarding_owner: bits & 1 != 0,
        owns_ports: bits & 2 != 0,
    }
}

fn flag_names(axis: KindAxis, bits: u8) -> Vec<String> {
    axis.vocabulary()
        .iter()
        .enumerate()
        .filter(|(bit, _)| bits & (1 << bit) != 0)
        .map(|(_, name)| (*name).to_string())
        .collect()
}

fn valid_name(name: &str) -> bool {
    (1..=MAX_KIND_NAME_BYTES).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

/// Check one (name, flag bits) definition against the axis rules shared by
/// the writer and the reader.
pub(crate) fn check_definition(
    axis: KindAxis,
    name: &str,
    bits: u8,
) -> std::result::Result<(), String> {
    if !valid_name(name) {
        return Err(format!(
            "{} kind name '{name}' is not 1-{MAX_KIND_NAME_BYTES} bytes of [a-z0-9_]",
            axis.label()
        ));
    }
    match axis.builtin_bits(name) {
        Some(canonical) if canonical != bits => Err(format!(
            "built-in {} kind {name} must carry flags [{}], not [{}]",
            axis.label(),
            flag_names(axis, canonical).join(", "),
            flag_names(axis, bits).join(", ")
        )),
        // A custom name declares its own capabilities (RT-ARCH-779).
        Some(_) | None => Ok(()),
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct KindEntryFile {
    name: String,
    flags: Vec<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct KindRegistryFile {
    schema: String,
    vertex_kinds: Vec<KindEntryFile>,
    hierarchy_kinds: Vec<KindEntryFile>,
}

/// One registry entry: a kind name and its flag bits.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct KindEntry {
    pub(crate) name: String,
    pub(crate) bits: u8,
}

/// Builder-side first-use interner for one axis.
#[derive(Debug)]
pub(crate) struct KindInterner {
    axis: KindAxis,
    entries: Vec<KindEntry>,
    index: HashMap<String, u8>,
}

impl KindInterner {
    pub(crate) fn new(axis: KindAxis) -> Self {
        Self {
            axis,
            entries: Vec::new(),
            index: HashMap::new(),
        }
    }

    /// Check that `intern(name, bits)` would succeed, without changing the
    /// table, so callers can reject a row before any partial write.
    pub(crate) fn check(&self, name: &str, bits: u8) -> std::result::Result<(), String> {
        if let Some(&index) = self.index.get(name) {
            let existing = self.entries[index as usize].bits;
            if existing != bits {
                return Err(format!(
                    "{} kind {name} is defined with flags [{}] and [{}]",
                    self.axis.label(),
                    flag_names(self.axis, existing).join(", "),
                    flag_names(self.axis, bits).join(", ")
                ));
            }
            return Ok(());
        }
        check_definition(self.axis, name, bits)?;
        if self.entries.len() >= MAX_KINDS_PER_AXIS {
            return Err(format!(
                "{} kind {name} would be kind {}, beyond the {MAX_KINDS_PER_AXIS}-kind limit",
                self.axis.label(),
                self.entries.len() + 1
            ));
        }
        Ok(())
    }

    /// The table index of `name`, appending it on first use.
    pub(crate) fn intern(&mut self, name: &str, bits: u8) -> std::result::Result<u8, String> {
        self.check(name, bits)?;
        if let Some(&index) = self.index.get(name) {
            return Ok(index);
        }
        let index = self.entries.len() as u8;
        self.entries.push(KindEntry {
            name: name.to_string(),
            bits,
        });
        self.index.insert(name.to_string(), index);
        Ok(index)
    }

    pub(crate) fn entries(&self) -> &[KindEntry] {
        &self.entries
    }
}

/// The exact `identity/kinds.json` bytes for two first-use tables.
pub(crate) fn encode_registry(vertex: &[KindEntry], hierarchy: &[KindEntry]) -> Vec<u8> {
    let entries = |axis, entries: &[KindEntry]| {
        entries
            .iter()
            .map(|entry| KindEntryFile {
                name: entry.name.clone(),
                flags: flag_names(axis, entry.bits),
            })
            .collect()
    };
    serde_json::to_vec(&KindRegistryFile {
        schema: KIND_REGISTRY_SCHEMA.to_string(),
        vertex_kinds: entries(KindAxis::Vertex, vertex),
        hierarchy_kinds: entries(KindAxis::Hierarchy, hierarchy),
    })
    .expect("kind registry serializes")
}

/// A vertex kind resolved from the registry.
#[derive(Clone, Debug)]
pub(crate) struct ResolvedVertexKind {
    pub(crate) kind: NodeType,
    pub(crate) name: String,
    pub(crate) flags: VertexKindFlags,
}

/// A hierarchy kind resolved from the registry.
#[derive(Clone, Debug)]
pub(crate) struct ResolvedHierarchyKind {
    pub(crate) kind: HierarchyKind,
    pub(crate) name: String,
    pub(crate) flags: HierarchyKindFlags,
}

/// The validated kind registry of one opened graph.
#[derive(Clone, Debug)]
pub(crate) struct KindRegistry {
    vertex: Vec<ResolvedVertexKind>,
    hierarchy: Vec<ResolvedHierarchyKind>,
}

fn invalid(message: String) -> GraphError {
    GraphError::InvalidFormat(format!("{KIND_REGISTRY_FILE}: {message}"))
}

fn parse_axis(axis: KindAxis, rows: &[KindEntryFile]) -> Result<Vec<KindEntry>> {
    if rows.len() > MAX_KINDS_PER_AXIS {
        return Err(invalid(format!(
            "{} {} kinds exceed the {MAX_KINDS_PER_AXIS}-kind limit",
            rows.len(),
            axis.label()
        )));
    }
    let mut seen = HashMap::with_capacity(rows.len());
    let mut entries = Vec::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        if let Some(first) = seen.insert(row.name.as_str(), index) {
            return Err(invalid(format!(
                "{} kind {} is listed twice (entries {first} and {index})",
                axis.label(),
                row.name
            )));
        }
        let mut bits = 0u8;
        let mut previous: Option<usize> = None;
        for flag in &row.flags {
            let Some(bit) = axis.vocabulary().iter().position(|known| known == flag) else {
                return Err(invalid(format!(
                    "{} kind {} has unknown flag '{flag}'",
                    axis.label(),
                    row.name
                )));
            };
            if previous.is_some_and(|previous| previous >= bit) {
                return Err(invalid(format!(
                    "{} kind {} flags are not sorted and unique",
                    axis.label(),
                    row.name
                )));
            }
            previous = Some(bit);
            bits |= 1 << bit;
        }
        check_definition(axis, &row.name, bits).map_err(invalid)?;
        entries.push(KindEntry {
            name: row.name.clone(),
            bits,
        });
    }
    Ok(entries)
}

/// Check that `bytes` (one kind index per row, in row order) use every
/// registry entry and introduce them in first-use order.
pub(crate) fn check_first_use(
    axis: KindAxis,
    rows: impl IntoIterator<Item = u8>,
    entries: usize,
) -> Result<()> {
    let row_label = match axis {
        KindAxis::Vertex => "vertex",
        KindAxis::Hierarchy => "hierarchy node",
    };
    let mut next = 0usize;
    for (row, index) in rows.into_iter().enumerate() {
        let index = usize::from(index);
        if index >= entries {
            return Err(GraphError::InvalidFormat(format!(
                "{row_label} {row} kind index {index} is outside {KIND_REGISTRY_FILE} ({entries} entries)"
            )));
        }
        if index == next {
            next += 1;
        } else if index > next {
            return Err(GraphError::InvalidFormat(format!(
                "{row_label} {row} kind index {index} breaks the first-use order of {KIND_REGISTRY_FILE} (next new kind is {next})"
            )));
        }
    }
    if next != entries {
        return Err(GraphError::InvalidFormat(format!(
            "{KIND_REGISTRY_FILE} {} kind {next} is unused",
            axis.label()
        )));
    }
    Ok(())
}

impl KindRegistry {
    /// Parse and check `identity/kinds.json` from an artifact snapshot.
    /// Row usage is checked separately by [`check_first_use`].
    pub(crate) fn open_snapshot(snapshot: &GraphArtifactSnapshot) -> Result<Self> {
        let mut bytes = Vec::new();
        snapshot
            .open_file(KIND_REGISTRY_FILE)?
            .read_to_end(&mut bytes)?;
        Self::from_bytes(&bytes)
    }

    pub(crate) fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let file: KindRegistryFile = serde_json::from_slice(bytes)
            .map_err(|error| invalid(format!("does not parse: {error}")))?;
        fabric_model::format_id::admit_format("kind registry", &file.schema, KIND_REGISTRY_SCHEMA)
            .map_err(invalid)?;
        let vertex = parse_axis(KindAxis::Vertex, &file.vertex_kinds)?;
        let hierarchy = parse_axis(KindAxis::Hierarchy, &file.hierarchy_kinds)?;
        if encode_registry(&vertex, &hierarchy) != bytes {
            return Err(invalid(
                "bytes are not the compact canonical serialization".into(),
            ));
        }
        Ok(Self {
            vertex: vertex
                .into_iter()
                .map(|entry| ResolvedVertexKind {
                    kind: NodeType::from_name(&entry.name).unwrap_or(NodeType::Other),
                    flags: vertex_flags(entry.bits),
                    name: entry.name,
                })
                .collect(),
            hierarchy: hierarchy
                .into_iter()
                .map(|entry| ResolvedHierarchyKind {
                    kind: HierarchyKind::from_name(&entry.name).unwrap_or(HierarchyKind::Other),
                    flags: hierarchy_flags(entry.bits),
                    name: entry.name,
                })
                .collect(),
        })
    }

    pub(crate) fn vertex_len(&self) -> usize {
        self.vertex.len()
    }

    pub(crate) fn hierarchy_len(&self) -> usize {
        self.hierarchy.len()
    }

    /// The resolved vertex kind of a checked kind byte.
    pub(crate) fn vertex(&self, index: u8) -> &ResolvedVertexKind {
        &self.vertex[usize::from(index)]
    }

    /// The resolved hierarchy kind of a checked kind byte.
    pub(crate) fn hierarchy(&self, index: u8) -> &ResolvedHierarchyKind {
        &self.hierarchy[usize::from(index)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interner_keeps_first_use_order_and_rejects_conflicts() {
        let mut interner = KindInterner::new(KindAxis::Vertex);
        let nic = vertex_bits(NodeType::ComputeNic.capabilities());
        let leaf = vertex_bits(NodeType::LeafPort.capabilities());
        assert_eq!(interner.intern("leaf_port", leaf), Ok(0));
        assert_eq!(interner.intern("compute_nic", nic), Ok(1));
        assert_eq!(interner.intern("leaf_port", leaf), Ok(0));
        assert!(interner.intern("compute_nic", 0).is_err());
        let bytes = encode_registry(interner.entries(), &[]);
        assert_eq!(
            std::str::from_utf8(&bytes).unwrap(),
            r#"{"schema":"computwin.graphir.kinds.v1","vertex_kinds":[{"name":"leaf_port","flags":[]},{"name":"compute_nic","flags":["endpoint"]}],"hierarchy_kinds":[]}"#
        );
        let registry = KindRegistry::from_bytes(&bytes).unwrap();
        assert_eq!(registry.vertex(1).kind, NodeType::ComputeNic);
        assert!(registry.vertex(1).flags.endpoint);
    }
}
