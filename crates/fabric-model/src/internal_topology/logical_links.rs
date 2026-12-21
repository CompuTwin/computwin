//! Shared rack-local rows. Prefix compression never establishes semantic ancestry.
//! Every read and serialization retains the expanded identity and original order.
use super::{
    InterfaceMode, InternalPhysicalRealization, LogicalInternalLink, LogicalLinkPhysicalIntent,
};
use serde::{
    de::{SeqAccess, Visitor},
    ser::{SerializeSeq, SerializeStruct},
    Deserialize, Deserializer, Serialize, Serializer,
};
use std::{
    borrow::Cow,
    cmp::Ordering,
    collections::{hash_map::RandomState, HashMap},
    fmt,
    hash::{BuildHasher, Hash, Hasher},
    ops::Range,
    sync::Arc,
};

/// A borrowed expanded path, represented by at most two string segments.
#[derive(Debug, Clone, Copy)]
pub struct ScopedPath<'a> {
    prefix: &'a str,
    local: &'a str,
}
impl<'a> ScopedPath<'a> {
    pub fn as_cow(self) -> Cow<'a, str> {
        if self.prefix.is_empty() {
            Cow::Borrowed(self.local)
        } else {
            Cow::Owned(self.to_string())
        }
    }
    pub fn len(self) -> usize {
        self.prefix.len() + self.local.len()
    }
    pub fn is_empty(self) -> bool {
        self.prefix.is_empty() && self.local.is_empty()
    }
    fn bytes(self) -> impl Iterator<Item = u8> + 'a {
        self.prefix.bytes().chain(self.local.bytes())
    }
}
impl<'a> From<&'a str> for ScopedPath<'a> {
    fn from(local: &'a str) -> Self {
        Self { prefix: "", local }
    }
}
impl fmt::Display for ScopedPath<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.prefix)?;
        f.write_str(self.local)
    }
}
impl Serialize for ScopedPath<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}
impl PartialEq for ScopedPath<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.bytes().eq(other.bytes())
    }
}
impl Eq for ScopedPath<'_> {}
impl PartialOrd for ScopedPath<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for ScopedPath<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.bytes().cmp(other.bytes())
    }
}
impl Hash for ScopedPath<'_> {
    fn hash<H: Hasher>(&self, h: &mut H) {
        for b in self.bytes() {
            h.write_u8(b)
        }
        h.write_u8(0xff)
    }
}
impl PartialEq<str> for ScopedPath<'_> {
    fn eq(&self, other: &str) -> bool {
        self.len() == other.len() && self.bytes().eq(other.bytes())
    }
}
impl PartialEq<&str> for ScopedPath<'_> {
    fn eq(&self, other: &&str) -> bool {
        self == *other
    }
}
impl PartialEq<String> for ScopedPath<'_> {
    fn eq(&self, other: &String) -> bool {
        self == other.as_str()
    }
}

/// A row view borrows retained local fields; producing it allocates no paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogicalLinkRef<'a> {
    pub id: ScopedPath<'a>,
    pub owner_path: &'a str,
    pub from_port: ScopedPath<'a>,
    pub to_port: ScopedPath<'a>,
    pub mode: &'a InterfaceMode,
    pub physical_realization: InternalPhysicalRealization,
    pub physical_intent: Option<LogicalLinkPhysicalIntent>,
}
impl<'a> LogicalLinkRef<'a> {
    fn new(row: &'a LogicalInternalLink, prefix: &'a str, owner_path: &'a str) -> Self {
        Self {
            id: ScopedPath {
                prefix,
                local: &row.id,
            },
            owner_path,
            from_port: ScopedPath {
                prefix,
                local: &row.from_port,
            },
            to_port: ScopedPath {
                prefix,
                local: &row.to_port,
            },
            mode: &row.mode,
            physical_realization: row.physical_realization,
            physical_intent: row.physical_intent,
        }
    }
    pub fn to_owned(self) -> LogicalInternalLink {
        LogicalInternalLink {
            id: self.id.to_string(),
            owner_path: self.owner_path.into(),
            from_port: self.from_port.to_string(),
            to_port: self.to_port.to_string(),
            mode: self.mode.clone(),
            physical_realization: self.physical_realization,
            physical_intent: self.physical_intent,
        }
    }
}
impl Serialize for LogicalLinkRef<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut row = s.serialize_struct(
            "LogicalInternalLink",
            6 + usize::from(self.physical_intent.is_some()),
        )?;
        row.serialize_field("id", &self.id)?;
        row.serialize_field("owner_path", self.owner_path)?;
        row.serialize_field("from_port", &self.from_port)?;
        row.serialize_field("to_port", &self.to_port)?;
        row.serialize_field("mode", self.mode)?;
        row.serialize_field("physical_realization", &self.physical_realization)?;
        if let Some(intent) = self.physical_intent {
            row.serialize_field("physical_intent", &intent)?;
        }
        row.end()
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
struct Segment {
    prefix: String,
    local: Arc<Vec<LogicalInternalLink>>,
}
/// One ordered local logical-wire segment and its concrete placing address.
/// Copies share the existing immutable local rows across placing addresses.
#[derive(Debug, Clone)]
pub struct PlacedLogicalLinks(Segment);

