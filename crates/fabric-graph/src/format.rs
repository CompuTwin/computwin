//! File format reading utilities.
//!
//! This module handles loading the binary graph format from disk.

use std::collections::HashSet;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use bytemuck::cast_slice;
use memmap2::Mmap;
use rustc_hash::FxHashMap;

use crate::builder::GraphMetadata;
use crate::error::{GraphError, PhysicalIdentityKind, Result};
use crate::ids::{EdgeId, VertexId};
use crate::physical::{CableId, CableOrdinal, StrandStatus};
use crate::types::{
    EdgeAttrs, EdgeAttrsRef, EdgeRelation, EdgeRelationKind, EdgeRelationRef, PackedEdgeAttrs,
    PackedEdgeRelation,
};
use crate::GraphArtifactSnapshot;

/// Memory-mapped array of values.
pub struct MappedArray<T> {
    mmap: Option<Mmap>,
    _phantom: std::marker::PhantomData<T>,
}

impl<T: bytemuck::Pod> MappedArray<T> {
    /// Open a memory-mapped array from a file.
    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path)?;
        Self::from_file(file, path)
    }

    pub(crate) fn open_snapshot(
        snapshot: &GraphArtifactSnapshot,
        relative_path: &Path,
    ) -> Result<Self> {
        let file = snapshot.open_file(relative_path)?;
        Self::from_file(file, relative_path)
    }

    fn from_file(file: File, path: &Path) -> Result<Self> {
        let len = file.metadata()?.len() as usize;
        let element_size = std::mem::size_of::<T>();
        if element_size == 0 || len % element_size != 0 {
            return Err(GraphError::InvalidFormat(format!(
                "table '{}' byte length {len} is not a multiple of element size {element_size}",
                path.display()
            )));
        }
        let mmap = if len == 0 {
            None
        } else {
            Some(unsafe { Mmap::map(&file)? })
        };
        Ok(Self {
            mmap,
            _phantom: std::marker::PhantomData,
        })
    }

    /// Get the array as a slice.
    #[inline]
    pub fn as_slice(&self) -> &[T] {
        self.mmap.as_deref().map(cast_slice).unwrap_or_default()
    }

    /// Get an element by index.
    #[inline]
    pub fn get(&self, index: usize) -> Option<&T> {
        self.as_slice().get(index)
    }

    /// Number of elements.
    #[inline]
    pub fn len(&self) -> usize {
        self.as_slice().len()
    }

    /// Check if empty.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Vertex data loaded from disk.
pub struct VertexData {
    /// Vertex IDs (stable)
    pub ids: MappedArray<u64>,
    /// Vertex paths (human-readable)
    pub paths: Vec<String>,
    /// One `NodeType` byte per vertex (`vertices/kinds.bin`, RT-ARCH-779).
    pub kinds: MappedArray<u8>,
}

impl VertexData {
    /// Load vertex data from directory.
    pub fn open(dir: &Path) -> Result<Self> {
        let ids = MappedArray::open(&dir.join("ids.bin"))?;

        let paths_file = BufReader::new(File::open(dir.join("paths.txt"))?);
        let paths: Vec<String> = paths_file.lines().collect::<std::io::Result<_>>()?;

        let kinds = MappedArray::open(&dir.join("kinds.bin"))?;

        Ok(Self { ids, paths, kinds })
    }

    pub(crate) fn open_snapshot(
        snapshot: &GraphArtifactSnapshot,
        relative_dir: &Path,
    ) -> Result<Self> {
        let ids = MappedArray::open_snapshot(snapshot, &relative_dir.join("ids.bin"))?;
        let paths_file = BufReader::new(snapshot.open_file(relative_dir.join("paths.txt"))?);
        let paths = paths_file.lines().collect::<std::io::Result<_>>()?;
        let kinds = MappedArray::open_snapshot(snapshot, &relative_dir.join("kinds.bin"))?;
        Ok(Self { ids, paths, kinds })
    }

    /// Number of vertices.
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// Check if empty.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Get vertex ID by internal index.
    pub fn id(&self, idx: u32) -> Option<VertexId> {
        self.ids.get(idx as usize).map(|&v| VertexId::from_raw(v))
    }

