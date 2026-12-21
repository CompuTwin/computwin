//! Connector active-pair profile evidence (RT-ARCH-089).
//!
//! GraphIR may carry one table per installed optic connector face:
//! the canonical connector profile identity, its exact active Tx/Rx pair
//! count, the owning cage capacity and the exact GraphIR port vertices the
//! face exposes. The table also retains the exact canonical connector-catalog
//! bytes whose `sha256` digest the resolved-expansion predecessor commits to,
//! so physical position capacity, active pairs and unused positions remain
//! independently checkable without consulting a process-default catalog.
//!
//! This module validates structure and internal consistency only. Authority
//! comes from the checked lowering in `fabric-trust`, which derives the rows
//! from a validated resolved expansion and binds them through the GraphIR
//! artifact digest. A graph without the table carries no lane evidence; exact
//! lane-count and lane-rate queries must report that evidence as unavailable.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Write;
use std::path::Path;

use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{GraphError, Result};
use crate::format::{IdMap, MappedArray};
use crate::ids::VertexId;
use crate::GraphArtifactSnapshot;

/// Exact schema identity of the connector profile evidence header.
pub const CONNECTOR_PROFILE_EVIDENCE_SCHEMA: &str =
    "computwin.graphir.connector-profile-evidence/v1";

/// Header file, relative to the graph directory.
pub const CONNECTOR_PROFILE_HEADER_FILE: &str = "identity/connector_profiles.json";
/// Exact canonical connector-catalog bytes, relative to the graph directory.
pub const CONNECTOR_CATALOG_FILE: &str = "identity/connector_catalog.json";
/// Per-face profile rows, relative to the graph directory.
pub const CONNECTOR_FACE_PROFILES_FILE: &str = "identity/connector_face_profiles.bin";
/// Per-face exposed port vertices, relative to the graph directory.
pub const CONNECTOR_FACE_PORTS_FILE: &str = "identity/connector_face_ports.bin";

/// Every file belonging to the connector profile evidence table.
pub const CONNECTOR_PROFILE_EVIDENCE_FILES: [&str; 4] = [
    CONNECTOR_PROFILE_HEADER_FILE,
    CONNECTOR_CATALOG_FILE,
    CONNECTOR_FACE_PROFILES_FILE,
    CONNECTOR_FACE_PORTS_FILE,
];

/// Small JSON header of the profile evidence table.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectorProfileEvidenceHeader {
    /// Exactly [`CONNECTOR_PROFILE_EVIDENCE_SCHEMA`].
    pub schema: String,
    /// `sha256:<hex>` of the exact bytes in [`CONNECTOR_CATALOG_FILE`].
    pub connector_catalog_digest: String,
    /// Strictly sorted canonical profile spellings referenced by rows.
    pub profiles: Vec<String>,
    /// Number of optic cages (dense ordinals `0..cage_count`).
    pub cage_count: u32,
    /// Number of rows in [`CONNECTOR_FACE_PROFILES_FILE`].
    pub face_count: u32,
    /// Number of vertex IDs in [`CONNECTOR_FACE_PORTS_FILE`].
    pub face_port_count: u32,
}

/// One installed optic connector face.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
#[repr(C)]
pub struct PackedConnectorFaceProfile {
    /// Dense cage ordinal; rows are sorted by `(cage, face_ordinal)`.
    pub cage: u32,
    /// Dense face ordinal within its cage.
    pub face_ordinal: u32,
    /// Index into [`ConnectorProfileEvidenceHeader::profiles`].
    pub profile: u32,
    /// Exact active Tx/Rx pair count of the face's canonical profile.
    pub active_pairs: u32,
    /// Exact optic cage capacity, constant across one cage's faces.
    pub cage_capacity_gbps: u32,
    /// CSR start into [`CONNECTOR_FACE_PORTS_FILE`].
    pub port_start: u32,
    /// Number of exposed ports: one (connector mode) or one per active pair.
    pub port_count: u32,
    /// Must be zero.
    pub reserved: u32,
}

