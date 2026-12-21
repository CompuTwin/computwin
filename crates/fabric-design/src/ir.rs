//! Captured structural modules, scoped attachment bits and authored declarations.
use crate::{
    identity::{HierarchyPath, PathSegment},
    project::{InputDigest, ParameterValue},
};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// An attachment reference scoped to its owning module, or an HDL constant.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Bit {
    Wire(u64),
    Constant(String),
}

/// A run of consecutive bits: wire numbers `first, first+1, ...` or one repeated constant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Run {
    Wires { first: u64, len: u32 },
    Constant { value: String, len: u32 },
}
impl Run {
    pub fn len(&self) -> usize {
        match self {
            Run::Wires { len, .. } | Run::Constant { len, .. } => *len as usize,
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    fn bit(&self, i: usize) -> Bit {
        match self {
            Run::Wires { first, .. } => Bit::Wire(first + i as u64),
            Run::Constant { value, .. } => Bit::Constant(value.clone()),
        }
    }
}

/// A bit vector stored as runs. Invariants: no empty run; two adjacent wire runs that continue
/// each other are one run; two adjacent equal constants are one run. Serialized as the flat
/// array of bits (integers and constant strings), so no persisted or Yosys JSON format changes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bits {
    runs: Vec<Run>,
    len: usize,
}
impl Bits {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn runs(&self) -> &[Run] {
        &self.runs
    }
    /// Append a run, merging it into the last one where the invariants ask.
    pub fn push_run(&mut self, run: Run) {
        if run.is_empty() {
            return;
        }
        self.len += run.len();
        match (self.runs.last_mut(), &run) {
            (Some(Run::Wires { first: a, len: al }), Run::Wires { first: b, len: bl })
                if *a + u64::from(*al) == *b && al.checked_add(*bl).is_some() =>
            {
                *al += bl;
            }
            (Some(Run::Constant { value: a, len: al }), Run::Constant { value: b, len: bl })
                if a == b && al.checked_add(*bl).is_some() =>
            {
                *al += bl;
            }
            _ => self.runs.push(run),
        }
    }
    pub fn push(&mut self, bit: Bit) {
        self.push_run(match bit {
            Bit::Wire(first) => Run::Wires { first, len: 1 },
            Bit::Constant(value) => Run::Constant { value, len: 1 },
        });
    }
    pub fn from_bits(bits: impl IntoIterator<Item = Bit>) -> Self {
        let mut out = Self::new();
        for bit in bits {
            out.push(bit);
        }
        out
    }
    /// Every bit in order. Expands: use `len` or `runs` where a width or a run suffices.
    pub fn iter(&self) -> impl Iterator<Item = Bit> + '_ {
        self.runs
            .iter()
            .flat_map(|run| (0..run.len()).map(move |i| run.bit(i)))
    }
    /// The bit at `index` (a scan over the runs).
    pub fn get(&self, index: usize) -> Option<Bit> {
        let mut rest = index;
        for run in &self.runs {
            if rest < run.len() {
                return Some(run.bit(rest));
            }
            rest -= run.len();
        }
        None
    }
    pub fn slice(&self, range: std::ops::Range<usize>) -> Bits {
        assert!(
            range.start <= range.end && range.end <= self.len,
            "slice out of range"
        );
        let mut out = Bits::new();
        let mut at = 0usize;
        for run in &self.runs {
            let (lo, hi) = (at.max(range.start), (at + run.len()).min(range.end));
            if lo < hi {
                let (skip, len) = ((lo - at) as u32, (hi - lo) as u32);
                out.push_run(match run {
                    Run::Wires { first, .. } => Run::Wires {
                        first: first + u64::from(skip),
                        len,
                    },
                    Run::Constant { value, .. } => Run::Constant {
                        value: value.clone(),
                        len,
                    },
                });
            }
            at += run.len();
            if at >= range.end {
                break;
            }
        }
        out
    }
    pub fn concat(&self, other: &Bits) -> Bits {
        let mut out = self.clone();
        for run in &other.runs {
            out.push_run(run.clone());
        }
        out
    }
}
impl FromIterator<Bit> for Bits {
    fn from_iter<T: IntoIterator<Item = Bit>>(iter: T) -> Self {
        Self::from_bits(iter)
    }
}
impl From<Vec<Bit>> for Bits {
    fn from(bits: Vec<Bit>) -> Self {
        Self::from_bits(bits)
    }
}
impl Serialize for Bits {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let mut seq = serializer.serialize_seq(Some(self.len))?;
        for run in &self.runs {
            match run {
                Run::Wires { first, len } => {
                    for i in 0..u64::from(*len) {
                        seq.serialize_element(&(first + i))?;
                    }
                }
                Run::Constant { value, len } => {
                    for _ in 0..*len {
                        seq.serialize_element(value)?;
                    }
                }
            }
        }
        seq.end()
    }
}
impl<'de> Deserialize<'de> for Bits {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Bits;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an array of wire numbers and constant strings")
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Bits, A::Error> {
                let mut out = Bits::new();
                while let Some(bit) = seq.next_element::<Bit>()? {
                    out.push(bit);
                }
                Ok(out)
            }
        }
        deserializer.deserialize_seq(Visitor)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Port {
    pub direction: String,
    pub bits: Bits,
    #[serde(default)]
    pub offset: i64,
    #[serde(default)]
    pub upto: u8,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Cell {
    #[serde(rename = "type")]
    pub module_type: String,
    #[serde(default)]
    pub parameters: BTreeMap<String, Value>,
    #[serde(default)]
    pub attributes: BTreeMap<String, Value>,
    #[serde(default)]
    pub connections: BTreeMap<String, Bits>,
    #[serde(default)]
    pub port_directions: BTreeMap<String, String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Net {
    pub bits: Bits,
    #[serde(default)]
    pub attributes: BTreeMap<String, Value>,
    #[serde(default)]
    pub offset: i64,
    #[serde(default)]
    pub upto: u8,
    #[serde(default)]
    pub signed: u8,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Module {
    #[serde(default)]
    pub typed_parameters: BTreeMap<String, ParameterValue>,
    #[serde(default)]
    pub attributes: BTreeMap<String, Value>,
    #[serde(default)]
    pub parameter_default_values: BTreeMap<String, Value>,
    #[serde(default)]
    pub ports: BTreeMap<String, Port>,
    #[serde(default)]
    pub cells: BTreeMap<String, Cell>,
    #[serde(default)]
    pub netnames: BTreeMap<String, Net>,
}
impl Module {
    pub fn original_name<'a>(&'a self, fallback: &'a str) -> &'a str {
        self.attributes
            .get("hdlname")
            .and_then(Value::as_str)
            .unwrap_or(fallback)
    }
    pub fn specification_id(&self) -> Option<&str> {
        self.attributes.get("rt_spec").and_then(Value::as_str)
    }
}

/// A source module declaration, including unused library modules.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModuleDeclaration {
    pub name: String,
    pub blackbox: bool,
    pub source: String,
    pub parameters: BTreeSet<String>,
    pub cells: Vec<CellDeclaration>,
}
/// Source-derived scope information, never guessed from dotted instance names.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CellDeclaration {
    pub name: String,
    pub source: String,
    pub scopes: Vec<GenerateDeclaration>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GenerateDeclaration {
    pub name: String,
    pub indexed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Instance {
    pub path: HierarchyPath,
    pub parent: HierarchyPath,
    pub local_name: String,
    pub module_type: String,
    pub original_module: String,
    pub specification: Option<String>,
    pub source: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Evidence {
    pub profile: String,
    pub tool_version: String,
    pub inputs: Vec<InputDigest>,
    pub parameters: BTreeMap<String, ParameterValue>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ElaboratedDesign {
    pub top: String,
    pub modules: BTreeMap<String, Module>,
    pub declarations: BTreeMap<String, ModuleDeclaration>,
    pub instances: Vec<Instance>,
    pub evidence: Evidence,
    /// The term view of the design (RT-ARCH-814 step 3): present only when the native front end
    /// elaborated it. Never serialized; the producer's own type (`fabric_verilog::native::TermDesign`)
    /// is read back with [`Attachment::get`].
    #[serde(skip)]
    pub terms: Option<Attachment>,
}

/// A shared, typed-on-read value that a crate below this one attaches to a design. It keeps
/// `fabric-design` free of the producer's types.
#[derive(Clone)]
pub struct Attachment(std::sync::Arc<dyn std::any::Any + Send + Sync>);
impl Attachment {
    pub fn new<T: std::any::Any + Send + Sync>(value: T) -> Self {
        Self(std::sync::Arc::new(value))
    }
    pub fn get<T: std::any::Any>(&self) -> Option<&T> {
        self.0.downcast_ref::<T>()
    }
}
impl std::fmt::Debug for Attachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Attachment(..)")
    }
}

/// Match `cell_name` exactly against `^scope.scope.name$`, where an unnamed
/// scope is `genblk[0-9]+` and an indexed one adds `\[-?[0-9]+\]`. Every
/// variable part ends at a fixed delimiter, so a left-to-right scan binds the
/// same captures as the equivalent anchored regex.
fn bind_scopes(cell_name: &str, candidate: &CellDeclaration) -> Result<Option<Vec<PathSegment>>> {
    fn digits(text: &str) -> usize {
        text.bytes().take_while(u8::is_ascii_digit).count()
    }
    let mut rest = cell_name;
    let mut segments = Vec::new();
    for scope in &candidate.scopes {
        let name = if scope.name.is_empty() {
            let count = rest.strip_prefix("genblk").map_or(0, digits);
            if count == 0 {
                return Ok(None);
            }
            let (name, tail) = rest.split_at("genblk".len() + count);
            rest = tail;
            name.to_owned()
        } else {
            let Some(tail) = rest.strip_prefix(scope.name.as_str()) else {
                return Ok(None);
            };
            rest = tail;
            scope.name.clone()
        };
        let index = if scope.indexed {
            let Some(inner) = rest.strip_prefix('[') else {
                return Ok(None);
            };
            let sign = usize::from(inner.starts_with('-'));
            let count = digits(&inner[sign..]);
            let Some(tail) = inner[sign + count..].strip_prefix(']') else {
                return Ok(None);
            };
            if count == 0 {
                return Ok(None);
            }
            rest = tail;
            Some(inner[..sign + count].parse()?)
        } else {
            None
        };
        let Some(tail) = rest.strip_prefix('.') else {
            return Ok(None);
        };
        rest = tail;
        segments.push(PathSegment::Generate { name, index });
    }
    if rest != candidate.name {
        return Ok(None);
    }
    segments.push(PathSegment::Instance {
        name: candidate.name.clone(),
    });
    Ok(Some(segments))
}

/// Resolve authored scope identity without treating display punctuation as hierarchy.
pub fn declared_segments(
    cell_name: &str,
    cell: &Cell,
    declaration: &ModuleDeclaration,
) -> Result<Vec<PathSegment>> {
    let source = cell
        .attributes
        .get("src")
        .and_then(Value::as_str)
        .unwrap_or("");
    let mut matches = Vec::new();
    for candidate in declaration.cells.iter().filter(|c| c.source == source) {
        if let Some(segments) = bind_scopes(cell_name, candidate)? {
            matches.push(segments);
        }
    }
    ensure!(matches.len()==1,"cannot uniquely bind elaborated cell {cell_name} at {source} to authored scope; refusing guessed hierarchy");
    Ok(matches.pop().unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(n: u64) -> Bit {
        Bit::Wire(n)
    }
    fn c(v: &str) -> Bit {
        Bit::Constant(v.into())
    }

    #[test]
    fn bits_compress_and_expand_to_the_same_array() {
        let flat = vec![w(5), w(6), w(7), c("0"), c("0"), w(2), w(3), c("x"), w(9)];
        let bits = Bits::from_bits(flat.clone());
        assert_eq!(bits.len(), 9);
        assert_eq!(bits.runs().len(), 5, "5..8, 0 x2, 2..4, x, 9");
        assert_eq!(bits.iter().collect::<Vec<_>>(), flat);
        let json = serde_json::to_string(&bits).unwrap();
        assert_eq!(json, serde_json::to_string(&flat).unwrap());
        assert_eq!(json, r#"[5,6,7,"0","0",2,3,"x",9]"#);
        assert_eq!(serde_json::from_str::<Bits>(&json).unwrap(), bits);
        assert!(serde_json::from_str::<Bits>("[1,true]").is_err());
        assert!(serde_json::from_str::<Bits>("[]").unwrap().is_empty());
    }

    #[test]
    fn bits_keep_their_invariants() {
        let mut bits = Bits::new();
        bits.push_run(Run::Wires { first: 10, len: 0 });
        assert!(bits.runs().is_empty(), "no empty run");
        bits.push_run(Run::Wires { first: 10, len: 3 });
        bits.push_run(Run::Wires { first: 13, len: 2 });
        bits.push_run(Run::Wires { first: 20, len: 1 });
        bits.push_run(Run::Constant {
            value: "1".into(),
            len: 2,
        });
        bits.push_run(Run::Constant {
            value: "1".into(),
            len: 1,
        });
        bits.push_run(Run::Constant {
            value: "0".into(),
            len: 1,
        });
        assert_eq!(
            bits.runs(),
            [
                Run::Wires { first: 10, len: 5 },
                Run::Wires { first: 20, len: 1 },
                Run::Constant {
                    value: "1".into(),
                    len: 3
                },
                Run::Constant {
                    value: "0".into(),
                    len: 1
                },
            ]
        );
        assert_eq!(bits.len(), 10);
        assert_eq!(bits.get(4), Some(w(14)));
        assert_eq!(bits.get(5), Some(w(20)));
        assert_eq!(bits.get(8), Some(c("1")));
        assert_eq!(bits.get(10), None);
    }

    #[test]
    fn bits_slice_and_concat_agree_with_the_flat_form() {
        let flat: Vec<Bit> = (0..6)
            .map(w)
            .chain([c("0"), c("0")])
            .chain((20..24).map(w))
            .collect();
        let bits = Bits::from_bits(flat.clone());
        for lo in 0..=flat.len() {
            for hi in lo..=flat.len() {
                let part = bits.slice(lo..hi);
                assert_eq!(part.iter().collect::<Vec<_>>(), flat[lo..hi], "{lo}..{hi}");
                assert_eq!(part, Bits::from_bits(flat[lo..hi].iter().cloned()));
            }
        }
        let (a, b) = (bits.slice(0..4), bits.slice(4..12));
        assert_eq!(
            a.concat(&b),
            bits,
            "pieces that continue each other are one run again"
        );
        assert_eq!(a.concat(&b).runs().len(), bits.runs().len());
    }

    fn candidate(scopes: &[(&str, bool)], name: &str) -> CellDeclaration {
        CellDeclaration {
            name: name.into(),
            source: String::new(),
            scopes: scopes
                .iter()
                .map(|(name, indexed)| GenerateDeclaration {
                    name: (*name).into(),
                    indexed: *indexed,
                })
                .collect(),
        }
    }

    #[test]
    fn binds_named_unnamed_and_indexed_scopes() {
        let cell = candidate(&[("rack", true), ("", false)], "gpu");
        assert_eq!(
            bind_scopes("rack[-3].genblk12.gpu", &cell).unwrap(),
            Some(vec![
                PathSegment::Generate {
                    name: "rack".into(),
                    index: Some(-3)
                },
                PathSegment::Generate {
                    name: "genblk12".into(),
                    index: None
                },
                PathSegment::Instance { name: "gpu".into() },
            ])
        );
    }

    #[test]
    fn refuses_partial_or_malformed_names() {
        let cell = candidate(&[("rack", true), ("", false)], "gpu");
        for name in [
            "rack[3].genblk.gpu",
            "rack[].genblk1.gpu",
            "rack[-].genblk1.gpu",
            "rack3.genblk1.gpu",
            "rack[3].genblk1.gpu0",
            "rack[3].genblk1x.gpu",
            "xrack[3].genblk1.gpu",
            "rack[3]genblk1.gpu",
        ] {
            assert_eq!(bind_scopes(name, &cell).unwrap(), None, "{name}");
        }
        assert_eq!(
            bind_scopes("gpu", &candidate(&[], "gpu")).unwrap(),
            Some(vec![PathSegment::Instance { name: "gpu".into() }])
        );
    }
}