    /// Get vertex path by internal index.
    pub fn path(&self, idx: u32) -> Option<&str> {
        self.paths.get(idx as usize).map(|s| s.as_str())
    }
}

/// Edge data loaded from disk.
pub struct EdgeData {
    /// Edge IDs (stable)
    pub ids: MappedArray<u64>,
    /// Endpoints as (VertexId, VertexId) pairs
    pub endpoints: MappedArray<[u64; 2]>,
    /// One row per PhysicalCable edge, in edge order; a cable relation's
    /// ordinal names its row (`edges/cable_attrs.bin`, RT-ARCH-779).
    cable_attrs: MappedArray<PackedEdgeAttrs>,
    relations: MappedArray<PackedEdgeRelation>,
    logical_names: Vec<String>,
    /// Current-format stable cable IDs, indexed by [`CableOrdinal`].
    cable_ids: MappedArray<u64>,
    /// Canonical collision witnesses parallel to `cable_ids`.
    cable_names: Vec<String>,
    /// Whether each registry row is an exact public physical segment.
    cable_public_flags: MappedArray<u8>,
    cable_id_to_ordinal: FxHashMap<u64, u32>,
    failure_domain_segments: FxHashMap<u64, Vec<String>>,
    /// Every edge failure domain each exact public segment belongs to.
    segment_failure_domains: FxHashMap<u64, Vec<u64>>,
    /// Cable ordinal -> its PhysicalCable edge rows, ascending (CSR offsets
    /// with `cable_ids.len() + 1` entries).
    cable_edge_offsets: Vec<u32>,
    cable_edge_rows: Vec<u32>,
}

impl EdgeData {
    /// Load edge data from directory.
    pub fn open(dir: &Path) -> Result<Self> {
        Self::open_with(
            |name| MappedArray::open(&dir.join(name)),
            |name| File::open(dir.join(name)).map_err(GraphError::from),
            true,
        )
    }

    pub(crate) fn open_snapshot(
        snapshot: &GraphArtifactSnapshot,
        relative_dir: &Path,
        index_cable_edges: bool,
    ) -> Result<Self> {
        Self::open_with(
            |name| MappedArray::open_snapshot(snapshot, &relative_dir.join(name)),
            |name| {
                snapshot
                    .open_file(relative_dir.join(name))
                    .map_err(GraphError::from)
            },
            index_cable_edges,
        )
    }