/// Exact geometry of one canonical connector profile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectorProfileGeometry {
    /// Total physical strand/contact positions.
    pub position_count: u8,
    /// Ordered active `(tx, rx)` position pairs.
    pub active_pairs: Vec<(u8, u8)>,
    /// Ordered physical positions unused by the profile.
    pub unused_positions: Vec<u8>,
}

impl ConnectorProfileGeometry {
    /// Exact active Tx/Rx pair count.
    pub fn active_pair_count(&self) -> usize {
        self.active_pairs.len()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ActivePairWire {
    tx_position: u8,
    rx_position: u8,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfileWire {
    position_count: u8,
    active_pairs: Vec<ActivePairWire>,
    unused_positions: Vec<u8>,
}

fn invalid(message: impl Into<String>) -> GraphError {
    GraphError::InvalidFormat(format!("connector profile evidence: {}", message.into()))
}

/// `sha256:<hex>` digest of exact bytes, matching the trust digest spelling.
pub fn connector_catalog_bytes_digest(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(71);
    hex.push_str("sha256:");
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

fn parse_catalog(bytes: &[u8]) -> Result<BTreeMap<String, ConnectorProfileGeometry>> {
    let wire: BTreeMap<String, ProfileWire> = serde_json::from_slice(bytes)
        .map_err(|error| invalid(format!("connector catalog does not parse: {error}")))?;
    let mut catalog = BTreeMap::new();
    for (name, profile) in wire {
        if profile.position_count == 0 {
            return Err(invalid(format!(
                "profile '{name}' exposes no physical position"
            )));
        }
        let mut classified = vec![false; usize::from(profile.position_count)];
        let mut classify = |position: u8| -> Result<()> {
            let slot = classified.get_mut(usize::from(position)).ok_or_else(|| {
                invalid(format!(
                    "profile '{name}' position {position} exceeds capacity {}",
                    profile.position_count
                ))
            })?;
            if std::mem::replace(slot, true) {
                return Err(invalid(format!(
                    "profile '{name}' classifies position {position} more than once"
                )));
            }
            Ok(())
        };
        let mut active_pairs = Vec::with_capacity(profile.active_pairs.len());
        for pair in &profile.active_pairs {
            if pair.tx_position == pair.rx_position {
                return Err(invalid(format!(
                    "profile '{name}' pair uses position {} for both tx and rx",
                    pair.tx_position
                )));
            }
            classify(pair.tx_position)?;
            classify(pair.rx_position)?;
            active_pairs.push((pair.tx_position, pair.rx_position));
        }
        for &position in &profile.unused_positions {
            classify(position)?;
        }
        if let Some(position) = classified.iter().position(|seen| !seen) {
            return Err(invalid(format!(
                "profile '{name}' leaves position {position} unclassified"
            )));
        }
        catalog.insert(
            name,
            ConnectorProfileGeometry {
                position_count: profile.position_count,
                active_pairs,
                unused_positions: profile.unused_positions,
            },
        );
    }
    Ok(catalog)
}

/// Exact reduced per-pair lane rate in Gbps: `numerator / denominator`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ExactLaneRate {
    pub numerator: u64,
    pub denominator: u64,
}

impl ExactLaneRate {
    fn reduced(numerator: u64, denominator: u64) -> Option<Self> {
        if numerator == 0 || denominator == 0 {
            return None;
        }
        let (mut a, mut b) = (numerator, denominator);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        Some(Self {
            numerator: numerator / a,
            denominator: denominator / a,
        })
    }
}

/// Borrowed view of one installed optic connector face.
#[derive(Clone, Copy, Debug)]
pub struct ConnectorFaceProfileRef<'a> {
    pub cage: u32,
    pub face_ordinal: u32,
    pub profile: &'a str,
    pub geometry: &'a ConnectorProfileGeometry,
    pub active_pairs: u32,
    pub cage_capacity_gbps: u32,
    ports: &'a [u64],
}

impl<'a> ConnectorFaceProfileRef<'a> {
    /// Exact GraphIR port vertices exposed by this face.
    pub fn ports(self) -> impl Iterator<Item = VertexId> + 'a {
        self.ports.iter().map(|raw| VertexId::from_raw(*raw))
    }
}

/// Validated, memory-mapped connector profile evidence of one graph.
pub struct ConnectorProfileEvidence {
    header: ConnectorProfileEvidenceHeader,
    catalog: BTreeMap<String, ConnectorProfileGeometry>,
    rows: MappedArray<PackedConnectorFaceProfile>,
    ports: MappedArray<u64>,
    cage_starts: Vec<u32>,
}

impl ConnectorProfileEvidence {
    pub(crate) fn open_snapshot(
        snapshot: &GraphArtifactSnapshot,
        vertex_id_map: &IdMap<VertexId>,
    ) -> Result<Self> {
        let read = |relative: &str| -> Result<Vec<u8>> {
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut snapshot.open_file(relative)?, &mut bytes)?;
            Ok(bytes)
        };
        let header: ConnectorProfileEvidenceHeader =
            serde_json::from_slice(&read(CONNECTOR_PROFILE_HEADER_FILE)?)
                .map_err(|error| invalid(format!("header does not parse: {error}")))?;
        let catalog_bytes = read(CONNECTOR_CATALOG_FILE)?;
        let rows = MappedArray::open_snapshot(snapshot, Path::new(CONNECTOR_FACE_PROFILES_FILE))?;
        let ports = MappedArray::open_snapshot(snapshot, Path::new(CONNECTOR_FACE_PORTS_FILE))?;
        Self::validate(header, &catalog_bytes, rows, ports, |vertex| {
            vertex_id_map.get(vertex).is_some()
        })
    }