impl PlacedLogicalLinks {
    pub fn at_owner(&self, owner: &str) -> Self {
        let prefix = if owner.is_empty() {
            String::new()
        } else {
            format!("{owner}/")
        };
        Self(Segment {
            prefix,
            local: self.0.local.clone(),
        })
    }

    pub fn iter(&self) -> impl Iterator<Item = LogicalLinkRef<'_>> {
        let owner = self.0.prefix.strip_suffix('/').unwrap_or("");
        self.0
            .local
            .iter()
            .map(move |row| LogicalLinkRef::new(row, &self.0.prefix, owner))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    Local { segment: usize, index: usize },
    Raw(usize),
}

/// Ordered logical rows with immutable shared segments and instance-local overrides.
/// Mutations never change a shared prefix or another row's storage.
#[derive(Debug, Clone, Default)]
pub struct LogicalLinks {
    segments: Vec<Segment>,
    rows: Vec<Row>,
    raw: Vec<LogicalInternalLink>,
    overrides: HashMap<usize, LogicalInternalLink>,
}
impl LogicalLinks {
    /// Share the one owner-local segment if it covers the whole ordered body.
    /// The caller proves the source rows are relative before placing it again.
    pub fn placed_segment(&self, owner: &str) -> Option<PlacedLogicalLinks> {
        let [segment] = self.segments.as_slice() else {
            return None;
        };
        let full = segment.prefix.strip_suffix('/') == Some(owner)
            && self.overrides.is_empty()
            && self.rows.len() == segment.local.len()
            && self
                .rows
                .iter()
                .enumerate()
                .all(|(index, row)| *row == Row::Local { segment: 0, index });
        full.then(|| PlacedLogicalLinks(segment.clone()))
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
    pub fn get(&self, index: usize) -> Option<LogicalLinkRef<'_>> {
        let slot = self.rows.get(index)?;
        if let Some(row) = self.overrides.get(&index) {
            return Some(LogicalLinkRef::new(row, "", &row.owner_path));
        }
        Some(match *slot {
            Row::Raw(i) => {
                let row = &self.raw[i];
                LogicalLinkRef::new(row, "", &row.owner_path)
            }
            Row::Local { segment, index } => {
                let s = &self.segments[segment];
                LogicalLinkRef::new(&s.local[index], &s.prefix, &s.prefix[..s.prefix.len() - 1])
            }
        })
    }
    /// Editing a shared row allocates only that row, leaving other instances shared.
    pub fn get_mut(&mut self, index: usize) -> Option<&mut LogicalInternalLink> {
        match *self.rows.get(index)? {
            Row::Raw(i) => Some(&mut self.raw[i]),
            Row::Local { .. } => {
                if !self.overrides.contains_key(&index) {
                    let row = self.get(index)?.to_owned();
                    self.overrides.insert(index, row);
                }
                self.overrides.get_mut(&index)
            }
        }
    }
    pub fn first(&self) -> Option<LogicalLinkRef<'_>> {
        self.get(0)
    }
    pub fn last(&self) -> Option<LogicalLinkRef<'_>> {
        self.len().checked_sub(1).and_then(|i| self.get(i))
    }
    pub fn last_mut(&mut self) -> Option<&mut LogicalInternalLink> {
        let i = self.len().checked_sub(1)?;
        self.get_mut(i)
    }
    pub fn iter(&self) -> LogicalLinksIter<'_> {
        LogicalLinksIter {
            links: self,
            range: 0..self.len(),
        }
    }
    pub fn clear(&mut self) {
        self.segments.clear();
        self.rows.clear();
        self.raw.clear();
        self.overrides.clear();
    }
    /// Append an owned row. Use `collect()` or `From<Vec<_>>` to compact a new sequence.
    pub fn push(&mut self, row: LogicalInternalLink) {
        self.rows.push(Row::Raw(self.raw.len()));
        self.raw.push(row);
    }
    fn expand_owned_rows(&mut self) {
        if self.segments.is_empty() && self.overrides.is_empty() {
            return;
        }
        let raw = self
            .iter()
            .map(LogicalLinkRef::to_owned)
            .collect::<Vec<_>>();
        self.rows = (0..raw.len()).map(Row::Raw).collect();
        self.raw = raw;
        self.segments.clear();
        self.overrides.clear();
    }
    /// Materialize all rows for unrestricted mutable iteration.
    /// Prefer `get_mut` for isolated edits to preserve sharing.
    pub fn iter_mut(&mut self) -> std::slice::IterMut<'_, LogicalInternalLink> {
        self.expand_owned_rows();
        self.raw.iter_mut()
    }
    /// Materialize the sequence before removing a row and shifting its positions.
    pub fn remove(&mut self, index: usize) -> LogicalInternalLink {
        self.expand_owned_rows();
        let row = self.raw.remove(index);
        self.rows.pop();
        row
    }
    /// Materialize the sequence before changing its order.
    pub fn swap(&mut self, a: usize, b: usize) {
        self.expand_owned_rows();
        self.raw.swap(a, b);
    }
    #[cfg(test)]
    fn mode_at(&self, index: usize) -> &InterfaceMode {
        self.get(index).unwrap().mode
    }
    #[cfg(test)]
    fn row(&self, index: usize) -> LogicalInternalLink {
        self.get(index).unwrap().to_owned()
    }
    #[cfg(test)]
    fn edit(&mut self, index: usize) -> &mut LogicalInternalLink {
        self.get_mut(index).unwrap()
    }
}
pub struct LogicalLinksIter<'a> {
    links: &'a LogicalLinks,
    range: Range<usize>,
}
impl<'a> Iterator for LogicalLinksIter<'a> {
    type Item = LogicalLinkRef<'a>;
    fn next(&mut self) -> Option<Self::Item> {
        self.range.next().map(|i| self.links.get(i).unwrap())
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.range.size_hint()
    }
}
impl DoubleEndedIterator for LogicalLinksIter<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.range.next_back().map(|i| self.links.get(i).unwrap())
    }
}
impl ExactSizeIterator for LogicalLinksIter<'_> {}
impl<'a> IntoIterator for &'a LogicalLinks {
    type Item = LogicalLinkRef<'a>;
    type IntoIter = LogicalLinksIter<'a>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
impl<'a> IntoIterator for &'a mut LogicalLinks {
    type Item = &'a mut LogicalInternalLink;
    type IntoIter = std::slice::IterMut<'a, LogicalInternalLink>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}
impl IntoIterator for LogicalLinks {
    type Item = LogicalInternalLink;
    type IntoIter = std::vec::IntoIter<LogicalInternalLink>;
    fn into_iter(mut self) -> Self::IntoIter {
        self.expand_owned_rows();
        self.raw.into_iter()
    }
}
impl Extend<LogicalInternalLink> for LogicalLinks {
    fn extend<T: IntoIterator<Item = LogicalInternalLink>>(&mut self, iter: T) {
        for row in iter {
            self.push(row)
        }
    }
}
impl FromIterator<LogicalInternalLink> for LogicalLinks {
    fn from_iter<T: IntoIterator<Item = LogicalInternalLink>>(iter: T) -> Self {
        let mut builder = Builder::new(RandomState::new());
        for row in iter {
            builder.push(row)
        }
        builder.finish()
    }
}
impl From<Vec<LogicalInternalLink>> for LogicalLinks {
    fn from(rows: Vec<LogicalInternalLink>) -> Self {
        rows.into_iter().collect()
    }
}
impl PartialEq for LogicalLinks {
    fn eq(&self, other: &Self) -> bool {
        // Cloned materialized views retain the same segment storage. Comparing
        // that representation avoids repeatedly walking expanded path bytes.
        // A different representation may still express identical rows (e.g. an
        // unchanged override), so a structural mismatch falls back to the view.
        if std::ptr::eq(self, other)
            || (self.rows == other.rows
                && self.segments == other.segments
                && self.raw == other.raw
                && self.overrides == other.overrides)
        {
            return true;
        }
        self.iter().eq(other.iter())
    }
}
impl Eq for LogicalLinks {}
impl Serialize for LogicalLinks {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut seq = s.serialize_seq(Some(self.len()))?;
        for row in self {
            seq.serialize_element(&row)?;
        }
        seq.end()
    }
}
impl<'de> Deserialize<'de> for LogicalLinks {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Rows;
        impl<'de> Visitor<'de> for Rows {
            type Value = LogicalLinks;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a sequence")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut builder = Builder::new(RandomState::new());
                while let Some(row) = seq.next_element()? {
                    builder.push(row)
                }
                Ok(builder.finish())
            }
        }
        d.deserialize_seq(Rows)
    }
}
struct Builder<S> {
    links: LogicalLinks,
    prefix: String,
    local: Vec<LogicalInternalLink>,
    candidates: HashMap<u64, Vec<usize>>,
    hasher: S,
}
impl<S: BuildHasher> Builder<S> {
    fn new(hasher: S) -> Self {
        Self {
            links: LogicalLinks::default(),
            prefix: String::new(),
            local: Vec::new(),
            candidates: HashMap::new(),
            hasher,
        }
    }
    fn flush(&mut self) {
        if self.local.is_empty() {
            return;
        }
        self.local.shrink_to_fit();
        let hash = self.hasher.hash_one(&self.local);
        let shared = self
            .candidates
            .get(&hash)
            .and_then(|indices| {
                indices
                    .iter()
                    .find(|&&i| *self.links.segments[i].local == self.local)
            })
            .map(|&i| self.links.segments[i].local.clone());
        let value = std::mem::take(&mut self.local);
        let local = shared.unwrap_or_else(|| {
            self.candidates
                .entry(hash)
                .or_default()
                .push(self.links.segments.len());
            Arc::new(value)
        });
        self.links.segments.push(Segment {
            prefix: std::mem::take(&mut self.prefix),
            local,
        });
    }
    fn push(&mut self, mut row: LogicalInternalLink) {
        let prefix = format!("{}/", row.owner_path);
        if ![&row.id, &row.from_port, &row.to_port]
            .iter()
            .all(|s| s.starts_with(&prefix))
        {
            self.links.push(row);
            return;
        }
        if prefix != self.prefix {
            self.flush();
            self.prefix = prefix;
        }
        self.links.rows.push(Row::Local {
            segment: self.links.segments.len(),
            index: self.local.len(),
        });
        row.id = row.id[self.prefix.len()..].into();
        row.from_port = row.from_port[self.prefix.len()..].into();
        row.to_port = row.to_port[self.prefix.len()..].into();
        row.owner_path = String::new();
        self.local.push(row);
    }
    fn finish(mut self) -> LogicalLinks {
        self.flush();
        self.links
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::internal_topology::{InternalPhysicalRealization, LogicalLinkPhysicalIntent};
    fn fixture() -> Vec<LogicalInternalLink> {
        ["rack0", "rack1"]
            .into_iter()
            .flat_map(|rack| {
                (0..2).map(move |n| LogicalInternalLink {
                    id: format!("{rack}/link[{n}]"),
                    owner_path: rack.into(),
                    from_port: format!("{rack}/gpu/port[{n}]"),
                    to_port: format!("{rack}/switch/port[{n}]"),
                    mode: InterfaceMode {
                        protocol: "synthetic-test".into(),
                        generation: None,
                        lanes: None,
                        rate_bps: Some(100),
                        ..Default::default()
                    },
                    physical_realization: InternalPhysicalRealization::Unknown,
                    physical_intent: None,
                })
            })
            .collect()
    }
    #[test]
    fn equality_preserves_row_order_overrides_and_equivalent_storage() {
        let compact = LogicalLinks::from(fixture());
        let clone = compact.clone();
        assert_eq!(compact, clone);
        let decoded: LogicalLinks =
            serde_json::from_slice(&serde_json::to_vec(&compact).unwrap()).unwrap();
        assert_eq!(compact, decoded);
        let mut raw = LogicalLinks::default();
        raw.extend(fixture());
        assert_eq!(compact, raw);
        let mut changed = clone;
        changed.get_mut(0).unwrap().mode.rate_bps = Some(200);
        assert_ne!(compact, changed);
        changed.get_mut(0).unwrap().mode.rate_bps = Some(100);
        assert_eq!(compact, changed);
        changed.swap(0, 1);
        assert_ne!(compact, changed);
        changed.swap(0, 1);
        assert_eq!(compact, changed);
    }

    #[test]
    fn decode_errors_match_the_expanded_sequence() {
        for input in [
            "{}",
            "null",
            "[{}]",
            "[null]",
            "[{\"id\":\"x\",\"unknown\":true}]",
        ] {
            let expanded = serde_json::from_str::<Vec<LogicalInternalLink>>(input)
                .unwrap_err()
                .to_string();
            let compact = serde_json::from_str::<LogicalLinks>(input)
                .unwrap_err()
                .to_string();
            assert_eq!(compact, expanded, "{input}");
        }
    }

    #[test]
    fn hash_collisions_do_not_merge_different_complete_segments() {
        #[derive(Default)]
        struct Collision;
        impl std::hash::Hasher for Collision {
            fn finish(&self) -> u64 {
                0
            }
            fn write(&mut self, _: &[u8]) {}
        }
        let mut rows = fixture();
        rows[2].physical_intent = Some(LogicalLinkPhysicalIntent {
            cable_length_mm: 900,
        });
        let expected = serde_json::to_vec(&rows).unwrap();
        let mut builder = Builder::new(std::hash::BuildHasherDefault::<Collision>::default());
        for row in rows {
            builder.push(row);
        }
        let compact = builder.finish();
        assert_eq!(serde_json::to_vec(&compact).unwrap(), expected);
        assert!(!std::ptr::eq(compact.mode_at(1), compact.mode_at(3)));
    }

    #[test]
    fn raw_row_edits_and_structural_mutations_match_expanded_rows() {
        let mut expected = fixture();
        expected[1].id = "non-local".into();
        let mut compact = LogicalLinks::from(expected.clone());
        compact.get_mut(1).unwrap().to_port = "outside/raw-port".into();
        expected[1].to_port = "outside/raw-port".into();
        assert_eq!(
            serde_json::to_vec(&compact).unwrap(),
            serde_json::to_vec(&expected).unwrap()
        );
        assert_eq!(compact.remove(0), expected.remove(0));
        compact.swap(0, 2);
        expected.swap(0, 2);
        assert_eq!(
            serde_json::to_vec(&compact).unwrap(),
            serde_json::to_vec(&expected).unwrap()
        );
    }

    #[test]
    fn sequence_mutations_preserve_row_order_and_detach_shared_storage() {
        let mut expected = fixture();
        let mut compact = LogicalLinks::from(expected.clone());
        compact.get_mut(0).unwrap().owner_path = "different-owner".into();
        expected[0].owner_path = "different-owner".into();
        assert_eq!(compact.remove(1), expected.remove(1));
        compact.swap(0, 2);
        expected.swap(0, 2);
        compact.extend(fixture());
        expected.extend(fixture());
        for row in &mut compact {
            row.mode.rate_bps = Some(400);
        }
        for row in &mut expected {
            row.mode.rate_bps = Some(400);
        }
        assert_eq!(
            serde_json::to_vec(&compact).unwrap(),
            serde_json::to_vec(&expected).unwrap()
        );
        assert_eq!(
            compact.iter().rev().next().unwrap().to_owned(),
            *expected.last().unwrap()
        );
        assert!(compact.get(expected.len()).is_none());
        assert!(compact.get_mut(expected.len()).is_none());
        assert_eq!(compact.clone().into_iter().collect::<Vec<_>>(), expected);
        compact.clear();
        assert!(compact.is_empty());
        compact.push(expected[0].clone());
        assert_eq!(compact.first().unwrap().to_owned(), expected[0]);
    }

    #[test]
    fn scoped_paths_compare_hash_and_serialize_the_expanded_unicode_value() {
        let prefixed = ScopedPath {
            prefix: "rα/\"",
            local: "\nport",
        };
        let expanded = prefixed.to_string();
        let plain = ScopedPath::from(expanded.as_str());
        assert_eq!(prefixed, plain);
        assert_eq!(prefixed.cmp(&plain), Ordering::Equal);
        let hash = RandomState::new();
        assert_eq!(hash.hash_one(prefixed), hash.hash_one(plain));
        assert_eq!(prefixed.as_cow().as_ref(), expanded);
        assert_eq!(
            serde_json::to_vec(&prefixed).unwrap(),
            serde_json::to_vec(&expanded).unwrap()
        );
        assert_eq!(prefixed.len(), expanded.len());
        assert!(!prefixed.is_empty());
    }

    #[test]
    fn equal_rack_segments_share_retained_rows_with_exact_expanded_bytes() {
        let rows = fixture();
        let expected = serde_json::to_vec(&rows).unwrap();
        let compact = LogicalLinks::from(rows);
        assert_eq!(serde_json::to_vec(&compact).unwrap(), expected);
        assert!(
            std::ptr::eq(compact.mode_at(0), compact.mode_at(2)),
            "equal local rows must share retained storage"
        );
        assert!(std::ptr::eq(compact.mode_at(1), compact.mode_at(3)));
        assert_eq!(compact.row(2).id, "rack1/link[0]");
    }
    #[test]
    fn fresh_decode_shares_rows_without_changing_serialization() {
        let expected = serde_json::to_vec(&fixture()).unwrap();
        let compact: LogicalLinks = serde_json::from_slice(&expected).unwrap();
        assert_eq!(serde_json::to_vec(&compact).unwrap(), expected);
        assert!(std::ptr::eq(compact.mode_at(0), compact.mode_at(2)));
    }
    #[test]
    fn physical_intent_and_order_are_part_of_the_complete_segment_value() {
        let mut rows = fixture();
        rows[2].physical_intent = Some(LogicalLinkPhysicalIntent {
            cable_length_mm: 900,
        });
        let compact = LogicalLinks::from(rows);
        assert!(!std::ptr::eq(compact.mode_at(1), compact.mode_at(3)));
        let mut rows = fixture();
        rows.swap(2, 3);
        let compact = LogicalLinks::from(rows);
        assert!(!std::ptr::eq(compact.mode_at(0), compact.mode_at(3)));
        assert_eq!(compact.row(2).id, "rack1/link[1]");
    }
    #[test]
    fn editing_one_row_detaches_its_owner_and_endpoint_without_changing_peers() {
        let original = LogicalLinks::from(fixture());
        let mut changed = original.clone();
        let peer = changed.row(2);
        let sibling = changed.row(1);
        let row = changed.edit(0);
        row.owner_path = "different-owner".into();
        row.from_port = "outside/port".into();
        row.mode.rate_bps = Some(200);
        assert_eq!(changed.row(2), peer);
        assert_eq!(changed.row(1), sibling);
        assert_eq!(original.row(0).owner_path, "rack0");
        assert_eq!(original.row(0).mode.rate_bps, Some(100));
        let decoded: Vec<LogicalInternalLink> =
            serde_json::from_slice(&serde_json::to_vec(&changed).unwrap()).unwrap();
        assert_eq!(decoded[0], changed.row(0));
        assert_eq!(decoded[2], peer);
    }
    #[test]
    fn malformed_and_interleaved_rows_remain_exact_in_original_order() {
        let mut rows = fixture();
        rows.swap(1, 2);
        rows[0].id = "not-local".into();
        rows[3].owner_path = String::new();
        let expected = serde_json::to_vec(&rows).unwrap();
        let compact = LogicalLinks::from(rows.clone());
        assert_eq!(serde_json::to_vec(&compact).unwrap(), expected);
        for (index, row) in rows.iter().enumerate() {
            assert_eq!(&compact.row(index), row);
        }
        let decoded: LogicalLinks = serde_json::from_slice(&expected).unwrap();
        assert_eq!(serde_json::to_vec(&decoded).unwrap(), expected);
    }
}