    fn open_with(
        mut mapped: impl FnMut(&str) -> Result<MappedArray<u64>>,
        mut open_file: impl FnMut(&str) -> Result<File>,
        index_cable_edges: bool,
    ) -> Result<Self> {
        let ids = mapped("ids.bin")?;
        let relations = MappedArray::<PackedEdgeRelation>::from_file(
            open_file("relations.bin")?,
            Path::new("relations.bin"),
        )?;
        let logical_names = BufReader::new(open_file("logical_names.txt")?)
            .lines()
            .collect::<std::io::Result<Vec<_>>>()?;
        let mut seen_names = HashSet::new();
        if logical_names
            .iter()
            .any(|name| name.is_empty() || name.contains(['\n', '\r']) || !seen_names.insert(name))
        {
            return Err(GraphError::InvalidFormat(
                "logical link names must be unique, nonempty and single-line".into(),
            ));
        }
        let endpoints_file = open_file("endpoints.bin")?;
        let endpoints = MappedArray::from_file(endpoints_file, Path::new("endpoints.bin"))?;
        let cable_attrs: MappedArray<PackedEdgeAttrs> =
            MappedArray::from_file(open_file("cable_attrs.bin")?, Path::new("cable_attrs.bin"))?;
        let cable_ids: MappedArray<u64> =
            MappedArray::from_file(open_file("cable_ids.bin")?, Path::new("cable_ids.bin"))?;
        let cable_names = BufReader::new(open_file("cable_names.txt")?)
            .lines()
            .collect::<std::io::Result<Vec<_>>>()?;
        let membership: MappedArray<[u32; 2]> = MappedArray::from_file(
            open_file("cable_segment_members.bin")?,
            Path::new("cable_segment_members.bin"),
        )?;
        let cable_public_flags: MappedArray<u8> = MappedArray::from_file(
            open_file("cable_public_flags.bin")?,
            Path::new("cable_public_flags.bin"),
        )?;
        let registry = validate_current_cable_registry(
            &cable_ids,
            &cable_names,
            &membership,
            &cable_public_flags,
            &cable_attrs,
            &relations,
            &logical_names,
        )?;
        let (cable_id_to_ordinal, failure_domain_segments, segment_failure_domains) = (
            registry.id_to_ordinal,
            registry.domain_segments,
            registry.segment_domains,
        );
        // Index each cable's edge rows so a cut touches only its own edges.
        let (cable_edge_offsets, cable_edge_rows) = if index_cable_edges {
            let mut cable_edge_offsets = vec![0u32; cable_ids.len() + 1];
            let cable_rows = || {
                relations
                    .as_slice()
                    .iter()
                    .enumerate()
                    .filter(|(_, relation)| {
                        relation.relation_kind() == Some(EdgeRelationKind::PhysicalCable)
                    })
                    .map(|(edge, relation)| {
                        let row = &cable_attrs.as_slice()[relation.ordinal as usize];
                        (edge as u32, row.cable_ordinal.raw() as usize)
                    })
            };
            for (_, ordinal) in cable_rows() {
                cable_edge_offsets[ordinal + 1] += 1;
            }
            for ordinal in 0..cable_ids.len() {
                cable_edge_offsets[ordinal + 1] += cable_edge_offsets[ordinal];
            }
            let mut cable_edge_rows = vec![0u32; cable_edge_offsets[cable_ids.len()] as usize];
            let mut cursor = cable_edge_offsets.clone();
            for (edge, ordinal) in cable_rows() {
                cable_edge_rows[cursor[ordinal] as usize] = edge;
                cursor[ordinal] += 1;
            }
            (cable_edge_offsets, cable_edge_rows)
        } else {
            (Vec::new(), Vec::new())
        };

        Ok(Self {
            ids,
            endpoints,
            cable_attrs,
            relations,
            logical_names,
            cable_ids,
            cable_names,
            cable_public_flags,
            cable_id_to_ordinal,
            failure_domain_segments,
            segment_failure_domains,
            cable_edge_offsets,
            cable_edge_rows,
        })
    }

    /// Number of edges.
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// Check if empty.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Get edge ID by internal index.
    pub fn id(&self, idx: u32) -> Option<EdgeId> {
        self.ids.get(idx as usize).map(|&v| EdgeId::from_raw(v))
    }

    /// Get edge endpoints by internal index.
    pub fn endpoints(&self, idx: u32) -> Option<(VertexId, VertexId)> {
        self.endpoints
            .get(idx as usize)
            .map(|&[a, b]| (VertexId::from_raw(a), VertexId::from_raw(b)))
    }

    /// Exact persisted traversal kind.
    pub fn relation(&self, idx: u32) -> Option<EdgeRelation> {
        self.relation_ref(idx).map(EdgeRelation::from)
    }

