//! Bidirectional index for the physical fiber model.
//!
//! Enables O(1) lookups in any direction through the hierarchy:
//! - Strand → Connectors → Cable → Bundle
//! - Connector → Strands (by position) → Cable
//! - Cable → Connectors → Strands → Bundle
//! - Bundle → Cables → Connectors → Strands

use std::collections::HashSet;
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;

use bytemuck::{cast_slice, Pod};
use memmap2::Mmap;
use roaring::RoaringBitmap;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

use crate::error::{GraphError, PhysicalIdentityKind, Result};
use crate::physical::*;
use crate::GraphArtifactSnapshot;

const CURRENT_PHYSICAL_FORMAT_VERSION: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PhysicalMetadata {
    format_version: u32,
    physical_id_derivation_version: u32,
    #[serde(rename = "positions")]
    strands: u64,
    connectors: u64,
    cables: u64,
    bundles: u64,
}

impl PhysicalMetadata {
    /// Accept only the one physical index format and ID derivation; any other value is rejected
    /// with the common unsupported-format message.
    fn admit(&self) -> Result<()> {
        fabric_model::format_id::admit_format(
            "physical index",
            &self.format_version.to_string(),
            &CURRENT_PHYSICAL_FORMAT_VERSION.to_string(),
        )
        .map_err(GraphError::InvalidFormat)?;
        fabric_model::format_id::admit_format(
            "physical ID derivation",
            &self.physical_id_derivation_version.to_string(),
            &PHYSICAL_ID_DERIVATION_VERSION.to_string(),
        )
        .map_err(GraphError::InvalidFormat)
    }
}

/// Complete physical topology index with bidirectional lookups.
pub struct PhysicalIndex {
    // Rows remain mmap-backed.
    strands: PhysicalRows<PackedStrand>,
    connectors: PhysicalRows<PackedConnector>,
    cables: PhysicalRows<PackedCable>,
    bundles: PhysicalRows<PackedBundle>,

    // === Name lookups ===
    connector_names: Vec<String>,
    cable_names: Vec<String>,
    bundle_names: Vec<String>,
    connector_id_to_idx: FxHashMap<u64, usize>,
    cable_id_to_idx: FxHashMap<u64, usize>,
    bundle_id_to_idx: FxHashMap<u64, usize>,

    // === Forward indexes (parent → children) ===
    /// Connector ID → strand indices at each position
    connector_strands: FxHashMap<u64, Vec<Option<u32>>>,
    /// Cable ID → connector IDs (a, b)
    cable_connectors: FxHashMap<u64, (u64, u64)>,
    /// Cable ID → strand indices
    cable_to_strands: FxHashMap<u64, Vec<u32>>,
    /// Bundle ID → cable IDs
    bundle_cables: FxHashMap<u64, Vec<u64>>,

    // === Reverse indexes (child → parent) ===
    /// Strand index → cable ID
    strand_to_cable: Vec<u64>,
    /// Connector ID → cable IDs (a connector may appear in multiple cables, e.g. patch panels)
    connector_to_cable: FxHashMap<u64, Vec<u64>>,
    /// Cable ID → bundle ID (0 = no bundle)
    cable_to_bundle: FxHashMap<u64, u64>,
}

struct MmapArray<T> {
    mmap: Option<Mmap>,
    _phantom: std::marker::PhantomData<T>,
}

impl<T: bytemuck::Pod> MmapArray<T> {
    fn open(path: &Path) -> Result<Self> {
        let file = File::open(path)?;
        Self::from_file(file, path)
    }

    fn open_snapshot(snapshot: &GraphArtifactSnapshot, path: &Path) -> Result<Self> {
        Self::from_file(snapshot.open_file(path)?, path)
    }