    fn validate(
        header: ConnectorProfileEvidenceHeader,
        catalog_bytes: &[u8],
        rows: MappedArray<PackedConnectorFaceProfile>,
        ports: MappedArray<u64>,
        vertex_exists: impl Fn(VertexId) -> bool,
    ) -> Result<Self> {
        fabric_model::format_id::admit_format(
            "connector profile evidence",
            &header.schema,
            CONNECTOR_PROFILE_EVIDENCE_SCHEMA,
        )
        .map_err(invalid)?;
        let digest = connector_catalog_bytes_digest(catalog_bytes);
        if digest != header.connector_catalog_digest {
            return Err(invalid(format!(
                "connector catalog bytes hash to {digest}, header commits {}",
                header.connector_catalog_digest
            )));
        }
        let catalog = parse_catalog(catalog_bytes)?;
        if !header.profiles.windows(2).all(|pair| pair[0] < pair[1]) {
            return Err(invalid("profile identities are not strictly sorted"));
        }
        let mut profile_geometry = Vec::with_capacity(header.profiles.len());
        for name in &header.profiles {
            profile_geometry.push(catalog.get(name).ok_or_else(|| {
                invalid(format!(
                    "profile '{name}' is absent from the committed catalog"
                ))
            })?);
        }
        let rows_slice = rows.as_slice();
        if rows_slice.len() != header.face_count as usize {
            return Err(invalid(format!(
                "{} face rows, header declares {}",
                rows_slice.len(),
                header.face_count
            )));
        }
        if ports.len() != header.face_port_count as usize {
            return Err(invalid(format!(
                "{} face ports, header declares {}",
                ports.len(),
                header.face_port_count
            )));
        }
        let mut cage_starts = Vec::with_capacity(header.cage_count as usize + 1);
        let mut next_port = 0u64;
        let mut cage_pairs = 0u64;
        for (index, row) in rows_slice.iter().enumerate() {
            if row.reserved != 0 {
                return Err(invalid(format!(
                    "face row {index} has nonzero reserved field"
                )));
            }
            let new_cage = cage_starts.len() as u32;
            if row.face_ordinal == 0 {
                if row.cage != new_cage {
                    return Err(invalid(format!(
                        "face row {index} opens cage {}, expected dense cage {new_cage}",
                        row.cage
                    )));
                }
                if index > 0 && cage_pairs == 0 {
                    return Err(invalid(format!(
                        "cage {} has no active optical pair",
                        new_cage - 1
                    )));
                }
                cage_starts.push(index as u32);
                cage_pairs = 0;
            } else {
                let Some(previous) = index.checked_sub(1).map(|prior| rows_slice[prior]) else {
                    return Err(invalid("the first face row must open cage 0 at face 0"));
                };
                if row.cage != previous.cage || row.face_ordinal != previous.face_ordinal + 1 {
                    return Err(invalid(format!(
                        "face row {index} breaks dense (cage, face) order"
                    )));
                }
                if row.cage_capacity_gbps != previous.cage_capacity_gbps {
                    return Err(invalid(format!(
                        "cage {} declares conflicting capacities",
                        row.cage
                    )));
                }
            }
            if row.cage_capacity_gbps == 0 {
                return Err(invalid(format!("cage {} has zero capacity", row.cage)));
            }
            let geometry = profile_geometry.get(row.profile as usize).ok_or_else(|| {
                invalid(format!(
                    "face row {index} references absent profile {}",
                    row.profile
                ))
            })?;
            if row.active_pairs as usize != geometry.active_pair_count() {
                return Err(invalid(format!(
                    "face row {index} records {} active pairs, but committed profile '{}' has {}",
                    row.active_pairs,
                    header.profiles[row.profile as usize],
                    geometry.active_pair_count()
                )));
            }
            if row.active_pairs == 0 {
                return Err(invalid(format!(
                    "face row {index} is a zero-active-pair optical face ('{}')",
                    header.profiles[row.profile as usize]
                )));
            }
            cage_pairs += u64::from(row.active_pairs);
            if u64::from(row.port_start) != next_port {
                return Err(invalid(format!(
                    "face row {index} port slice starts at {}, expected {next_port}",
                    row.port_start
                )));
            }
            if row.port_count != 1 && row.port_count != row.active_pairs {
                return Err(invalid(format!(
                    "face row {index} exposes {} ports for {} active pairs",
                    row.port_count, row.active_pairs
                )));
            }
            next_port += u64::from(row.port_count);
        }
        if !rows_slice.is_empty() && cage_pairs == 0 {
            return Err(invalid("final cage has no active optical pair"));
        }
        if cage_starts.len() != header.cage_count as usize {
            return Err(invalid(format!(
                "{} cages present, header declares {}",
                cage_starts.len(),
                header.cage_count
            )));
        }
        if next_port != ports.len() as u64 {
            return Err(invalid(
                "face port slices do not cover the port table exactly",
            ));
        }
        for (index, raw) in ports.as_slice().iter().enumerate() {
            if !vertex_exists(VertexId::from_raw(*raw)) {
                return Err(invalid(format!(
                    "face port {index} names a vertex absent from this graph"
                )));
            }
        }
        cage_starts.push(rows_slice.len() as u32);
        Ok(Self {
            header,
            catalog,
            rows,
            ports,
            cage_starts,
        })
    }