    /// Persisted relation, borrowing an internal link's identity.
    pub fn relation_ref(&self, idx: u32) -> Option<EdgeRelationRef<'_>> {
        self.relations
            .get(idx as usize)?
            .decode_ref(&self.logical_names)
    }

    /// Persisted relation kind, read from its kind byte alone.
    pub fn relation_kind(&self, idx: u32) -> Option<EdgeRelationKind> {
        self.relations.get(idx as usize)?.relation_kind()
    }

    pub(crate) fn has_cable_edge_index(&self) -> bool {
        !self.cable_edge_offsets.is_empty()
    }

    /// PhysicalCable edge rows of one cable registry ordinal, ascending.
    pub fn cable_edge_rows(&self, ordinal: CableOrdinal) -> &[u32] {
        let ordinal = ordinal.raw() as usize;
        match (
            self.cable_edge_offsets.get(ordinal),
            self.cable_edge_offsets.get(ordinal + 1),
        ) {
            (Some(&start), Some(&end)) => &self.cable_edge_rows[start as usize..end as usize],
            _ => &[],
        }
    }

    /// Registry ordinal of an exact cable identity.
    pub fn cable_ordinal_of(&self, id: CableId) -> Option<CableOrdinal> {
        self.cable_id_to_ordinal
            .get(&id.raw())
            .map(|&ordinal| CableOrdinal::from_raw(ordinal))
    }

    /// Get edge attributes by internal index.
    pub fn attrs(&self, idx: u32) -> Option<EdgeAttrs> {
        self.attrs_ref(idx).map(EdgeAttrs::from)
    }

    /// The cable attribute row of a PhysicalCable edge.
    fn cable_row(&self, idx: u32) -> Option<&PackedEdgeAttrs> {
        let relation = self.relations.get(idx as usize)?;
        if relation.relation_kind()? != EdgeRelationKind::PhysicalCable {
            return None;
        }
        self.cable_attrs.get(relation.ordinal as usize)
    }

    /// Borrow one validated packed edge row and its exact cable-registry evidence.
    pub fn attrs_ref(&self, idx: u32) -> Option<EdgeAttrsRef<'_>> {
        let row = self.cable_row(idx)?;
        let name = self.cable_names.get(row.cable_ordinal.raw() as usize)?;
        Some(EdgeAttrsRef {
            cable_id: CableId::from_raw(row.cable_id),
            cable_name: Some(name),
            segment_cable_names: self.failure_domain_segments.get(&row.cable_id)?,
            strand_index: row.strand_index,
            length_nm: row.length()?,
            status: StrandStatus::from_u8(row.status)?,
            wavelength_nm: (row.wavelength_nm > 0).then_some(row.wavelength_nm),
            medium: crate::physical::CableMedium::from_u8(row.medium)?,
        })
    }

    /// Number of persisted relation rows, one per edge.
    pub fn relations_len(&self) -> usize {
        self.relations.len()
    }

    /// Stable cable identity for one edge.
    pub fn cable_id(&self, idx: u32) -> Option<CableId> {
        self.attrs_ref(idx).map(|attrs| attrs.cable_id)
    }

    /// Persisted cable length for one edge; `None` for an absent edge or an
    /// explicitly unknown length (RT-ARCH-794).
    pub fn length_nm(&self, idx: u32) -> Option<u64> {
        self.attrs_ref(idx).and_then(|attrs| attrs.length_nm)
    }

    /// Dense cable registry ordinal for a current-format edge.
    pub fn cable_ordinal(&self, idx: u32) -> Option<CableOrdinal> {
        self.cable_row(idx).map(|row| row.cable_ordinal)
    }

    /// Number of current-format cable identity rows.
    pub fn cable_count(&self) -> usize {
        self.cable_ids.len()
    }

    /// Resolve an exact public cable identity to every logical edge-failure
    /// domain it realizes; a shared breakout segment realizes several.
    pub fn failure_domains(&self, id: CableId) -> Option<&[u64]> {
        self.segment_failure_domains
            .get(&id.raw())
            .map(Vec::as_slice)
    }

    /// Resolve a canonical public cable name through the exact persisted registry.
    ///
    /// Stable-ID derivation narrows the lookup, while the retained canonical name
    /// comparison makes hash collisions fail closed.
    pub(crate) fn public_cable_id_by_name(&self, name: &str) -> Option<CableId> {
        let id = CableId::from_name(name);
        let ordinal = *self.cable_id_to_ordinal.get(&id.raw())? as usize;
        if self.cable_public_flags.as_slice().get(ordinal) != Some(&1)
            || self.cable_names.get(ordinal).map(String::as_str) != Some(name)
        {
            return None;
        }
        Some(id)
    }

    /// The public cable names, in registry order.
    pub(crate) fn public_cable_names(&self) -> Vec<String> {
        self.cable_names
            .iter()
            .zip(self.cable_public_flags.as_slice())
            .filter_map(|(name, &is_public)| (is_public == 1).then(|| name.clone()))
            .collect()
    }

    /// All exact cable identities retained in the graph cable registry.
    pub fn cable_ids(&self) -> Vec<CableId> {
        self.cable_ids
            .as_slice()
            .iter()
            .zip(self.cable_public_flags.as_slice())
            .filter_map(|(&id, &is_public)| (is_public == 1).then_some(CableId::from_raw(id)))
            .collect()
    }
}

