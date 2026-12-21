//! Typed authored identities, independent of Yosys specialization names.
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};

/// An authored hierarchy element. Literal brackets in an identifier are not indices.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PathSegment {
    Instance { name: String },
    Generate { name: String, index: Option<i64> },
}

/// Root-relative hierarchy. The top module's name is deliberately not an instance.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct HierarchyPath(pub Vec<PathSegment>);

impl HierarchyPath {
    /// EDA-style selector; reserved bytes use uppercase percent escapes.
    pub fn canonical(&self) -> String {
        let mut out = String::new();
        append_canonical(&mut out, &self.0);
        out
    }

    /// Append typed segments without reparsing a display path.
    pub fn joined(&self, parts: &[PathSegment]) -> Self {
        let mut path = self.0.clone();
        path.extend_from_slice(parts);
        Self(path)
    }
}

/// Append the canonical spelling of a relative path, separating its segments with slashes.
pub fn append_canonical(out: &mut String, segments: &[PathSegment]) {
    use std::fmt::Write as _;
    for (i, part) in segments.iter().enumerate() {
        if i > 0 {
            out.push('/');
        }
        match part {
            PathSegment::Instance { name } => escape_into(out, name),
            PathSegment::Generate { name, index } => {
                escape_into(out, name);
                if let Some(i) = index {
                    let _ = write!(out, "[{i}]");
                }
            }
        }
    }
}

/// The elaborator's local cell name. A generate scope belongs to the instance after it.
pub fn elaborated_local_name(path: &[PathSegment]) -> Option<String> {
    use std::fmt::Write as _;

    let (PathSegment::Instance { name }, ancestors) = path.split_last()? else {
        return None;
    };
    let start = ancestors
        .iter()
        .rposition(|part| matches!(part, PathSegment::Instance { .. }))
        .map_or(0, |index| index + 1);
    let mut local = String::new();
    for part in &ancestors[start..] {
        if let PathSegment::Generate { name, index } = part {
            local.push_str(name);
            if let Some(index) = index {
                write!(local, "[{index}]").unwrap();
            }
            local.push('.');
        }
    }
    local.push_str(name);
    Some(local)
}

/// Decode a normalized cell name. The final segment is the instance; preceding
/// segments are generate scopes. Literal identifier punctuation is escaped.
pub fn cell_segments(local: &str) -> Result<Vec<PathSegment>> {
    let mut parts = local.split('/');
    let instance = parts
        .next_back()
        .context("a normalized cell names an instance")?;
    let mut path = HierarchyPath::default();
    for part in parts {
        let (name, index) = match part.strip_suffix(']') {
            Some(indexed) => {
                let (name, index) = indexed
                    .rsplit_once('[')
                    .with_context(|| format!("invalid generated cell name {local}"))?;
                (name, Some(index.parse::<i64>()?))
            }
            None => (part, None),
        };
        ensure!(!name.is_empty(), "empty generate scope in cell {local}");
        path.0.push(PathSegment::Generate {
            name: unescape(name)?,
            index,
        });
    }
    ensure!(!instance.is_empty(), "empty instance name in cell {local}");
    path.0.push(PathSegment::Instance {
        name: unescape(instance)?,
    });
    ensure!(path.canonical() == local, "noncanonical cell name {local}");
    Ok(path.0)
}

/// Escape a single logical identifier for selector display.
pub fn escape(value: &str) -> String {
    fabric_model::identifier_escape::escape(value)
}

fn escape_into(out: &mut String, value: &str) {
    fabric_model::identifier_escape::escape_into(out, value);
}

/// Decode one canonical identifier. Callers retain the original typed scope kind.
pub fn unescape(value: &str) -> Result<String> {
    let bytes = value.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            ensure!(i + 2 < bytes.len(), "truncated identifier escape");
            let part = std::str::from_utf8(&bytes[i + 1..i + 3])?;
            out.push(u8::from_str_radix(part, 16)?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    let decoded = String::from_utf8(out)?;
    if escape(&decoded) != value {
        bail!("noncanonical identifier spelling: {value}");
    }
    Ok(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_escapes_reserved_bytes_and_joins_segments() {
        let path = HierarchyPath(vec![
            PathSegment::Generate {
                name: "row".into(),
                index: Some(-2),
            },
            PathSegment::Generate {
                name: "genblk1".into(),
                index: None,
            },
            PathSegment::Instance {
                name: "rack.a/b[0] é".into(),
            },
        ]);
        assert_eq!(
            path.canonical(),
            "row[-2]/genblk1/rack%2Ea%2Fb%5B0%5D%20%C3%A9"
        );
        let parent = HierarchyPath(vec![PathSegment::Instance {
            name: "board".into(),
        }]);
        let full_path = parent.joined(&path.0);
        assert_eq!(
            elaborated_local_name(&full_path.0).as_deref(),
            Some("row[-2].genblk1.rack.a/b[0] é")
        );
        assert_eq!(elaborated_local_name(&[]), None);
        assert_eq!(HierarchyPath::default().canonical(), "");
        assert_eq!(escape("A-z_9$"), "A-z_9$");
        assert_eq!(unescape("rack%2Ea").unwrap(), "rack.a");
    }
}