    /// The validated header.
    pub fn header(&self) -> &ConnectorProfileEvidenceHeader {
        &self.header
    }

    /// Committed connector-catalog digest.
    pub fn connector_catalog_digest(&self) -> &str {
        &self.header.connector_catalog_digest
    }

    /// Geometry of one committed catalog profile.
    pub fn profile(&self, name: &str) -> Option<&ConnectorProfileGeometry> {
        self.catalog.get(name)
    }

    /// Complete committed catalog, including profiles no face references.
    pub fn catalog(&self) -> &BTreeMap<String, ConnectorProfileGeometry> {
        &self.catalog
    }

    /// Number of optic cages.
    pub fn cage_count(&self) -> u32 {
        self.header.cage_count
    }

    fn face(&self, row: &PackedConnectorFaceProfile) -> ConnectorFaceProfileRef<'_> {
        let name = self.header.profiles[row.profile as usize].as_str();
        let start = row.port_start as usize;
        ConnectorFaceProfileRef {
            cage: row.cage,
            face_ordinal: row.face_ordinal,
            profile: name,
            geometry: &self.catalog[name],
            active_pairs: row.active_pairs,
            cage_capacity_gbps: row.cage_capacity_gbps,
            ports: &self.ports.as_slice()[start..start + row.port_count as usize],
        }
    }

    /// Every installed face in `(cage, face)` order.
    pub fn faces(&self) -> impl Iterator<Item = ConnectorFaceProfileRef<'_>> + '_ {
        self.rows.as_slice().iter().map(|row| self.face(row))
    }

    /// Faces of one cage.
    pub fn cage_faces(
        &self,
        cage: u32,
    ) -> Option<impl Iterator<Item = ConnectorFaceProfileRef<'_>> + '_> {
        let index = cage as usize;
        let start = *self.cage_starts.get(index)? as usize;
        let end = *self.cage_starts.get(index + 1)? as usize;
        Some(
            self.rows.as_slice()[start..end]
                .iter()
                .map(|row| self.face(row)),
        )
    }

    /// Exact reduced per-pair rate of one cage: capacity over the sum of its
    /// faces' persisted active pairs.
    pub fn exact_lane_rate(&self, cage: u32) -> Option<ExactLaneRate> {
        let mut capacity = None;
        let mut pairs = 0u64;
        for face in self.cage_faces(cage)? {
            capacity = Some(u64::from(face.cage_capacity_gbps));
            pairs = pairs.checked_add(u64::from(face.active_pairs))?;
        }
        ExactLaneRate::reduced(capacity?, pairs)
    }
}