fn validate_current_cable_registry(
    cable_ids: &MappedArray<u64>,
    cable_names: &[String],
    membership: &MappedArray<[u32; 2]>,
    public_flags: &MappedArray<u8>,
    cable_attrs: &MappedArray<PackedEdgeAttrs>,
    relations: &MappedArray<PackedEdgeRelation>,
    logical_names: &[String],
) -> Result<CableRegistry> {
    if cable_ids.len() != cable_names.len() {
        return Err(GraphError::InvalidFormat(format!(
            "cable identity registry has {} IDs but {} canonical names",
            cable_ids.len(),
            cable_names.len()
        )));
    }
    if public_flags.len() != cable_ids.len() {
        return Err(GraphError::InvalidFormat(format!(
            "cable identity registry has {} IDs but {} public-segment flags",
            cable_ids.len(),
            public_flags.len()
        )));
    }

    let mut names = HashSet::with_capacity(cable_names.len());
    let mut ids = FxHashMap::<u64, &str>::default();
    let mut id_to_ordinal = FxHashMap::default();
    for (ordinal, (&raw, name)) in cable_ids.as_slice().iter().zip(cable_names).enumerate() {
        if name.is_empty() || name.contains(['\n', '\r']) {
            return Err(GraphError::InvalidFormat(format!(
                "cable identity row {ordinal} has an empty or multiline canonical name"
            )));
        }
        if !names.insert(name.as_str()) {
            return Err(GraphError::DuplicatePhysicalDeclaration {
                kind: PhysicalIdentityKind::Cable,
                name: name.clone(),
            });
        }
        if let Some(existing_name) = ids.insert(raw, name) {
            return Err(GraphError::PhysicalIdentityCollision {
                kind: PhysicalIdentityKind::Cable,
                id: raw,
                existing_name: existing_name.to_string(),
                conflicting_name: name.clone(),
            });
        }
        let expected = CableId::from_name(name).raw();
        if expected != raw {
            return Err(GraphError::PhysicalIdentityMismatch {
                kind: PhysicalIdentityKind::Cable,
                name: name.clone(),
                expected,
                actual: raw,
            });
        }
        id_to_ordinal.insert(raw, ordinal as u32);
        match public_flags.as_slice()[ordinal] {
            0 | 1 => {}
            flag => {
                return Err(GraphError::InvalidFormat(format!(
                    "cable identity row {ordinal} has invalid public-segment flag {flag}"
                )))
            }
        }
    }

    let mut domain_segments = FxHashMap::<u64, Vec<String>>::default();
    let mut segment_domains = FxHashMap::<u64, Vec<u64>>::default();
    let flags = public_flags.as_slice();
    let rows = cable_ids.as_slice();
    // Canonical ascending (domain ordinal, segment ordinal) pairs.
    let pairs = membership.as_slice();
    if pairs.windows(2).any(|w| w[0] >= w[1]) {
        return Err(GraphError::InvalidFormat(
            "failure-domain segment membership is not strictly ascending".into(),
        ));
    }
    for &[domain, segment] in pairs {
        let (domain, segment) = (domain as usize, segment as usize);
        if domain >= rows.len() || segment >= rows.len() || flags[segment] != 1 {
            return Err(GraphError::InvalidFormat(format!(
                "failure-domain membership ({domain}, {segment}) does not name a registry domain and public segment"
            )));
        }
        domain_segments
            .entry(rows[domain])
            .or_default()
            .push(cable_names[segment].clone());
        segment_domains
            .entry(rows[segment])
            .or_default()
            .push(rows[domain]);
    }
    if let Some(orphan) = (0..rows.len())
        .find(|&ordinal| flags[ordinal] == 1 && !segment_domains.contains_key(&rows[ordinal]))
    {
        return Err(GraphError::InvalidFormat(format!(
            "public cable segment row {orphan} belongs to no failure domain"
        )));
    }

    // Logical names were checked unique at open; each must be used by
    // exactly one internal link, by ordinal, without cloning it.
    let mut used_names = vec![false; logical_names.len()];
    // PhysicalCable relations name consecutive cable attribute rows.
    let mut cable_rows = 0usize;
    for (edge_index, row) in relations.as_slice().iter().enumerate() {
        let relation = row.decode_ref(logical_names).ok_or_else(|| {
            GraphError::InvalidFormat(format!(
                "edge {edge_index} has invalid relation tag or reserved fields"
            ))
        })?;
        if let EdgeRelationRef::InternalLink { .. } = relation {
            let used = &mut used_names[row.ordinal as usize];
            if *used {
                return Err(GraphError::InvalidFormat(
                    "duplicate logical link identity".into(),
                ));
            }
            *used = true;
        }
        if relation != EdgeRelationRef::PhysicalCable {
            continue;
        }
        if row.ordinal as usize != cable_rows {
            return Err(GraphError::InvalidFormat(format!(
                "edge {edge_index} names cable attribute row {} but is PhysicalCable edge {cable_rows}",
                row.ordinal
            )));
        }
        let Some(attrs) = cable_attrs.as_slice().get(cable_rows) else {
            return Err(GraphError::InvalidFormat(format!(
                "PhysicalCable edge {edge_index} has no cable attribute row {cable_rows}"
            )));
        };
        cable_rows += 1;
        if crate::physical::CableMedium::from_u8(attrs.medium).is_none()
            || attrs._padding != [0; 5]
            || attrs.length().is_none()
        {
            return Err(GraphError::InvalidFormat(format!(
                "edge {edge_index} has invalid medium, length flag or reserved bytes"
            )));
        }
        let ordinal = attrs.cable_ordinal.raw() as usize;
        let Some(&registry_id) = cable_ids.as_slice().get(ordinal) else {
            return Err(GraphError::InvalidFormat(format!(
                "edge {edge_index} references cable ordinal {ordinal} outside {} rows",
                cable_ids.len()
            )));
        };
        if attrs.cable_id != registry_id {
            return Err(GraphError::InvalidFormat(format!(
                "edge {edge_index} cable ID {:016x} contradicts ordinal {ordinal} registry ID {registry_id:016x}",
                attrs.cable_id
            )));
        }
        if !domain_segments.contains_key(&registry_id) {
            return Err(GraphError::InvalidFormat(format!(
                "edge {edge_index} failure domain {registry_id:016x} has no segment membership"
            )));
        }
        if StrandStatus::from_u8(attrs.status).is_none() {
            return Err(GraphError::InvalidFormat(format!(
                "edge {edge_index} has unknown strand status {}",
                attrs.status
            )));
        }
    }
    if used_names.contains(&false) {
        return Err(GraphError::InvalidFormat(
            "unreferenced logical link identity".into(),
        ));
    }
    if cable_attrs.len() != cable_rows {
        return Err(GraphError::InvalidFormat(format!(
            "edges/cable_attrs.bin holds {} rows for {cable_rows} PhysicalCable edges",
            cable_attrs.len()
        )));
    }
    Ok(CableRegistry {
        id_to_ordinal,
        domain_segments,
        segment_domains,
    })
}