    fn from_file(file: File, path: &Path) -> Result<Self> {
        let len = file.metadata()?.len() as usize;
        let element_size = std::mem::size_of::<T>();
        if element_size == 0 || len % element_size != 0 {
            return Err(GraphError::InvalidFormat(format!(
                "physical table '{}' byte length {len} is not a multiple of row size {element_size}",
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

    fn as_slice(&self) -> &[T] {
        self.mmap.as_deref().map(cast_slice).unwrap_or_default()
    }
}

enum PhysicalRows<T> {
    Current(MmapArray<T>),
}

impl<T: Pod> PhysicalRows<T> {
    fn as_slice(&self) -> &[T] {
        match self {
            Self::Current(rows) => rows.as_slice(),
        }
    }

    fn get(&self, index: usize) -> Option<&T> {
        self.as_slice().get(index)
    }

    fn len(&self) -> usize {
        self.as_slice().len()
    }
}

impl PhysicalIndex {
    pub fn position_count(&self) -> usize {
        self.strand_count()
    }
    pub fn cable_positions(&self, id: CableId) -> Vec<u32> {
        self.cable_strands(id)
    }

    /// Load a current physical index. Metadata selects the exact row format;
    /// the reader never guesses from file sizes.
    pub fn open(dir: &Path) -> Result<Self> {
        let metadata: PhysicalMetadata =
            serde_json::from_reader(File::open(dir.join("meta.json"))?)?;
        metadata.admit()?;

        let strands = PhysicalRows::Current(MmapArray::open(&dir.join("positions.bin"))?);
        let connectors = PhysicalRows::Current(MmapArray::open(&dir.join("connectors.bin"))?);
        let cables = PhysicalRows::Current(MmapArray::open(&dir.join("cables.bin"))?);
        let bundles = PhysicalRows::Current(MmapArray::open(&dir.join("bundles.bin"))?);
        let connector_names = read_lines(&dir.join("connector_names.txt"))?;
        let cable_names = read_lines(&dir.join("cable_names.txt"))?;
        let bundle_names = read_lines(&dir.join("bundle_names.txt"))?;

        for (label, actual, expected) in [
            ("strands", strands.len(), metadata.strands),
            ("connectors", connectors.len(), metadata.connectors),
            ("cables", cables.len(), metadata.cables),
            ("bundles", bundles.len(), metadata.bundles),
        ] {
            if actual as u64 != expected {
                return Err(GraphError::InvalidFormat(format!(
                    "physical metadata declares {expected} {label}, found {actual} rows"
                )));
            }
        }

        Self::from_rows(
            strands,
            connectors,
            cables,
            bundles,
            connector_names,
            cable_names,
            bundle_names,
        )
    }

    pub(crate) fn open_snapshot(
        snapshot: &GraphArtifactSnapshot,
        relative_dir: &Path,
    ) -> Result<Self> {
        let metadata: PhysicalMetadata =
            serde_json::from_reader(snapshot.open_file(relative_dir.join("meta.json"))?)?;
        metadata.admit()?;

        let strands = PhysicalRows::Current(MmapArray::open_snapshot(
            snapshot,
            &relative_dir.join("positions.bin"),
        )?);
        let connectors = PhysicalRows::Current(MmapArray::open_snapshot(
            snapshot,
            &relative_dir.join("connectors.bin"),
        )?);
        let cables = PhysicalRows::Current(MmapArray::open_snapshot(
            snapshot,
            &relative_dir.join("cables.bin"),
        )?);
        let bundles = PhysicalRows::Current(MmapArray::open_snapshot(
            snapshot,
            &relative_dir.join("bundles.bin"),
        )?);
        let connector_names =
            read_lines_snapshot(snapshot, &relative_dir.join("connector_names.txt"))?;
        let cable_names = read_lines_snapshot(snapshot, &relative_dir.join("cable_names.txt"))?;
        let bundle_names = read_lines_snapshot(snapshot, &relative_dir.join("bundle_names.txt"))?;

        for (label, actual, expected) in [
            ("strands", strands.len(), metadata.strands),
            ("connectors", connectors.len(), metadata.connectors),
            ("cables", cables.len(), metadata.cables),
            ("bundles", bundles.len(), metadata.bundles),
        ] {
            if actual as u64 != expected {
                return Err(GraphError::InvalidFormat(format!(
                    "physical metadata declares {expected} {label}, found {actual} rows"
                )));
            }
        }

        Self::from_rows(
            strands,
            connectors,
            cables,
            bundles,
            connector_names,
            cable_names,
            bundle_names,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn from_rows(
        strands: PhysicalRows<PackedStrand>,
        connectors: PhysicalRows<PackedConnector>,
        cables: PhysicalRows<PackedCable>,
        bundles: PhysicalRows<PackedBundle>,
        connector_names: Vec<String>,
        cable_names: Vec<String>,
        bundle_names: Vec<String>,
    ) -> Result<Self> {
        let connector_ids = connectors
            .as_slice()
            .iter()
            .map(|row| row.id)
            .collect::<Vec<_>>();
        let cable_ids = cables
            .as_slice()
            .iter()
            .map(|row| row.id)
            .collect::<Vec<_>>();
        let bundle_ids = bundles
            .as_slice()
            .iter()
            .map(|row| row.id)
            .collect::<Vec<_>>();
        let connector_id_to_idx = validate_identity_rows(
            PhysicalIdentityKind::Connector,
            &connector_names,
            &connector_ids,
        )?;
        let cable_id_to_idx =
            validate_identity_rows(PhysicalIdentityKind::Cable, &cable_names, &cable_ids)?;
        let bundle_id_to_idx =
            validate_identity_rows(PhysicalIdentityKind::Bundle, &bundle_names, &bundle_ids)?;
        for bundle in bundles.as_slice() {
            if bundle.bundle_type > 4 {
                return Err(GraphError::InvalidFormat(format!(
                    "bundle {:016x} has unknown bundle type {}",
                    bundle.id, bundle.bundle_type
                )));
            }
        }

        let mut connector_strands: FxHashMap<u64, Vec<Option<u32>>> = FxHashMap::default();
        let mut strand_to_cable: Vec<u64> = vec![0; strands.len()];
        let mut connector_to_cable: FxHashMap<u64, Vec<u64>> = FxHashMap::default();
        let mut cable_connectors: FxHashMap<u64, (u64, u64)> = FxHashMap::default();
        let mut cable_to_strands: FxHashMap<u64, Vec<u32>> = FxHashMap::default();
        let mut cable_to_bundle: FxHashMap<u64, u64> = FxHashMap::default();
        let mut bundle_cables: FxHashMap<u64, Vec<u64>> = FxHashMap::default();
        let mut strand_id_witnesses = FxHashMap::<u64, String>::default();
        let mut cable_positions = HashSet::<(u64, u16)>::new();

        for connector in connectors.as_slice() {
            let capacity = connector.connector_type as usize;
            if capacity == 0 {
                return Err(GraphError::InvalidFormat(format!(
                    "connector {:016x} has zero capacity",
                    connector.id
                )));
            }
            connector_strands.insert(connector.id, vec![None; capacity]);
        }

        for cable in cables.as_slice() {
            if cable.medium().is_none() {
                return Err(GraphError::InvalidFormat(
                    "invalid cable medium or reserved bytes".into(),
                ));
            }
        }
        for (strand_idx, strand) in strands.as_slice().iter().enumerate() {
            let ordinal = u32::try_from(strand_idx).map_err(|_| {
                GraphError::InvalidFormat("physical strand count exceeds u32 ordinals".into())
            })?;
            if StrandStatus::from_u8(strand.status).is_none() {
                return Err(GraphError::InvalidFormat(format!(
                    "strand {ordinal} has unknown status {}",
                    strand.status
                )));
            }
            if !cable_id_to_idx.contains_key(&strand.cable_id) {
                return Err(GraphError::InvalidFormat(format!(
                    "strand {ordinal} references unknown cable {:016x}",
                    strand.cable_id
                )));
            }
            for connector in [strand.end_a_connector, strand.end_b_connector] {
                if !connector_id_to_idx.contains_key(&connector) {
                    return Err(GraphError::InvalidFormat(format!(
                        "strand {ordinal} references unknown connector {connector:016x}"
                    )));
                }
            }
            {
                let cable = &cables.as_slice()[cable_id_to_idx[&strand.cable_id]];
                let endpoints_match = (strand.end_a_connector == cable.connector_a
                    && strand.end_b_connector == cable.connector_b)
                    || (strand.end_a_connector == cable.connector_b
                        && strand.end_b_connector == cable.connector_a);
                if !endpoints_match {
                    return Err(GraphError::InvalidFormat(format!(
                        "strand {ordinal} endpoints contradict cable {:016x}",
                        strand.cable_id
                    )));
                }
                if strand.length_nm != cable.length_nm {
                    return Err(GraphError::InvalidFormat(format!(
                        "strand {ordinal} length {}cm contradicts cable {:016x} length {}cm",
                        strand.length_nm, strand.cable_id, cable.length_nm
                    )));
                }
            }
            if !cable_positions.insert((strand.cable_id, strand.position_in_cable)) {
                return Err(GraphError::DuplicatePhysicalDeclaration {
                    kind: PhysicalIdentityKind::Strand,
                    name: format!(
                        "cable {:016x} position {}",
                        strand.cable_id, strand.position_in_cable
                    ),
                });
            }
            let witness = {
                let cable_name = &cable_names[cable_id_to_idx[&strand.cable_id]];
                let witness = format!("{cable_name}#{}", strand.position_in_cable);
                let expected =
                    StrandId::from_cable_position(cable_name, strand.position_in_cable).raw();
                if expected != strand.id {
                    return Err(GraphError::PhysicalIdentityMismatch {
                        kind: PhysicalIdentityKind::Strand,
                        name: witness,
                        expected,
                        actual: strand.id,
                    });
                }
                format!("{cable_name}#{}", strand.position_in_cable)
            };
            if let Some(existing_witness) = strand_id_witnesses.insert(strand.id, witness.clone()) {
                return Err(GraphError::PhysicalIdentityCollision {
                    kind: PhysicalIdentityKind::Strand,
                    id: strand.id,
                    existing_name: existing_witness,
                    conflicting_name: witness,
                });
            }
            strand_to_cable[strand_idx] = strand.cable_id;
            cable_to_strands
                .entry(strand.cable_id)
                .or_default()
                .push(ordinal);
            assign_connector_position(
                &mut connector_strands,
                strand.end_a_connector,
                strand.end_a_position,
                ordinal,
            )?;
            assign_connector_position(
                &mut connector_strands,
                strand.end_b_connector,
                strand.end_b_position,
                ordinal,
            )?;
        }

        {
            for connector in connectors.as_slice() {
                let positions = &connector_strands[&connector.id];
                let strand_indices = positions
                    .iter()
                    .filter_map(|entry| *entry)
                    .collect::<Vec<_>>();
                let actual_count = u32::try_from(strand_indices.len()).map_err(|_| {
                    GraphError::InvalidFormat(format!(
                        "connector {:016x} occupancy exceeds u32",
                        connector.id
                    ))
                })?;
                let actual_start = strand_indices.iter().copied().min().unwrap_or(0);
                if u32::from(connector.occupied) != actual_count
                    || connector.strand_count != actual_count
                    || connector.strand_start != actual_start
                {
                    return Err(GraphError::InvalidFormat(format!(
                        "connector {:016x} summary ({}/{}/{}) contradicts exact strand occupancy ({actual_count}/{actual_count}/{actual_start})",
                        connector.id,
                        connector.occupied,
                        connector.strand_count,
                        connector.strand_start
                    )));
                }
            }
        }

        for cable in cables.as_slice() {
            if !connector_id_to_idx.contains_key(&cable.connector_a)
                || !connector_id_to_idx.contains_key(&cable.connector_b)
            {
                return Err(GraphError::InvalidFormat(format!(
                    "cable {:016x} references an unknown connector",
                    cable.id
                )));
            }
            if cable.has_bundle > 1 {
                return Err(GraphError::InvalidFormat(format!(
                    "cable {:016x} has invalid bundle-presence flag {}",
                    cable.id, cable.has_bundle
                )));
            }
            if cable.has_bundle == 1 && !bundle_id_to_idx.contains_key(&cable.bundle_id) {
                return Err(GraphError::InvalidFormat(format!(
                    "cable {:016x} references unknown bundle {:016x}",
                    cable.id, cable.bundle_id
                )));
            }
            {
                let strand_indices = cable_to_strands
                    .get(&cable.id)
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let actual_count = u16::try_from(strand_indices.len()).map_err(|_| {
                    GraphError::InvalidFormat(format!(
                        "cable {:016x} strand count exceeds u16",
                        cable.id
                    ))
                })?;
                let actual_start = strand_indices.iter().copied().min().unwrap_or(0);
                if cable.strand_count != actual_count || cable.strand_start != actual_start {
                    return Err(GraphError::InvalidFormat(format!(
                        "cable {:016x} summary ({}/{}) contradicts exact strand membership ({actual_count}/{actual_start})",
                        cable.id, cable.strand_count, cable.strand_start
                    )));
                }
            }
            cable_connectors.insert(cable.id, (cable.connector_a, cable.connector_b));
            connector_to_cable
                .entry(cable.connector_a)
                .or_default()
                .push(cable.id);
            connector_to_cable
                .entry(cable.connector_b)
                .or_default()
                .push(cable.id);
            if cable.has_bundle == 1 {
                cable_to_bundle.insert(cable.id, cable.bundle_id);
                bundle_cables
                    .entry(cable.bundle_id)
                    .or_default()
                    .push(cable.id);
            }
        }

        Ok(Self {
            strands,
            connectors,
            cables,
            bundles,
            connector_names,
            cable_names,
            bundle_names,
            connector_id_to_idx,
            cable_id_to_idx,
            bundle_id_to_idx,
            connector_strands,
            cable_connectors,
            cable_to_strands,
            bundle_cables,
            strand_to_cable,
            connector_to_cable,
            cable_to_bundle,
        })
    }

    // ========================================================================
    // Counts
    // ========================================================================

    pub fn strand_count(&self) -> usize {
        self.strands.len()
    }
    pub fn connector_count(&self) -> usize {
        self.connectors.len()
    }
    pub fn cable_count(&self) -> usize {
        self.cables.len()
    }
    pub fn bundle_count(&self) -> usize {
        self.bundles.len()
    }

    // ========================================================================
    // Strand queries (bottom of hierarchy)
    // ========================================================================

    /// Get strand by index.
    pub fn strand(&self, idx: u32) -> Option<&PackedStrand> {
        self.strands.get(idx as usize)
    }

    /// Get the stable strand identity by dense strand ordinal.
    pub fn strand_id(&self, idx: u32) -> Option<StrandId> {
        self.strand(idx).map(|strand| StrandId::from_raw(strand.id))
    }

    /// Get the connectors a strand terminates in.
    pub fn strand_connectors(&self, idx: u32) -> Option<(ConnectorId, ConnectorId)> {
        self.strand(idx).map(|s| {
            (
                ConnectorId::from_raw(s.end_a_connector),
                ConnectorId::from_raw(s.end_b_connector),
            )
        })
    }

    /// Get the cable a strand belongs to.
    pub fn strand_cable(&self, idx: u32) -> Option<CableId> {
        self.strand_to_cable
            .get(idx as usize)
            .map(|&id| CableId::from_raw(id))
    }

    /// Get the bundle a strand belongs to (via its cable).
    pub fn strand_bundle(&self, idx: u32) -> Option<BundleId> {
        let cable_id = self.strand_to_cable.get(idx as usize)?;
        self.cable_to_bundle
            .get(cable_id)
            .map(|&id| BundleId::from_raw(id))
    }

    /// Get strand status.
    pub fn strand_status(&self, idx: u32) -> Option<StrandStatus> {
        self.strand(idx)
            .and_then(|s| StrandStatus::from_u8(s.status))
    }

    // ========================================================================
    // Connector queries
    // ========================================================================

    /// Get connector by index.
    pub fn connector(&self, idx: usize) -> Option<&PackedConnector> {
        self.connectors.get(idx)
    }

    /// Get connector name.
    pub fn connector_name(&self, id: ConnectorId) -> Option<&str> {
        self.connector_id_to_idx
            .get(&id.raw())
            .copied()
            .and_then(|idx| self.connector_names.get(idx).map(|s| s.as_str()))
    }

    /// Get strand at a specific connector position.
    pub fn connector_strand_at(&self, id: ConnectorId, position: u8) -> Option<u32> {
        self.connector_strands
            .get(&id.raw())?
            .get(position as usize)?
            .as_ref()
            .copied()
    }

    /// Get all strands in a connector (as indices).
    pub fn connector_strands(&self, id: ConnectorId) -> Vec<u32> {
        self.connector_strands
            .get(&id.raw())
            .map(|positions| positions.iter().filter_map(|&p| p).collect())
            .unwrap_or_default()
    }

    /// Get the first cable this connector belongs to.
    /// If the connector appears in multiple cables (e.g. patch panel),
    /// use `connector_cables()` to get all of them.
    pub fn connector_cable(&self, id: ConnectorId) -> Option<CableId> {
        self.connector_to_cable
            .get(&id.raw())
            .and_then(|ids| ids.first())
            .map(|&id| CableId::from_raw(id))
    }

    /// Get all cables this connector belongs to.
    /// A connector may appear in multiple cables in patch panel scenarios.
    pub fn connector_cables(&self, id: ConnectorId) -> Vec<CableId> {
        self.connector_to_cable
            .get(&id.raw())
            .map(|ids| ids.iter().map(|&id| CableId::from_raw(id)).collect())
            .unwrap_or_default()
    }

    /// Get the peer connector (other end of same cable).
    /// If the connector appears in multiple cables, returns the peer
    /// from the first cable. Use `connector_peers()` for all peers.
    pub fn connector_peer(&self, id: ConnectorId) -> Option<ConnectorId> {
        let cable_ids = self.connector_to_cable.get(&id.raw())?;
        let cable_id = cable_ids.first()?;
        let (a, b) = self.cable_connectors.get(cable_id)?;
        if *a == id.raw() {
            Some(ConnectorId::from_raw(*b))
        } else {
            Some(ConnectorId::from_raw(*a))
        }
    }

    /// Get all peer connectors (other ends of all cables this connector belongs to).
    pub fn connector_peers(&self, id: ConnectorId) -> Vec<ConnectorId> {
        let cable_ids = match self.connector_to_cable.get(&id.raw()) {
            Some(ids) => ids,
            None => return Vec::new(),
        };
        cable_ids
            .iter()
            .filter_map(|cable_id| {
                let (a, b) = self.cable_connectors.get(cable_id)?;
                if *a == id.raw() {
                    Some(ConnectorId::from_raw(*b))
                } else {
                    Some(ConnectorId::from_raw(*a))
                }
            })
            .collect()
    }

    // ========================================================================
    // Cable queries
    // ========================================================================

    /// Get cable by index.
    pub fn cable(&self, idx: usize) -> Option<&PackedCable> {
        self.cables.get(idx)
    }

    /// Get cable name by ID.
    pub fn cable_name(&self, id: CableId) -> Option<&str> {
        self.cable_id_to_idx
            .get(&id.raw())
            .copied()
            .and_then(|idx| self.cable_names.get(idx).map(|s| s.as_str()))
    }

    /// Get both connectors of a cable.
    pub fn cable_connectors(&self, id: CableId) -> Option<(ConnectorId, ConnectorId)> {
        self.cable_connectors
            .get(&id.raw())
            .map(|(a, b)| (ConnectorId::from_raw(*a), ConnectorId::from_raw(*b)))
    }

    /// Get all strand indices in a cable.
    pub fn cable_strands(&self, id: CableId) -> Vec<u32> {
        let (_conn_a, _conn_b) = match self.cable_connectors(id) {
            Some(c) => c,
            None => return Vec::new(),
        };

        self.cable_to_strands
            .get(&id.raw())
            .cloned()
            .unwrap_or_default()
    }

    /// Get the bundle this cable belongs to.
    pub fn cable_bundle(&self, id: CableId) -> Option<BundleId> {
        self.cable_to_bundle
            .get(&id.raw())
            .map(|&id| BundleId::from_raw(id))
    }

    /// Iterate all cable IDs.
    pub fn cable_ids(&self) -> impl Iterator<Item = CableId> + '_ {
        self.cables
            .as_slice()
            .iter()
            .map(|c| CableId::from_raw(c.id))
    }

    // ========================================================================
    // Bundle queries
    // ========================================================================

    /// Get all cables in a bundle.
    pub fn bundle_cables(&self, id: BundleId) -> Vec<CableId> {
        self.bundle_cables
            .get(&id.raw())
            .map(|ids| ids.iter().map(|&id| CableId::from_raw(id)).collect())
            .unwrap_or_default()
    }

    /// Get all connectors in a bundle.
    pub fn bundle_connectors(&self, id: BundleId) -> Vec<ConnectorId> {
        self.bundle_cables(id)
            .into_iter()
            .flat_map(|cable_id| {
                self.cable_connectors(cable_id)
                    .map(|(a, b)| vec![a, b])
                    .unwrap_or_default()
            })
            .collect()
    }

    /// Get all strands in a bundle.
    pub fn bundle_strands(&self, id: BundleId) -> Vec<u32> {
        self.bundle_cables(id)
            .into_iter()
            .flat_map(|cable_id| self.cable_strands(cable_id))
            .collect()
    }

    /// Get bundle name.
    pub fn bundle_name(&self, id: BundleId) -> Option<&str> {
        self.bundle_id_to_idx
            .get(&id.raw())
            .and_then(|&idx| self.bundle_names.get(idx).map(String::as_str))
    }

    /// Iterate all bundle IDs.
    pub fn bundle_ids(&self) -> impl Iterator<Item = BundleId> + '_ {
        self.bundles
            .as_slice()
            .iter()
            .map(|row| BundleId::from_raw(row.id))
    }

    // ========================================================================
    // Impact Analysis
    // ========================================================================

    /// Analyze strand failure impact.
    pub fn analyze_strand_failure(&self, strand_idx: u32) -> Option<StrandFailureImpact> {
        let strand = self.strand(strand_idx)?;
        let cable_id = CableId::from_raw(self.strand_to_cable[strand_idx as usize]);
        let bundle_id = self.cable_bundle(cable_id);

        let sibling_strands: Vec<StrandId> = self
            .cable_strands(cable_id)
            .into_iter()
            .filter(|&idx| idx != strand_idx)
            .filter_map(|idx| self.strand(idx).map(|s| StrandId::from_raw(s.id)))
            .collect();

        let has_other_usable = self
            .cable_strands(cable_id)
            .into_iter()
            .filter(|&idx| idx != strand_idx)
            .any(|idx| self.strand_status(idx).map_or(false, |s| s.is_usable()));

        Some(StrandFailureImpact {
            strand_id: StrandId::from_raw(strand.id),
            affected_connectors: [
                ConnectorId::from_raw(strand.end_a_connector),
                ConnectorId::from_raw(strand.end_b_connector),
            ],
            affected_cable: cable_id,
            affected_bundle: bundle_id,
            sibling_strands,
            cable_fully_down: !has_other_usable,
        })
    }

    /// Analyze connector failure impact.
    pub fn analyze_connector_failure(&self, id: ConnectorId) -> Option<ConnectorFailureImpact> {
        let affected_strands: Vec<StrandId> = self
            .connector_strands(id)
            .into_iter()
            .filter_map(|idx| self.strand(idx).map(|s| StrandId::from_raw(s.id)))
            .collect();

        let mut affected_cables = std::collections::HashSet::new();
        let mut far_end_connectors = std::collections::HashSet::new();
        for strand_idx in self.connector_strands(id) {
            if let Some(cable_id) = self.strand_cable(strand_idx) {
                affected_cables.insert(cable_id);
                if let Some((a, b)) = self.cable_connectors(cable_id) {
                    let other = if a == id { b } else { a };
                    far_end_connectors.insert(other);
                }
            }
        }

        Some(ConnectorFailureImpact {
            connector_id: id,
            affected_strands,
            affected_cables: affected_cables.into_iter().collect(),
            far_end_connectors: far_end_connectors.into_iter().collect(),
        })
    }

    /// Analyze cable cut impact.
    pub fn analyze_cable_cut(&self, id: CableId) -> Option<CableCutImpact> {
        let (conn_a, conn_b) = self.cable_connectors(id)?;
        let bundle_id = self.cable_bundle(id);

        let affected_strands: Vec<StrandId> = self
            .cable_strands(id)
            .into_iter()
            .filter_map(|idx| self.strand(idx).map(|s| StrandId::from_raw(s.id)))
            .collect();

        let sibling_cables: Vec<CableId> = bundle_id
            .map(|bid| {
                self.bundle_cables(bid)
                    .into_iter()
                    .filter(|&c| c != id)
                    .collect()
            })
            .unwrap_or_default();

        Some(CableCutImpact {
            cable_id: id,
            severed_strands: affected_strands,
            disconnected_connectors: [conn_a, conn_b],
            affected_bundle: bundle_id,
            sibling_cables,
        })
    }

    /// Analyze bundle failure impact.
    pub fn analyze_bundle_failure(&self, id: BundleId) -> Option<BundleFailureImpact> {
        let cables = self.bundle_cables(id);
        if cables.is_empty() {
            return None;
        }

        let connectors = self.bundle_connectors(id);
        let strands: Vec<StrandId> = self
            .bundle_strands(id)
            .into_iter()
            .filter_map(|idx| self.strand(idx).map(|s| StrandId::from_raw(s.id)))
            .collect();

        Some(BundleFailureImpact {
            bundle_id: id,
            severed_cables: cables,
            affected_connectors: connectors,
            severed_strands: strands,
        })
    }

    // ========================================================================
    // Failure Sets (for graph analysis)
    // ========================================================================

    /// Create bitmap of strands affected by a connector failure.
    pub fn connector_failure_set(&self, id: ConnectorId) -> RoaringBitmap {
        self.connector_strands(id).into_iter().collect()
    }

    /// Create bitmap of strands affected by a cable cut.
    pub fn cable_failure_set(&self, id: CableId) -> RoaringBitmap {
        self.cable_strands(id).into_iter().collect()
    }

    /// Create bitmap of strands affected by a bundle failure.
    pub fn bundle_failure_set(&self, id: BundleId) -> RoaringBitmap {
        self.bundle_strands(id).into_iter().collect()
    }
}

fn read_lines(path: &Path) -> Result<Vec<String>> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let file = BufReader::new(File::open(path)?);
    file.lines()
        .collect::<std::io::Result<Vec<String>>>()
        .map_err(Into::into)
}

fn read_lines_snapshot(
    snapshot: &GraphArtifactSnapshot,
    relative_path: &Path,
) -> Result<Vec<String>> {
    if !snapshot.contains_file(relative_path) {
        return Ok(Vec::new());
    }
    BufReader::new(snapshot.open_file(relative_path)?)
        .lines()
        .collect::<std::io::Result<Vec<String>>>()
        .map_err(Into::into)
}

fn validate_identity_rows(
    kind: PhysicalIdentityKind,
    names: &[String],
    ids: &[u64],
) -> Result<FxHashMap<u64, usize>> {
    if names.len() != ids.len() {
        return Err(GraphError::InvalidFormat(format!(
            "physical {kind} table has {} IDs but {} canonical names",
            ids.len(),
            names.len()
        )));
    }

    let mut seen_names = HashSet::with_capacity(names.len());
    let mut seen_ids = FxHashMap::<u64, &str>::default();
    let mut id_to_idx = FxHashMap::default();
    for (index, (name, &id)) in names.iter().zip(ids).enumerate() {
        if name.is_empty() || name.contains(['\n', '\r']) {
            return Err(GraphError::InvalidFormat(format!(
                "physical {kind} row {index} has an empty or multiline canonical identity"
            )));
        }
        if !seen_names.insert(name.as_str()) {
            return Err(GraphError::DuplicatePhysicalDeclaration {
                kind,
                name: name.clone(),
            });
        }
        if let Some(existing_name) = seen_ids.insert(id, name) {
            return Err(GraphError::PhysicalIdentityCollision {
                kind,
                id,
                existing_name: existing_name.to_string(),
                conflicting_name: name.clone(),
            });
        }

        let expected = match kind {
            PhysicalIdentityKind::Strand => {
                return Err(GraphError::InvalidFormat(
                    "strand identity requires cable and position facts".into(),
                ))
            }
            PhysicalIdentityKind::Cable => CableId::from_name(name).raw(),
            PhysicalIdentityKind::Connector => ConnectorId::from_name(name).raw(),
            PhysicalIdentityKind::Bundle => BundleId::from_name(name).raw(),
            PhysicalIdentityKind::Vertex => crate::ids::VertexId::from_path(name).raw(),
        };
        if expected != id {
            return Err(GraphError::PhysicalIdentityMismatch {
                kind,
                name: name.clone(),
                expected,
                actual: id,
            });
        }
        id_to_idx.insert(id, index);
    }
    Ok(id_to_idx)
}

fn assign_connector_position(
    connector_strands: &mut FxHashMap<u64, Vec<Option<u32>>>,
    connector_id: u64,
    position: u8,
    strand_ordinal: u32,
) -> Result<()> {
    let positions = connector_strands.get_mut(&connector_id).ok_or_else(|| {
        GraphError::InvalidFormat(format!(
            "strand {strand_ordinal} references unknown connector {connector_id:016x}"
        ))
    })?;
    let capacity = positions.len();
    let slot = positions.get_mut(position as usize).ok_or_else(|| {
        GraphError::InvalidFormat(format!(
            "strand {strand_ordinal} position {position} exceeds connector {connector_id:016x} capacity {}",
            capacity
        ))
    })?;
    if let Some(existing) = slot {
        return Err(GraphError::InvalidFormat(format!(
            "connector {connector_id:016x} position {position} is occupied by strands {existing} and {strand_ordinal}"
        )));
    }
    *slot = Some(strand_ordinal);
    Ok(())
}

#[cfg(test)]
fn decode_pod_rows<T: Pod + Copy>(bytes: &[u8], path: &Path) -> Result<Vec<T>> {
    let row_size = std::mem::size_of::<T>();
    if row_size == 0 || bytes.len() % row_size != 0 {
        return Err(GraphError::InvalidFormat(format!(
            "physical table '{}' byte length {} is not a multiple of row size {row_size}",
            path.display(),
            bytes.len()
        )));
    }
    Ok(bytes
        .chunks_exact(row_size)
        .map(bytemuck::pod_read_unaligned)
        .collect())
}

fn current_physical_id_from_name(kind: PhysicalIdentityKind, name: &str) -> u64 {
    match kind {
        PhysicalIdentityKind::Strand => {
            unreachable!("strand identity requires cable and position facts")
        }
        PhysicalIdentityKind::Cable => CableId::from_name(name).raw(),
        PhysicalIdentityKind::Connector => ConnectorId::from_name(name).raw(),
        PhysicalIdentityKind::Bundle => BundleId::from_name(name).raw(),
        PhysicalIdentityKind::Vertex => crate::ids::VertexId::from_path(name).raw(),
    }
}

fn validate_builder_name(kind: PhysicalIdentityKind, name: &str) -> Result<()> {
    if name.is_empty() || name.contains(['\n', '\r']) {
        return Err(GraphError::BuilderError(format!(
            "canonical {kind} identity must be non-empty and single-line"
        )));
    }
    Ok(())
}

fn identity_collision(
    kind: PhysicalIdentityKind,
    id: u64,
    existing_name: &str,
    conflicting_name: &str,
) -> GraphError {
    GraphError::PhysicalIdentityCollision {
        kind,
        id,
        existing_name: existing_name.to_string(),
        conflicting_name: conflicting_name.to_string(),
    }
}

fn duplicate_declaration(kind: PhysicalIdentityKind, name: &str) -> GraphError {
    GraphError::DuplicatePhysicalDeclaration {
        kind,
        name: name.to_string(),
    }
}

fn bundle_type_code(bundle_type: BundleType) -> u8 {
    match bundle_type {
        BundleType::Conduit => 0,
        BundleType::CableTray => 1,
        BundleType::Pathway => 2,
        BundleType::Logical => 3,
        BundleType::RedundancyGroup => 4,
    }
}

// ============================================================================
// Builder
// ============================================================================

/// Builder for constructing the physical index during graph generation.
pub struct PhysicalIndexBuilder {
    strands: Vec<PackedStrand>,
    connectors: Vec<PackedConnector>,
    cables: Vec<PackedCable>,
    bundles: Vec<(BundleId, String, BundleType)>,

    connector_names: Vec<String>,
    cable_names: Vec<String>,

    connector_id_to_idx: FxHashMap<u64, usize>,
    cable_id_to_idx: FxHashMap<u64, usize>,
    bundle_id_to_idx: FxHashMap<u64, usize>,
    strand_ids: FxHashMap<u64, String>,
    connector_positions: FxHashMap<(u64, u8), u32>,
    id_deriver: fn(PhysicalIdentityKind, &str) -> u64,
}

impl PhysicalIndexBuilder {
    pub fn set_cable_medium(
        &mut self,
        id: CableId,
        medium: crate::physical::CableMedium,
    ) -> Result<()> {
        let index = *self
            .cable_id_to_idx
            .get(&id.raw())
            .ok_or_else(|| GraphError::InvalidFormat("unknown cable identity".into()))?;
        self.cables[index].medium = medium as u8;
        Ok(())
    }

    pub fn new() -> Self {
        Self {
            strands: Vec::new(),
            connectors: Vec::new(),
            cables: Vec::new(),
            bundles: Vec::new(),
            connector_names: Vec::new(),
            cable_names: Vec::new(),
            connector_id_to_idx: FxHashMap::default(),
            cable_id_to_idx: FxHashMap::default(),
            bundle_id_to_idx: FxHashMap::default(),
            strand_ids: FxHashMap::default(),
            connector_positions: FxHashMap::default(),
            id_deriver: current_physical_id_from_name,
        }
    }

    /// Register a bundle.
    pub fn add_bundle(&mut self, name: &str, bundle_type: BundleType) -> Result<BundleId> {
        validate_builder_name(PhysicalIdentityKind::Bundle, name)?;
        let raw = (self.id_deriver)(PhysicalIdentityKind::Bundle, name);
        if let Some(&index) = self.bundle_id_to_idx.get(&raw) {
            let (_, existing_name, existing_type) = &self.bundles[index];
            return Err(if existing_name != name {
                identity_collision(PhysicalIdentityKind::Bundle, raw, existing_name, name)
            } else if *existing_type != bundle_type {
                GraphError::ContradictoryPhysicalDeclaration {
                    kind: PhysicalIdentityKind::Bundle,
                    name: name.to_string(),
                    details: format!(
                        "bundle type changed from {existing_type:?} to {bundle_type:?}"
                    ),
                }
            } else {
                duplicate_declaration(PhysicalIdentityKind::Bundle, name)
            });
        }

        let id = BundleId::from_raw(raw);
        let index = self.bundles.len();
        self.bundles.push((id, name.to_string(), bundle_type));
        self.bundle_id_to_idx.insert(raw, index);
        Ok(id)
    }

    /// Register a connector.
    pub fn add_connector(
        &mut self,
        name: &str,
        connector_type: ConnectorType,
    ) -> Result<ConnectorId> {
        validate_builder_name(PhysicalIdentityKind::Connector, name)?;
        let raw = (self.id_deriver)(PhysicalIdentityKind::Connector, name);
        if let Some(&index) = self.connector_id_to_idx.get(&raw) {
            let existing_name = &self.connector_names[index];
            let existing_type = self.connectors[index].connector_type;
            return Err(if existing_name != name {
                identity_collision(PhysicalIdentityKind::Connector, raw, existing_name, name)
            } else if existing_type != connector_type.capacity() {
                GraphError::ContradictoryPhysicalDeclaration {
                    kind: PhysicalIdentityKind::Connector,
                    name: name.to_string(),
                    details: format!(
                        "connector capacity changed from {existing_type} to {}",
                        connector_type.capacity()
                    ),
                }
            } else {
                duplicate_declaration(PhysicalIdentityKind::Connector, name)
            });
        }

        let id = ConnectorId::from_raw(raw);
        let idx = self.connectors.len();
        self.connectors.push(PackedConnector {
            id: raw,
            connector_type: connector_type.capacity(),
            occupied: 0,
            _reserved: [0; 6],
            strand_start: 0,
            strand_count: 0,
        });
        self.connector_names.push(name.to_string());
        self.connector_id_to_idx.insert(raw, idx);
        Ok(id)
    }

    /// Register a cable.
    pub fn add_cable(
        &mut self,
        name: &str,
        connector_a: ConnectorId,
        connector_b: ConnectorId,
        bundle_id: Option<BundleId>,
    ) -> Result<CableId> {
        validate_builder_name(PhysicalIdentityKind::Cable, name)?;
        if !self.connector_id_to_idx.contains_key(&connector_a.raw())
            || !self.connector_id_to_idx.contains_key(&connector_b.raw())
        {
            return Err(GraphError::InvalidFormat(format!(
                "cable '{name}' references an unregistered connector"
            )));
        }
        if let Some(bundle_id) = bundle_id {
            if !self.bundle_id_to_idx.contains_key(&bundle_id.raw()) {
                return Err(GraphError::InvalidFormat(format!(
                    "cable '{name}' references unregistered bundle {bundle_id:?}"
                )));
            }
        }

        let raw = (self.id_deriver)(PhysicalIdentityKind::Cable, name);
        if let Some(&index) = self.cable_id_to_idx.get(&raw) {
            let existing_name = &self.cable_names[index];
            let existing = self.cables[index];
            let same_facts = existing.connector_a == connector_a.raw()
                && existing.connector_b == connector_b.raw()
                && existing.has_bundle == u8::from(bundle_id.is_some())
                && existing.bundle_id == bundle_id.map(BundleId::raw).unwrap_or(0);
            return Err(if existing_name != name {
                identity_collision(PhysicalIdentityKind::Cable, raw, existing_name, name)
            } else if !same_facts {
                GraphError::ContradictoryPhysicalDeclaration {
                    kind: PhysicalIdentityKind::Cable,
                    name: name.to_string(),
                    details: "connector or bundle facts changed".into(),
                }
            } else {
                duplicate_declaration(PhysicalIdentityKind::Cable, name)
            });
        }

        let id = CableId::from_raw(raw);
        let idx = self.cables.len();
        self.cables.push(PackedCable {
            id: raw,
            connector_a: connector_a.raw(),
            connector_b: connector_b.raw(),
            bundle_id: bundle_id.map(|b| b.raw()).unwrap_or(0),
            strand_start: 0,
            strand_count: 0,
            has_bundle: u8::from(bundle_id.is_some()),
            length_nm: 0,
            medium: crate::physical::CableMedium::Unknown as u8,
        });
        self.cable_names.push(name.to_string());
        self.cable_id_to_idx.insert(raw, idx);
        Ok(id)
    }

    /// Register continuity for one ordered physical position, independently of medium.
    pub fn add_position(
        &mut self,
        cable: CableId,
        position: u16,
        a: ConnectorId,
        a_position: u8,
        b: ConnectorId,
        b_position: u8,
        length_nm: u64,
    ) -> Result<u32> {
        self.add_strand(cable, position, a, a_position, b, b_position, length_nm)
    }

    /// Register a strand.
    pub fn add_strand(
        &mut self,
        cable_id: CableId,
        position_in_cable: u16,
        connector_a: ConnectorId,
        position_a: u8,
        connector_b: ConnectorId,
        position_b: u8,
        length_nm: u64,
    ) -> Result<u32> {
        let idx = u32::try_from(self.strands.len()).map_err(|_| {
            GraphError::BuilderError("physical strand count exceeds u32 ordinals".into())
        })?;
        let cable_idx = self
            .cable_id_to_idx
            .get(&cable_id.raw())
            .copied()
            .ok_or_else(|| GraphError::CableNotFound(format!("{cable_id:?}")))?;
        let cable_name = &self.cable_names[cable_idx];
        let id = StrandId::from_cable_position(cable_name, position_in_cable);
        let strand_witness = format!("{cable_name}#{position_in_cable}");
        if let Some(existing_witness) = self.strand_ids.get(&id.raw()) {
            return Err(if existing_witness == &strand_witness {
                duplicate_declaration(PhysicalIdentityKind::Strand, &strand_witness)
            } else {
                identity_collision(
                    PhysicalIdentityKind::Strand,
                    id.raw(),
                    existing_witness,
                    &strand_witness,
                )
            });
        }
        let cable = self.cables[cable_idx];
        let same_endpoints = (cable.connector_a == connector_a.raw()
            && cable.connector_b == connector_b.raw())
            || (cable.connector_a == connector_b.raw() && cable.connector_b == connector_a.raw());
        if !same_endpoints {
            return Err(GraphError::ContradictoryPhysicalDeclaration {
                kind: PhysicalIdentityKind::Cable,
                name: self.cable_names[cable_idx].clone(),
                details: "strand endpoints do not match cable connectors".into(),
            });
        }
        for (connector, position) in [(connector_a, position_a), (connector_b, position_b)] {
            let connector_idx = self
                .connector_id_to_idx
                .get(&connector.raw())
                .copied()
                .ok_or_else(|| {
                    GraphError::InvalidFormat(format!(
                        "strand {idx} references unregistered connector {connector:?}"
                    ))
                })?;
            let capacity = self.connectors[connector_idx].connector_type;
            if position >= capacity {
                return Err(GraphError::InvalidFormat(format!(
                    "strand {idx} position {position} exceeds connector {connector:?} capacity {capacity}"
                )));
            }
            if let Some(existing) = self.connector_positions.get(&(connector.raw(), position)) {
                return Err(GraphError::InvalidFormat(format!(
                    "connector {connector:?} position {position} is already occupied by strand {existing}"
                )));
            }
        }
        if cable.strand_count == u16::MAX {
            return Err(GraphError::BuilderError(format!(
                "cable '{}' exceeds u16 strand cardinality",
                self.cable_names[cable_idx]
            )));
        }
        if cable.strand_count != 0 && cable.length_nm != length_nm {
            return Err(GraphError::ContradictoryPhysicalDeclaration {
                kind: PhysicalIdentityKind::Cable,
                name: self.cable_names[cable_idx].clone(),
                details: format!(
                    "strand length changed from {}cm to {length_nm}cm",
                    cable.length_nm
                ),
            });
        }

        self.strands.push(PackedStrand {
            id: id.raw(),
            end_a_connector: connector_a.raw(),
            end_a_position: position_a,
            end_b_connector: connector_b.raw(),
            end_b_position: position_b,
            status: StrandStatus::Active as u8,
            _reserved: [0; 3],
            cable_id: cable_id.raw(),
            length_nm,
            position_in_cable,
        });
        self.strand_ids.insert(id.raw(), strand_witness);
        self.connector_positions
            .insert((connector_a.raw(), position_a), idx);
        self.connector_positions
            .insert((connector_b.raw(), position_b), idx);

        if let Some(&conn_idx) = self.connector_id_to_idx.get(&connector_a.raw()) {
            let conn = &mut self.connectors[conn_idx];
            if conn.strand_count == 0 {
                conn.strand_start = idx;
            }
            conn.strand_count = conn.strand_count.checked_add(1).ok_or_else(|| {
                GraphError::BuilderError("connector strand count overflow".into())
            })?;
            conn.occupied = conn.occupied.checked_add(1).ok_or_else(|| {
                GraphError::BuilderError("connector occupied count overflow".into())
            })?;
        }
        if let Some(&conn_idx) = self.connector_id_to_idx.get(&connector_b.raw()) {
            let conn = &mut self.connectors[conn_idx];
            if conn.strand_count == 0 {
                conn.strand_start = idx;
            }
            conn.strand_count = conn.strand_count.checked_add(1).ok_or_else(|| {
                GraphError::BuilderError("connector strand count overflow".into())
            })?;
            conn.occupied = conn.occupied.checked_add(1).ok_or_else(|| {
                GraphError::BuilderError("connector occupied count overflow".into())
            })?;
        }

        let cable = &mut self.cables[cable_idx];
        if cable.strand_count == 0 {
            cable.strand_start = idx;
            cable.length_nm = length_nm;
        }
        cable.strand_count += 1;
        Ok(idx)
    }

    /// Write to disk.
    pub fn write(&self, dir: &Path) -> Result<()> {
        std::fs::create_dir_all(dir)?;

        std::fs::write(
            dir.join("positions.bin"),
            cast_slice::<_, u8>(&self.strands),
        )?;
        std::fs::write(
            dir.join("connectors.bin"),
            cast_slice::<_, u8>(&self.connectors),
        )?;
        std::fs::write(dir.join("cables.bin"), cast_slice::<_, u8>(&self.cables))?;
        let bundle_rows = self
            .bundles
            .iter()
            .map(|(id, _, bundle_type)| PackedBundle {
                id: id.raw(),
                bundle_type: bundle_type_code(*bundle_type),
                _reserved: [0; 7],
            })
            .collect::<Vec<_>>();
        std::fs::write(dir.join("bundles.bin"), cast_slice::<_, u8>(&bundle_rows))?;

        let mut f = BufWriter::new(File::create(dir.join("connector_names.txt"))?);
        for name in &self.connector_names {
            writeln!(f, "{}", name)?;
        }

        let mut f = BufWriter::new(File::create(dir.join("cable_names.txt"))?);
        for name in &self.cable_names {
            writeln!(f, "{}", name)?;
        }

        let mut f = BufWriter::new(File::create(dir.join("bundle_names.txt"))?);
        for (_, name, _) in &self.bundles {
            writeln!(f, "{}", name)?;
        }

        let metadata = PhysicalMetadata {
            format_version: CURRENT_PHYSICAL_FORMAT_VERSION,
            physical_id_derivation_version: PHYSICAL_ID_DERIVATION_VERSION,
            strands: self.strands.len() as u64,
            connectors: self.connectors.len() as u64,
            cables: self.cables.len() as u64,
            bundles: self.bundles.len() as u64,
        };
        serde_json::to_writer_pretty(File::create(dir.join("meta.json"))?, &metadata)?;

        Ok(())
    }

    #[cfg(test)]
    fn set_test_id_deriver(&mut self, deriver: fn(PhysicalIdentityKind, &str) -> u64) {
        self.id_deriver = deriver;
    }
}

impl Default for PhysicalIndexBuilder {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_test_pod_rows<T: Pod + Copy>(path: &Path) -> Vec<T> {
        decode_pod_rows(&std::fs::read(path).unwrap(), path).unwrap()
    }

    fn forced_collision(_: PhysicalIdentityKind, _: &str) -> u64 {
        0xfeed_face
    }

    #[test]
    fn test_builder() {
        let mut builder = PhysicalIndexBuilder::new();

        let bundle_id = builder
            .add_bundle("conduit-1", BundleType::Conduit)
            .unwrap();
        let conn_a = builder
            .add_connector("conn-a", ConnectorType::Mpo12)
            .unwrap();
        let conn_b = builder
            .add_connector("conn-b", ConnectorType::Mpo12)
            .unwrap();
        let cable_id = builder
            .add_cable("cable-1", conn_a, conn_b, Some(bundle_id))
            .unwrap();

        // Add 12 strands (MPO-12)
        for i in 0..12 {
            builder
                .add_strand(cable_id, i.into(), conn_a, i, conn_b, i, 300)
                .unwrap();
        }

        assert_eq!(builder.strands.len(), 12);
        assert_eq!(builder.connectors.len(), 2);
        assert_eq!(builder.cables.len(), 1);
    }

    #[test]
    fn builder_reports_both_canonical_names_on_injected_collision() {
        let mut builder = PhysicalIndexBuilder::new();
        builder.set_test_id_deriver(forced_collision);
        builder
            .add_connector("opaque-a", ConnectorType::Mpo8)
            .unwrap();

        let error = builder
            .add_connector("opaque-b", ConnectorType::Mpo8)
            .unwrap_err();
        assert!(matches!(
            error,
            GraphError::PhysicalIdentityCollision {
                kind: PhysicalIdentityKind::Connector,
                id: 0xfeed_face,
                ref existing_name,
                ref conflicting_name,
            } if existing_name == "opaque-a" && conflicting_name == "opaque-b"
        ));
    }

    #[test]
    fn duplicate_and_contradictory_declarations_fail_closed() {
        let mut builder = PhysicalIndexBuilder::new();
        builder.add_bundle("bundle", BundleType::Conduit).unwrap();
        assert!(matches!(
            builder.add_bundle("bundle", BundleType::Conduit),
            Err(GraphError::DuplicatePhysicalDeclaration {
                kind: PhysicalIdentityKind::Bundle,
                ..
            })
        ));
        assert!(matches!(
            builder.add_bundle("bundle", BundleType::Pathway),
            Err(GraphError::ContradictoryPhysicalDeclaration {
                kind: PhysicalIdentityKind::Bundle,
                ..
            })
        ));

        builder
            .add_connector("connector", ConnectorType::Mpo8)
            .unwrap();
        assert!(matches!(
            builder.add_connector("connector", ConnectorType::Mpo12),
            Err(GraphError::ContradictoryPhysicalDeclaration {
                kind: PhysicalIdentityKind::Connector,
                ..
            })
        ));

        let left = builder
            .add_connector("left", ConnectorType::LcDuplex)
            .unwrap();
        let right = builder
            .add_connector("right", ConnectorType::LcDuplex)
            .unwrap();
        let cable = builder.add_cable("cable", left, right, None).unwrap();
        builder.add_strand(cable, 0, left, 0, right, 0, 0).unwrap();
        assert!(matches!(
            builder.add_strand(cable, 1, left, 1, right, 1, 100),
            Err(GraphError::ContradictoryPhysicalDeclaration {
                kind: PhysicalIdentityKind::Cable,
                ..
            })
        ));
    }

    #[test]
    fn the_physical_index_format_and_derivation_are_v1_and_any_other_is_rejected() {
        assert_eq!(CURRENT_PHYSICAL_FORMAT_VERSION, 1);
        assert_eq!(PHYSICAL_ID_DERIVATION_VERSION, 1);
        let dir = tempfile::TempDir::new().unwrap();
        PhysicalIndexBuilder::new().write(dir.path()).unwrap();
        PhysicalIndex::open(dir.path()).expect("v1 index is read");
        let path = dir.path().join("meta.json");
        let written: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(written["format_version"], 1);
        assert_eq!(written["physical_id_derivation_version"], 1);
        for (field, what) in [
            ("format_version", "physical index"),
            ("physical_id_derivation_version", "physical ID derivation"),
        ] {
            for other in [0, 2, 5] {
                let mut meta = written.clone();
                meta[field] = other.into();
                std::fs::write(&path, serde_json::to_vec(&meta).unwrap()).unwrap();
                let Err(GraphError::InvalidFormat(message)) = PhysicalIndex::open(dir.path())
                else {
                    panic!("accepted {field} {other}");
                };
                assert_eq!(
                    message,
                    format!("unsupported {what} format: found {other}, accepted 1")
                );
            }
        }
    }

    #[test]
    fn current_metadata_never_guesses_cable_rows_from_their_size() {
        let dir = tempfile::TempDir::new().unwrap();
        PhysicalIndexBuilder::new().write(dir.path()).unwrap();
        PhysicalIndex::open(dir.path()).unwrap();
        std::fs::write(dir.path().join("cables.bin"), [0u8; 24]).unwrap();
        let error = PhysicalIndex::open(dir.path())
            .err()
            .expect("a cable table of another row size must be rejected");
        assert!(
            error.to_string().contains("cables.bin") && error.to_string().contains("row size"),
            "{error}"
        );
    }

    #[test]
    fn current_reader_rejects_unknown_status_and_foreign_connector_refs() {
        fn written_index() -> tempfile::TempDir {
            let dir = tempfile::TempDir::new().unwrap();
            let mut builder = PhysicalIndexBuilder::new();
            let left = builder
                .add_connector("left", ConnectorType::LcDuplex)
                .unwrap();
            let right = builder
                .add_connector("right", ConnectorType::LcDuplex)
                .unwrap();
            builder
                .add_connector("spare", ConnectorType::LcDuplex)
                .unwrap();
            let cable = builder.add_cable("cable", left, right, None).unwrap();
            builder
                .add_strand(cable, 0, left, 0, right, 0, 100)
                .unwrap();
            builder.write(dir.path()).unwrap();
            dir
        }

        let status_dir = written_index();
        let mut rows = read_test_pod_rows::<PackedStrand>(&status_dir.path().join("positions.bin"));
        rows[0].status = 0xff;
        std::fs::write(
            status_dir.path().join("positions.bin"),
            cast_slice::<_, u8>(&rows),
        )
        .unwrap();
        assert!(matches!(
            PhysicalIndex::open(status_dir.path()),
            Err(GraphError::InvalidFormat(message)) if message.contains("unknown status")
        ));

        let foreign_dir = written_index();
        let mut rows =
            read_test_pod_rows::<PackedStrand>(&foreign_dir.path().join("positions.bin"));
        rows[0].end_a_connector = ConnectorId::from_name("foreign").raw();
        std::fs::write(
            foreign_dir.path().join("positions.bin"),
            cast_slice::<_, u8>(&rows),
        )
        .unwrap();
        assert!(matches!(
            PhysicalIndex::open(foreign_dir.path()),
            Err(GraphError::InvalidFormat(message)) if message.contains("unknown connector")
        ));

        let endpoint_dir = written_index();
        let mut rows =
            read_test_pod_rows::<PackedStrand>(&endpoint_dir.path().join("positions.bin"));
        rows[0].end_a_connector = ConnectorId::from_name("spare").raw();
        std::fs::write(
            endpoint_dir.path().join("positions.bin"),
            cast_slice::<_, u8>(&rows),
        )
        .unwrap();
        assert!(matches!(
            PhysicalIndex::open(endpoint_dir.path()),
            Err(GraphError::InvalidFormat(message)) if message.contains("endpoints contradict cable")
        ));

        let cable_summary_dir = written_index();
        let mut rows =
            read_test_pod_rows::<PackedCable>(&cable_summary_dir.path().join("cables.bin"));
        rows[0].strand_count = 2;
        std::fs::write(
            cable_summary_dir.path().join("cables.bin"),
            cast_slice::<_, u8>(&rows),
        )
        .unwrap();
        assert!(matches!(
            PhysicalIndex::open(cable_summary_dir.path()),
            Err(GraphError::InvalidFormat(message)) if message.contains("summary")
        ));

        let connector_summary_dir = written_index();
        let mut rows = read_test_pod_rows::<PackedConnector>(
            &connector_summary_dir.path().join("connectors.bin"),
        );
        rows[0].occupied = 0;
        std::fs::write(
            connector_summary_dir.path().join("connectors.bin"),
            cast_slice::<_, u8>(&rows),
        )
        .unwrap();
        assert!(matches!(
            PhysicalIndex::open(connector_summary_dir.path()),
            Err(GraphError::InvalidFormat(message)) if message.contains("summary")
        ));
    }
}