/// Raw rows for [`write_connector_profile_evidence`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConnectorProfileEvidenceRows {
    /// Exact canonical connector-catalog JSON bytes.
    pub connector_catalog_canonical_json: Vec<u8>,
    /// Committed digest of those bytes.
    pub connector_catalog_digest: String,
    /// Strictly sorted referenced profile identities.
    pub profiles: Vec<String>,
    /// Dense optic cage count.
    pub cage_count: u32,
    /// Face rows in `(cage, face)` order.
    pub faces: Vec<PackedConnectorFaceProfile>,
    /// Exposed port vertices, addressed by each row's CSR slice.
    pub face_ports: Vec<VertexId>,
}

/// Write the connector profile evidence table into a graph directory.
///
/// This is a raw persistence primitive. It refuses any graph that is not the
/// current format and
/// directories that already carry any table file. Authority is established
/// only by the checked `fabric-trust` lowering that derives these rows from a
/// validated resolved expansion; `FabricGraph::open` re-validates structure.
pub fn write_connector_profile_evidence(
    dir: &Path,
    rows: &ConnectorProfileEvidenceRows,
) -> Result<()> {
    let metadata = crate::format::load_metadata(dir)?;
    crate::format::admit_graph_format_version(metadata.version).map_err(invalid)?;
    for relative in CONNECTOR_PROFILE_EVIDENCE_FILES {
        if dir.join(relative).exists() {
            return Err(invalid(format!("'{relative}' already exists")));
        }
    }
    let face_count =
        u32::try_from(rows.faces.len()).map_err(|_| invalid("face row count exceeds u32"))?;
    let face_port_count =
        u32::try_from(rows.face_ports.len()).map_err(|_| invalid("face port count exceeds u32"))?;
    let header = ConnectorProfileEvidenceHeader {
        schema: CONNECTOR_PROFILE_EVIDENCE_SCHEMA.to_string(),
        connector_catalog_digest: rows.connector_catalog_digest.clone(),
        profiles: rows.profiles.clone(),
        cage_count: rows.cage_count,
        face_count,
        face_port_count,
    };
    let write = |relative: &str, bytes: &[u8]| -> Result<()> {
        let path = dir.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut file = File::create(&path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    };
    write(
        CONNECTOR_CATALOG_FILE,
        &rows.connector_catalog_canonical_json,
    )?;
    write(
        CONNECTOR_FACE_PROFILES_FILE,
        bytemuck::cast_slice(&rows.faces),
    )?;
    let raw_ports = rows
        .face_ports
        .iter()
        .map(|vertex| vertex.raw())
        .collect::<Vec<u64>>();
    write(CONNECTOR_FACE_PORTS_FILE, bytemuck::cast_slice(&raw_ports))?;
    // The header is written last so a partially written table never parses.
    write(CONNECTOR_PROFILE_HEADER_FILE, &serde_json::to_vec(&header)?)?;
    Ok(())
}