struct CableRegistry {
    id_to_ordinal: FxHashMap<u64, u32>,
    domain_segments: FxHashMap<u64, Vec<String>>,
    segment_domains: FxHashMap<u64, Vec<u64>>,
}

/// Stable-ID-to-row map, rebuilt on open from a dense `ids.bin` table.
///
/// GraphIR persists no ID map (RT-ARCH-779): row `i` of `vertices/ids.bin`
/// or `edges/ids.bin` is the stable ID of row `i`, so the map is derived and
/// a repeated ID is rejected naming both rows.
pub struct IdMap<I> {
    map: FxHashMap<u64, u32>,
    _phantom: std::marker::PhantomData<I>,
}

impl<I> IdMap<I> {
    fn from_ids_labeled(ids: &[u64], label: &str) -> Result<Self> {
        let mut map = FxHashMap::with_capacity_and_hasher(ids.len(), Default::default());
        // Native read, like every other mmap table (see the endianness
        // guard in lib.rs).
        for (row, &id) in ids.iter().enumerate() {
            let row = u32::try_from(row).map_err(|_| {
                GraphError::InvalidFormat(format!("{label} ID table row {row} exceeds u32"))
            })?;
            if let Some(first) = map.insert(id, row) {
                return Err(GraphError::InvalidFormat(format!(
                    "duplicate stable {label} ID {id:016x} at rows {first} and {row}"
                )));
            }
        }
        Ok(Self {
            map,
            _phantom: std::marker::PhantomData,
        })
    }

    /// Look up internal index by ID.
    #[inline]
    pub fn get_raw(&self, id: u64) -> Option<u32> {
        self.map.get(&id).copied()
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// Check if empty.
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

impl IdMap<VertexId> {
    /// Map each stable vertex ID in `vertices/ids.bin` order to its row.
    pub fn from_ids(ids: &[u64]) -> Result<Self> {
        Self::from_ids_labeled(ids, "vertex")
    }

    /// Look up internal index by VertexId.
    #[inline]
    pub fn get(&self, id: VertexId) -> Option<u32> {
        self.get_raw(id.raw())
    }
}

impl IdMap<EdgeId> {
    /// Map each stable edge ID in `edges/ids.bin` order to its row.
    pub fn from_ids(ids: &[u64]) -> Result<Self> {
        Self::from_ids_labeled(ids, "edge")
    }

    /// Look up internal index by EdgeId.
    #[inline]
    pub fn get(&self, id: EdgeId) -> Option<u32> {
        self.get_raw(id.raw())
    }
}

/// Directories of the current GraphIR version (RT-ARCH-779).
///
/// fabric-graph owns this registry: it lists exactly what the current writer
/// and the bound evidence writers produce, so tools that replace or audit a
/// graph directory fail closed on anything else.
pub const GRAPH_FORMAT_DIRECTORIES: &[&str] = &["vertices", "edges", "topology", "identity"];

/// Files of the current GraphIR version, relative to the graph directory.
pub const GRAPH_FORMAT_FILES: &[&str] = &[
    "meta.json",
    "vertices/ids.bin",
    "vertices/paths.txt",
    "vertices/kinds.bin",
    "edges/ids.bin",
    "edges/endpoints.bin",
    "edges/cable_attrs.bin",
    "edges/relations.bin",
    "edges/logical_names.txt",
    "edges/cable_ids.bin",
    "edges/cable_names.txt",
    "edges/cable_public_flags.bin",
    "edges/cable_segment_members.bin",
    "topology/forward.offsets",
    "topology/forward.neighbors",
    "topology/forward.edge_idx",
    "identity/kinds.json",
    "identity/hierarchy.bin",
    "identity/hierarchy_labels.txt",
    "identity/logical_plane_ordinals.bin",
    "identity/switch_tier_ordinals.bin",
    "identity/switch_tier_roles.bin",
    "identity/switch_tier_names.txt",
    "identity/connector_profiles.json",
    "identity/connector_catalog.json",
    "identity/connector_face_profiles.bin",
    "identity/connector_face_ports.bin",
    "identity/vertex_parents.bin",
    "identity/containment_offsets.bin",
    "identity/containment_members.bin",
    "identity/reachability_header.bin",
    "identity/reachability_offsets.bin",
    "identity/reachability_members.bin",
    "identity/vertex_domains.bin",
];

/// Whether `relative_path` (relative to a graph directory) is a directory
/// or file of the current GraphIR version.
pub fn is_graph_format_entry(relative_path: &Path) -> bool {
    relative_path.to_str().is_some_and(|path| {
        GRAPH_FORMAT_DIRECTORIES.contains(&path) || GRAPH_FORMAT_FILES.contains(&path)
    })
}

/// Load graph metadata from JSON file.
pub fn load_metadata(dir: &Path) -> Result<GraphMetadata> {
    let meta_path = dir.join("meta.json");
    let bytes = std::fs::read(&meta_path)
        .map_err(|e| GraphError::InvalidFormat(format!("Cannot open metadata: {}", e)))?;
    decode_metadata(&bytes)
}

pub(crate) fn load_metadata_snapshot(snapshot: &GraphArtifactSnapshot) -> Result<GraphMetadata> {
    let mut file = snapshot
        .open_file(Path::new("meta.json"))
        .map_err(|error| GraphError::InvalidFormat(format!("Cannot open metadata: {error}")))?;
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut file, &mut bytes)?;
    decode_metadata(&bytes)
}

/// Only the version is read before the strict decode, so another format is
/// reported as unsupported rather than as a field mismatch.
#[derive(serde::Deserialize)]
struct VersionProbe {
    version: u32,
}

fn decode_metadata(bytes: &[u8]) -> Result<GraphMetadata> {
    let probe: VersionProbe = serde_json::from_slice(bytes)?;
    admit_graph_format_version(probe.version).map_err(GraphError::InvalidFormat)?;
    Ok(serde_json::from_slice(bytes)?)
}

/// Accept only [`crate::identity::CURRENT_GRAPH_FORMAT_VERSION`]; any other value is rejected
/// with the common unsupported-format message.
pub(crate) fn admit_graph_format_version(found: u32) -> std::result::Result<(), String> {
    fabric_model::format_id::admit_format(
        "graph",
        &found.to_string(),
        &crate::identity::CURRENT_GRAPH_FORMAT_VERSION.to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::TempDir;

    #[test]
    fn test_mapped_array() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("test.bin");

        // Write some u64 values
        let mut file = File::create(&path).unwrap();
        for i in 0u64..10 {
            file.write_all(&i.to_le_bytes()).unwrap();
        }
        drop(file);

        // Read them back
        let arr: MappedArray<u64> = MappedArray::open(&path).unwrap();
        assert_eq!(arr.len(), 10);
        assert_eq!(arr.get(5), Some(&5u64));
    }
}

/// Kani bounded model checking harnesses for IdMap lookup correctness.
///
/// These harnesses prove that IdMap lookups are correct for all inputs
/// up to a bound. Compiled only under `cargo kani`.
#[cfg(kani)]
mod kani_proofs {
    use rustc_hash::FxHashMap;

    /// Prove that for an ID table of up to 8 rows, `IdMap::from_ids` either
    /// rejects the first repeated ID with its first and repeated rows, or
    /// maps every ID to its row and every other key to None, never panicking.
    ///
    /// Models `IdMap::from_ids_labeled` using `FxHashMap` directly.
    #[kani::proof]
    #[kani::unwind(10)]
    fn idmap_lookup_correct() {
        let n: usize = kani::any_where(|&n: &usize| n <= 8);
        // Small keys (0..=31) keep the state space tractable while still
        // exploring repeats and misses.
        let mut ids = [0u64; 8];
        for i in 0..8 {
            if i < n {
                ids[i] = kani::any_where(|&k: &u64| k <= 31);
            }
        }

        // Build the map (mirrors IdMap::from_ids_labeled).
        let mut map: FxHashMap<u64, u32> =
            FxHashMap::with_capacity_and_hasher(n, Default::default());
        let mut duplicate = None;
        for i in 0..8 {
            if i < n && duplicate.is_none() {
                if let Some(first) = map.insert(ids[i], i as u32) {
                    duplicate = Some((first as usize, i));
                }
            }
        }

        // The reported pair is the first repeat in row order.
        let mut expected = None;
        for j in 0..8 {
            for i in 0..8 {
                if expected.is_none() && i < j && j < n && ids[i] == ids[j] {
                    let earlier = (0..i).any(|k| ids[k] == ids[j]);
                    if !earlier {
                        expected = Some((i, j));
                    }
                }
            }
        }
        assert!(duplicate == expected, "from_ids must name the first repeat");

        if duplicate.is_none() {
            assert!(map.len() == n, "map must contain exactly n entries");
            let lookup_key: u64 = kani::any_where(|&k: &u64| k <= 31);
            let result = map.get(&lookup_key).copied();
            let mut found = false;
            for i in 0..8 {
                if i < n && ids[i] == lookup_key {
                    assert!(result == Some(i as u32), "lookup must return the row");
                    found = true;
                }
            }
            if !found {
                assert!(result.is_none(), "lookup of absent key must return None");
            }
        }
    }
}
