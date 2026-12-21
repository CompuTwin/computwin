use std::borrow::Cow;
use std::collections::{hash_map::Entry, BTreeMap, HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use anyhow::Context;
use serde::{ser::SerializeStruct, Serialize, Serializer};

use fabric_model::breakout::ConnectorSpec;
use fabric_model::internal_topology::ScopedPath;
use fabric_model::nvlink_projection::NvlinkPortOwner;
use fabric_model::schema::NodeKind;
use fabric_model::schema::WiringPattern;
#[cfg(test)]
use fabric_model::schema::WiringPatternName;
use fabric_model::{
    CableMedium, ComputeDef, ConnectorDef, FabricDef, GraphHierarchyIndex, MaterializedView,
    PatchPanelDef, PortDirection,
};

use crate::physical_routes::{
    exact_materialized_cable_ids_by_mate_key, PhysicalCableRole, PhysicalRoute,
    PhysicalRouteSegment, RouteTracer,
};

// ─── Connector Lookup Index ─────────────────────────────────

/// Ordinal mate evidence for one connector end (RT-ARCH-079).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MatedConnectorEnd {
    pub(crate) peer_index: usize,
    pub(crate) strands: u16,
}

/// Pre-built index over `fabric.connectors` for O(1) detail lookups.
/// Replaces MvConnector/MvCable maps — derived from mate_key pairing.
///
/// Uses indices into the connectors slice rather than references, so it can
/// be cached in AppState without lifetime issues.
#[derive(Debug)]
pub struct ConnectorIndex {
    pub(crate) binary_cable_position_maps: fabric_model::binary_cable_map::BinaryCablePositionMaps,
    /// Logical port path → physical connector index.
    ///
    /// Connector-slice diagnosis contains only representative
    /// `ConnectorDef.bind_port` entries. Fabric-aware diagnosis additionally
    /// aliases every logical lane declared by
    /// `TransceiverDef.connector_lane_ports` to its shared face.
    pub(crate) by_port: HashMap<String, ConnectorPortRef>,
    /// connector id → index into connectors slice
    pub(crate) by_id: HashMap<String, usize>,
    /// Exact mated peer connector ordinal for each connector index, or
    /// `u32::MAX` when the connector has no mate (RT-ARCH-079). Mate keys and
    /// peer identities are borrowed from the indexed connector slice instead
    /// of owning duplicate strings per end.
    pub(crate) cable_peer_by_connector: Vec<u32>,
    /// Exact catalog strand capacity for each connector index.
    pub(crate) strands_by_connector: Vec<u16>,
    /// Dense exact mate-key ordinal for each connector index.
    pub(crate) cable_ordinal_by_connector: Vec<u32>,
    /// Sparse physical face → transceiver metadata location used for reverse
    /// lane lookup without cloning every logical port string a second time.
    face_location_by_connector: HashMap<usize, TransceiverFaceLocation>,
    /// The lane ports of each bare cage face a cable is plugged into (RT-ARCH-1004), read from
    /// the device's port capacity partitions (`PortCapacityPartition.faces`) when the index is
    /// built, so no transceiver row stands for a copper header.
    bare_lane_faces: HashMap<usize, BareLaneFace>,
    /// The explicit connector catalog used to build this index.
    ///
    /// This is one small catalog clone per index, never one profile clone per
    /// connector. Route traversal must use this captured catalog instead of
    /// reopening process defaults from persisted connector spellings.
    connector_catalog: BTreeMap<String, ConnectorSpec>,
}

/// Where the lanes of a bare cage face are: the slices `first..first + lanes` of one partition of
/// one device's hardware facts (RT-ARCH-1004).
#[derive(Debug, Clone)]
struct BareLaneFace {
    device: String,
    partition: usize,
    first: usize,
    lanes: usize,
}

/// The source of connector semantics used by an untrusted rendering index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticConnectorProfileSource {
    /// The standard catalog compiled into the current CompuTwin process.
    CurrentProcessDefault,
}

/// Explicit evidence that a diagnostic index has no checked profile commitment.
///
/// This marker is intentionally not a proof token. It records that persisted
/// connector spellings were interpreted using current-process defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoCheckedConnectorProfileCommitment {
    pub source: DiagnosticConnectorProfileSource,
}

impl NoCheckedConnectorProfileCommitment {
    pub const fn current_process_default() -> Self {
        Self {
            source: DiagnosticConnectorProfileSource::CurrentProcessDefault,
        }
    }
}

impl Serialize for NoCheckedConnectorProfileCommitment {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let source = match self.source {
            DiagnosticConnectorProfileSource::CurrentProcessDefault => "current_process_default",
        };
        let mut state = serializer.serialize_struct("DiagnosticConnectorProfileAuthority", 3)?;
        state.serialize_field("evidence_level", "diagnostic")?;
        state.serialize_field("checked_connector_profile_commitment", &false)?;
        state.serialize_field("source", source)?;
        state.end()
    }
}

/// Explicit evidence carried by physical/detail rendering responses.
///
/// The rendering context checks the narrow correspondence needed by those
/// responses, but it does not carry a checked commitment to either the
/// connector profile or the complete materialized projection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiagnosticRenderingAuthority {
    connector_profile: NoCheckedConnectorProfileCommitment,
}

impl DiagnosticRenderingAuthority {
    /// Rendering based on the diagnostic connector profile compiled into this process.
    pub const fn using_current_process_defaults() -> Self {
        Self::from_connector_profile(NoCheckedConnectorProfileCommitment::current_process_default())
    }

    const fn from_connector_profile(
        connector_profile: NoCheckedConnectorProfileCommitment,
    ) -> Self {
        Self { connector_profile }
    }
}

impl Serialize for DiagnosticRenderingAuthority {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let connector_profile_source = match self.connector_profile.source {
            DiagnosticConnectorProfileSource::CurrentProcessDefault => "current_process_default",
        };
        let mut state = serializer.serialize_struct("DiagnosticRenderingAuthority", 4)?;
        state.serialize_field("evidence_level", "diagnostic")?;
        state.serialize_field("checked_connector_profile_commitment", &false)?;
        state.serialize_field("checked_materialized_projection_commitment", &false)?;
        state.serialize_field("connector_profile_source", connector_profile_source)?;
        state.end()
    }
}

/// Connector lookups for rendering or exploratory diagnostics.
///
/// This type cannot be upgraded into checked authority. Exact consumers must
/// instead use the checked resolved-expansion boundary owned by `fabric-trust`.
#[derive(Debug)]
pub struct DiagnosticConnectorIndex {
    fabric: Arc<FabricDef>,
    index: ConnectorIndex,
    profile_status: NoCheckedConnectorProfileCommitment,
}

/// Immutable inputs for diagnostic physical route/detail rendering.
///
/// This binds the physical connector/cable fields consumed by route and detail
/// rendering. It is not a checked commitment to the complete materialized
/// artifact; unrelated facility, policy, BOM, and presentation sections remain
/// diagnostic inputs.
#[derive(Debug)]
pub struct DiagnosticRenderingContext {
    connector_index: DiagnosticConnectorIndex,
    materialized: Arc<MaterializedView>,
    /// NVLink port ownership of this context's immutable fabric, derived on
    /// the first compute-detail request that needs it.
    nvlink_owners: NvlinkOwners,
    /// Whole-model lookup maps the detail builders share, built on the first
    /// detail request and reused by every later one (RT-ARCH-760).
    detail_indexes: DetailIndexCache,
}

/// Exact physical connector and lane position for a logical graph endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectorPortRef {
    pub connector_index: usize,
    pub lane_ordinal: u32,
    pub lane_count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TransceiverFaceLocation {
    transceiver_index: usize,
    face_index: usize,
}

/// Borrowed exact ownership for every persisted switch/compute port inventory.
///
/// This index exists only while a [`ConnectorIndex`] is being built. Borrowing
/// both keys and values avoids cloning the full port population into the cached
/// connector index.
#[derive(Debug)]
struct ExactPortOwnerIndex<'fabric> {
    owners: HashMap<&'fabric str, &'fabric str>,
    #[cfg(test)]
    scanned_port_count: usize,
}

impl<'fabric> ExactPortOwnerIndex<'fabric> {
    fn build(fabric: &'fabric FabricDef) -> anyhow::Result<Self> {
        let capacity = fabric
            .exact_port_inventories()
            .try_fold(0usize, |total, (_, ports)| {
                total.checked_add(ports.len()).ok_or_else(|| {
                    anyhow::anyhow!("exact port ownership population exceeds usize capacity")
                })
            })?;
        let mut owners = HashMap::with_capacity(capacity);
        #[cfg(test)]
        let mut scanned_port_count = 0;

        for (device_path, ports) in fabric.exact_port_inventories() {
            for port in ports {
                #[cfg(test)]
                {
                    scanned_port_count += 1;
                }
                match owners.entry(port.path.as_str()) {
                    Entry::Vacant(entry) => {
                        entry.insert(device_path);
                    }
                    Entry::Occupied(entry) => {
                        anyhow::bail!(
                            "port identity '{}' is owned by both '{}' and '{}'",
                            port.path,
                            entry.get(),
                            device_path
                        );
                    }
                }
            }
        }

        Ok(Self {
            owners,
            #[cfg(test)]
            scanned_port_count,
        })
    }

    fn owner(&self, port_path: &str) -> Option<&'fabric str> {
        self.owners.get(port_path).copied()
    }
}

impl ConnectorIndex {
    pub(crate) fn build_with_catalog(
        connectors: &[ConnectorDef],
        connector_catalog: &BTreeMap<String, ConnectorSpec>,
    ) -> anyhow::Result<Self> {
        for (connector_type, profile) in connector_catalog {
            profile.validate().map_err(|error| {
                anyhow::anyhow!(
                    "connector profile '{}' is not exhaustive and canonical: {error}",
                    connector_type
                )
            })?;
        }
        let mut by_port: HashMap<String, ConnectorPortRef> =
            HashMap::with_capacity(connectors.len());
        let mut by_id: HashMap<String, usize> = HashMap::with_capacity(connectors.len());
        // One flat borrowed record per mated end; exact pairing is a
        // deterministic sort/merge, not one heap vector per mate key.
        let mut mated_ends: Vec<(&str, u32)> = Vec::new();
        let mut strand_counts = Vec::with_capacity(connectors.len());
        let mut cable_ordinal_by_connector = vec![u32::MAX; connectors.len()];
        anyhow::ensure!(
            u32::try_from(connectors.len()).is_ok_and(|count| count < u32::MAX),
            "physical connector cardinality exceeds u32 ordinal capacity"
        );

        for (idx, c) in connectors.iter().enumerate() {
            let connector_id = c.id.to_string();
            if let Some(previous) = by_id.insert(connector_id.clone(), idx) {
                anyhow::bail!(
                    "duplicate connector id '{}' at indices {} and {}",
                    connector_id,
                    previous,
                    idx
                );
            }

            let connector = connector_catalog.get(&c.connector_type).ok_or_else(|| {
                anyhow::anyhow!(
                    "connector '{}' has unknown connector type '{}'; expected a supplied connector catalog key",
                    connector_id,
                    c.connector_type
                )
            })?;
            if connector.position_count == 0 {
                anyhow::bail!(
                    "connector '{}' type '{}' has invalid zero-strand catalog capacity",
                    connector_id,
                    c.connector_type
                );
            }
            strand_counts.push(u16::from(connector.position_count));

            if let Some(ref bp) = c.bind_port {
                if let Some(previous) = by_port.insert(
                    bp.clone(),
                    ConnectorPortRef {
                        connector_index: idx,
                        lane_ordinal: 0,
                        lane_count: 1,
                    },
                ) {
                    anyhow::bail!(
                        "duplicate bind_port '{}' on connectors '{}' and '{}'",
                        bp,
                        connectors[previous.connector_index].id,
                        c.id
                    );
                }
            }
            if let Some(ref key) = c.mate_key {
                mated_ends.push((key.as_str(), idx as u32));
            }
        }

        // Pair ends in ascending mate-key order (the previous BTree order),
        // preserving connector order within each key.
        mated_ends.sort_unstable();
        let mut cable_peer_by_connector = vec![u32::MAX; connectors.len()];
        let mut run_start = 0usize;
        let mut cable_ordinal = 0usize;
        while run_start < mated_ends.len() {
            let mate_key = mated_ends[run_start].0;
            let mut run_end = run_start + 1;
            while run_end < mated_ends.len() && mated_ends[run_end].0 == mate_key {
                run_end += 1;
            }
            let pair = &mated_ends[run_start..run_end];
            run_start = run_end;
            let this_cable = cable_ordinal;
            cable_ordinal += 1;
            if pair.len() != 2 {
                anyhow::bail!(
                    "connector mate_key '{}' must contain exactly 2 connectors, found {}",
                    mate_key,
                    pair.len()
                );
            }
            let [a, b] = [pair[0].1 as usize, pair[1].1 as usize];
            let cable_ordinal = this_cable;
            let cable_ordinal = u32::try_from(cable_ordinal)
                .map_err(|_| anyhow::anyhow!("physical cable cardinality exceeds u32"))?;
            cable_ordinal_by_connector[a] = cable_ordinal;
            cable_ordinal_by_connector[b] = cable_ordinal;
            let ca = &connectors[a];
            let cb = &connectors[b];
            if strand_counts[a] != strand_counts[b] {
                anyhow::bail!(
                    "connector mate_key '{}' strand capacities differ: {} vs {} (connector '{}' type '{}', connector '{}' type '{}')",
                    mate_key,
                    strand_counts[a],
                    strand_counts[b],
                    ca.id,
                    ca.connector_type,
                    cb.id,
                    cb.connector_type
                );
            }
            let profile_a = connector_catalog
                .get(&ca.connector_type)
                .expect("connector types were resolved while indexing");
            let profile_b = connector_catalog
                .get(&cb.connector_type)
                .expect("connector types were resolved while indexing");
            if profile_a != profile_b {
                anyhow::bail!(
                    "connector mate_key '{}' active-pair profiles differ (connector '{}' type '{}', connector '{}' type '{}')",
                    mate_key,
                    ca.id,
                    ca.connector_type,
                    cb.id,
                    cb.connector_type
                );
            }
            cable_peer_by_connector[a] = b as u32;
            cable_peer_by_connector[b] = a as u32;
        }

        Ok(Self {
            by_port,
            by_id,
            cable_peer_by_connector,
            strands_by_connector: strand_counts,
            cable_ordinal_by_connector,
            face_location_by_connector: HashMap::new(),
            bare_lane_faces: HashMap::new(),
            connector_catalog: connector_catalog.clone(),
            binary_cable_position_maps: Default::default(),
        })
    }

    #[cfg(test)]
    pub(crate) fn build_using_current_process_defaults(
        connectors: &[ConnectorDef],
    ) -> anyhow::Result<Self> {
        Self::build_with_catalog(
            connectors,
            &fabric_model::breakout::default_connector_catalog(),
        )
    }

    #[cfg(test)]
    pub(crate) fn build(connectors: &[ConnectorDef]) -> anyhow::Result<Self> {
        Self::build_using_current_process_defaults(connectors)
    }

    /// Build an index that resolves every logical transceiver lane to the
    /// actual shared physical `ConnectorDef` for its connector face.
    pub(crate) fn build_for_fabric_with_catalog(
        fabric: &FabricDef,
        connector_catalog: &BTreeMap<String, ConnectorSpec>,
    ) -> anyhow::Result<Self> {
        let mut index = Self::build_with_catalog(&fabric.connectors, connector_catalog)?;
        fabric_model::binary_cable_map::validate_binary_cable_position_maps(fabric)
            .map_err(anyhow::Error::msg)?;
        if !fabric.binary_cable_position_maps.is_empty() {
            anyhow::ensure!(
                connector_catalog.get("Mpo8")
                    == fabric_model::connector_geometry::standard_connector_profile(
                        fabric_model::ConnectorType::Mpo8
                    )
                    .as_ref(),
                "binary map requires the exact supported MPO8 active-pair profile"
            );
        }
        index.binary_cable_position_maps = fabric.binary_cable_position_maps.clone();
        let port_owners = ExactPortOwnerIndex::build(fabric)?;
        // Parent face → (first connector, exact multiplicity). Multiplicity
        // above one is an ambiguity error, so no per-face vector is retained.
        let mut by_parent_face: HashMap<(&str, u32), (usize, usize)> = HashMap::new();
        for (connector_index, connector) in fabric.connectors.iter().enumerate() {
            if let (Some(parent), Some(parent_index)) =
                (connector.parent.as_ref(), connector.parent_index)
            {
                by_parent_face
                    .entry((parent.as_str(), parent_index))
                    .and_modify(|(_, count)| *count += 1)
                    .or_insert((connector_index, 1));
            }
        }

        let mut lane_owners: HashMap<&str, (usize, usize)> = HashMap::new();
        for (transceiver_index, transceiver) in fabric.transceivers.iter().enumerate() {
            transceiver
                .validate_physical_model(connector_catalog)
                .map_err(|error| anyhow::anyhow!("transceiver '{}': {error}", transceiver.id))?;
            let face_count = transceiver
                .connector_ids
                .len()
                .max(transceiver.connector_types.len())
                .max(transceiver.connector_lane_ports.len());
            if face_count == 0 {
                anyhow::bail!(
                    "transceiver '{}' has no connector faces to index",
                    transceiver.id
                );
            }

            let bind_owner = port_owners.owner(&transceiver.bind_port).ok_or_else(|| {
                anyhow::anyhow!(
                    "transceiver '{}' has unresolved bind_port '{}': no exact device owns it",
                    transceiver.id,
                    transceiver.bind_port
                )
            })?;
            let device_path = transceiver.device_path.as_deref().unwrap_or(bind_owner);
            anyhow::ensure!(
                device_path == bind_owner,
                "transceiver '{}' declares device '{}' but exact bind_port '{}' belongs to '{}'",
                transceiver.id,
                device_path,
                transceiver.bind_port,
                bind_owner
            );

            for face_index in 0..face_count {
                if let Some(connector_type) = transceiver.connector_types.get(face_index) {
                    let connector = connector_catalog.get(connector_type).ok_or_else(|| {
                        anyhow::anyhow!(
                            "transceiver '{}' face {} has unknown connector type '{}'",
                            transceiver.id,
                            face_index,
                            connector_type
                        )
                    })?;
                    if connector.position_count == 0 {
                        anyhow::bail!(
                            "transceiver '{}' face {} type '{}' has invalid zero-strand catalog capacity",
                            transceiver.id,
                            face_index,
                            connector_type
                        );
                    }
                }

                let face_number = u32::try_from(face_index).map_err(|_| {
                    anyhow::anyhow!(
                        "transceiver '{}' connector face index overflows u32",
                        transceiver.id
                    )
                })?;
                let logical_ports = transceiver
                    .connector_lane_ports
                    .get(face_index)
                    .filter(|ports| !ports.is_empty())
                    .map(Vec::as_slice)
                    .unwrap_or_else(|| {
                        std::slice::from_ref(&transceiver.connector_ids[face_index])
                    });
                let lane_count = u32::try_from(logical_ports.len()).map_err(|_| {
                    anyhow::anyhow!(
                        "transceiver '{}' face {} lane count overflows u32",
                        transceiver.id,
                        face_index
                    )
                })?;
                for logical_port in logical_ports {
                    let owner = port_owners.owner(logical_port).ok_or_else(|| {
                        anyhow::anyhow!(
                            "transceiver '{}' face {} has unresolved logical port '{}': no exact device owns it",
                            transceiver.id,
                            face_index,
                            logical_port
                        )
                    })?;
                    anyhow::ensure!(
                        owner == device_path,
                        "transceiver '{}' face {} logical port '{}' belongs to '{}' instead of exact device '{}'",
                        transceiver.id,
                        face_index,
                        logical_port,
                        owner,
                        device_path
                    );
                    if let Some((previous_transceiver, previous_face)) =
                        lane_owners.insert(logical_port, (transceiver_index, face_index))
                    {
                        anyhow::bail!(
                            "logical lane '{}' is ambiguous: transceiver '{}' face {} conflicts with transceiver '{}' face {}",
                            logical_port,
                            transceiver.id,
                            face_index,
                            fabric.transceivers[previous_transceiver].id,
                            previous_face
                        );
                    }
                }

                let mut candidates = Vec::new();
                if let Some(&(first_candidate, candidate_count)) =
                    by_parent_face.get(&(transceiver.id.as_str(), face_number))
                {
                    if candidate_count != 1 {
                        anyhow::bail!(
                            "transceiver '{}' face {} is ambiguous: {} connectors declare the same parent face",
                            transceiver.id,
                            face_index,
                            candidate_count
                        );
                    }
                    candidates.push(first_candidate);
                }

                if let Some(connector_ref) = transceiver.connector_ids.get(face_index) {
                    let mut reference_candidates = Vec::new();
                    if let Some(connector_index) = index.by_id.get(connector_ref) {
                        reference_candidates.push(*connector_index);
                    }
                    if let Some(port_ref) = index.by_port.get(connector_ref) {
                        reference_candidates.push(port_ref.connector_index);
                    }
                    reference_candidates.sort_unstable();
                    reference_candidates.dedup();
                    match reference_candidates.as_slice() {
                        // `connector_ref` is the face's exact representative logical port.
                        // No cable connector is expected while that physical face is unplugged.
                        [] => {}
                        [connector_index] => candidates.push(*connector_index),
                        _ => anyhow::bail!(
                            "transceiver '{}' face {} is ambiguous: connector reference '{}' resolves to multiple physical connectors",
                            transceiver.id,
                            face_index,
                            connector_ref
                        ),
                    }
                }

                candidates.sort_unstable();
                candidates.dedup();
                let connector_index = match candidates.as_slice() {
                    // The transceiver face is real and exactly owned, but currently unplugged.
                    // Do not invent a ConnectorDef sentinel for it.
                    [] => continue,
                    [connector_index] => *connector_index,
                    _ => anyhow::bail!(
                        "transceiver '{}' face {} is ambiguous: parent metadata and connector reference select different connectors",
                        transceiver.id,
                        face_index
                    ),
                };

                if let Some(declared_type) = transceiver.connector_types.get(face_index) {
                    let actual_type = &fabric.connectors[connector_index].connector_type;
                    if declared_type != actual_type {
                        anyhow::bail!(
                            "transceiver '{}' face {} declares connector type '{}' but resolved connector '{}' has type '{}'",
                            transceiver.id,
                            face_index,
                            declared_type,
                            fabric.connectors[connector_index].id,
                            actual_type
                        );
                    }
                }

                if let Some(previous) = index.face_location_by_connector.insert(
                    connector_index,
                    TransceiverFaceLocation {
                        transceiver_index,
                        face_index,
                    },
                ) {
                    anyhow::bail!(
                        "physical connector '{}' is ambiguous: transceiver '{}' face {} conflicts with transceiver '{}' face {}",
                        fabric.connectors[connector_index].id,
                        transceiver.id,
                        face_index,
                        fabric.transceivers[previous.transceiver_index].id,
                        previous.face_index
                    );
                }

                for (lane_ordinal, lane_port) in logical_ports.iter().enumerate() {
                    if let Some(existing) = index.by_port.get(lane_port) {
                        if existing.connector_index != connector_index {
                            anyhow::bail!(
                                "logical lane '{}' is ambiguous: bind_port connector '{}' conflicts with transceiver '{}' face {} connector '{}'",
                                lane_port,
                                fabric.connectors[existing.connector_index].id,
                                transceiver.id,
                                face_index,
                                fabric.connectors[connector_index].id
                            );
                        }
                    }
                    let port_ref = ConnectorPortRef {
                        connector_index,
                        lane_ordinal: u32::try_from(lane_ordinal).map_err(|_| {
                            anyhow::anyhow!(
                                "transceiver '{}' face {} lane ordinal overflows u32",
                                transceiver.id,
                                face_index
                            )
                        })?,
                        lane_count,
                    };
                    index.by_port.insert(lane_port.clone(), port_ref);
                }
            }
        }

        // RT-ARCH-1004: a bare cage face (a partition with `faces`, no optic) a cable is plugged
        // into. Its lanes are the face's slices, as many as the cable connector's active pairs.
        for (device, facts) in &fabric.device_hardware_facts {
            for (partition_index, partition) in facts.port_capacity_partitions.iter().enumerate() {
                let mut first = 0usize;
                for lanes in &partition.faces {
                    let lanes = *lanes as usize;
                    let at = first;
                    first += lanes;
                    let Some(slices) = partition.slices.get(at..at + lanes) else {
                        break;
                    };
                    let Some(&port_ref) = index.by_port.get(&slices[0].terminal) else {
                        continue; // The face is unplugged.
                    };
                    let connector_index = port_ref.connector_index;
                    if index
                        .face_location_by_connector
                        .contains_key(&connector_index)
                    {
                        continue;
                    }
                    for (lane_ordinal, slice) in slices.iter().enumerate() {
                        if let Some(existing) = index.by_port.get(&slice.terminal) {
                            anyhow::ensure!(
                                existing.connector_index == connector_index,
                                "logical lane '{}' is ambiguous: bind_port connector '{}' conflicts with bare cage face connector '{}'",
                                slice.terminal,
                                fabric.connectors[existing.connector_index].id,
                                fabric.connectors[connector_index].id
                            );
                        }
                        index.by_port.insert(
                            slice.terminal.clone(),
                            ConnectorPortRef {
                                connector_index,
                                lane_ordinal: u32::try_from(lane_ordinal)?,
                                lane_count: u32::try_from(lanes)?,
                            },
                        );
                    }
                    index.bare_lane_faces.insert(
                        connector_index,
                        BareLaneFace {
                            device: device.clone(),
                            partition: partition_index,
                            first: at,
                            lanes,
                        },
                    );
                }
            }
        }

        Ok(index)
    }

    pub(crate) fn build_for_fabric_using_current_process_defaults(
        fabric: &FabricDef,
    ) -> anyhow::Result<Self> {
        Self::build_for_fabric_with_catalog(fabric, &fabric.connector_profiles()?)
    }

    #[cfg(test)]
    pub(crate) fn build_for_fabric(fabric: &FabricDef) -> anyhow::Result<Self> {
        Self::build_for_fabric_using_current_process_defaults(fabric)
    }

    pub fn port_ref(&self, port_path: &str) -> Option<ConnectorPortRef> {
        self.by_port.get(port_path).copied()
    }

    /// Exact mated peer of one indexed connector, if it belongs to a cable.
    pub(crate) fn mated_end(&self, connector_index: usize) -> Option<MatedConnectorEnd> {
        let peer = *self.cable_peer_by_connector.get(connector_index)?;
        (peer != u32::MAX).then(|| MatedConnectorEnd {
            peer_index: peer as usize,
            strands: self.strands_by_connector[connector_index],
        })
    }

    /// Exact mated peer for a connector identity string.
    pub(crate) fn mated_end_by_id(&self, connector_id: &str) -> Option<MatedConnectorEnd> {
        self.by_id
            .get(connector_id)
            .and_then(|&connector_index| self.mated_end(connector_index))
    }

    /// Resolve a logical fabric endpoint to the exact physical device that
    /// owns its validated transceiver face.
    pub fn device_path_for_port<'a>(
        &self,
        port_path: &str,
        fabric: &'a FabricDef,
    ) -> Option<&'a str> {
        let port_ref = self.port_ref(port_path)?;
        let location = self
            .face_location_by_connector
            .get(&port_ref.connector_index)?;
        fabric
            .transceivers
            .get(location.transceiver_index)?
            .device_path
            .as_deref()
    }

    /// Resolve a physical connector/lane position back to its exact logical
    /// graph endpoint. Grouped faces read through the existing transceiver
    /// metadata, so the reverse index stores no duplicate path strings.
    pub fn logical_port_for_connector<'a>(
        &self,
        connector_index: usize,
        lane_ordinal: u32,
        fabric: &'a FabricDef,
    ) -> Option<&'a str> {
        if let Some(face) = self.bare_lane_faces.get(&connector_index) {
            return fabric
                .device_hardware_facts
                .get(&face.device)
                .and_then(|facts| facts.port_capacity_partitions.get(face.partition))
                .and_then(|partition| partition.slices.get(face.first + lane_ordinal as usize))
                .filter(|_| (lane_ordinal as usize) < face.lanes)
                .map(|slice| slice.terminal.as_str());
        }
        if let Some(location) = self.face_location_by_connector.get(&connector_index) {
            if let Some(lane_port) = fabric
                .transceivers
                .get(location.transceiver_index)
                .and_then(|transceiver| transceiver.connector_lane_ports.get(location.face_index))
                .and_then(|lane_ports| lane_ports.get(lane_ordinal as usize))
            {
                return Some(lane_port.as_str());
            }
        }
        fabric
            .connectors
            .get(connector_index)
            .and_then(|connector| connector.bind_port.as_deref())
    }

    /// Exact logical lane count of one indexed physical face (transceiver or bare cage).
    ///
    /// `None` means connector mode (one logical endpoint represents the whole
    /// shell), not a request to derive lanes from the connector's position
    /// capacity.
    pub(crate) fn lane_count_for_connector(
        &self,
        connector_index: usize,
        fabric: &FabricDef,
    ) -> Option<usize> {
        if let Some(face) = self.bare_lane_faces.get(&connector_index) {
            return Some(face.lanes);
        }
        let location = self.face_location_by_connector.get(&connector_index)?;
        fabric
            .transceivers
            .get(location.transceiver_index)?
            .connector_lane_ports
            .get(location.face_index)
            .filter(|lane_ports| !lane_ports.is_empty())
            .map(Vec::len)
    }

    pub(crate) fn connector_profile(&self, connector_type: &str) -> Option<&ConnectorSpec> {
        self.connector_catalog.get(connector_type)
    }
}

impl DiagnosticConnectorIndex {
    pub(crate) fn from_current_process_defaults(
        fabric: Arc<FabricDef>,
        index: ConnectorIndex,
    ) -> Self {
        Self {
            fabric,
            index,
            profile_status: NoCheckedConnectorProfileCommitment::current_process_default(),
        }
    }

    /// Diagnose a complete fabric using the standard catalog compiled into
    /// this process, extended by the connectors the fabric authored (RT-ARCH-740). The result
    /// carries no checked profile commitment.
    pub fn diagnose_fabric_using_current_process_defaults(
        fabric: Arc<FabricDef>,
    ) -> anyhow::Result<Self> {
        let index = ConnectorIndex::build_for_fabric_using_current_process_defaults(&fabric)?;
        Ok(Self::from_current_process_defaults(fabric, index))
    }

    /// Report why this index cannot serve as checked connector-profile proof.
    pub const fn connector_profile_status(&self) -> NoCheckedConnectorProfileCommitment {
        self.profile_status
    }

    /// The exact immutable fabric instance this diagnostic index was built for.
    pub fn fabric_for_diagnostic_rendering(&self) -> &FabricDef {
        &self.fabric
    }

    /// Share the exact immutable fabric instance with a rendering owner.
    pub fn fabric_arc_for_diagnostic_rendering(&self) -> Arc<FabricDef> {
        Arc::clone(&self.fabric)
    }

    /// Access raw lookup mechanics solely for diagnostic rendering.
    ///
    /// The returned index has no public constructor and does not carry a
    /// checked profile commitment.
    pub(crate) const fn index_for_diagnostic_rendering(&self) -> &ConnectorIndex {
        &self.index
    }

    /// Resolve one logical port for diagnostic rendering.
    pub fn port_ref_for_diagnostic_rendering(&self, port_path: &str) -> Option<ConnectorPortRef> {
        self.index.port_ref(port_path)
    }

    /// Test cable membership for diagnostic rendering.
    pub fn has_cable_for_diagnostic_rendering(&self, connector_id: &str) -> bool {
        self.index.mated_end_by_id(connector_id).is_some()
    }

    /// Resolve one connector identity for diagnostic rendering.
    pub fn connector_index_for_diagnostic_rendering(&self, connector_id: &str) -> Option<usize> {
        self.index.by_id.get(connector_id).copied()
    }
}

impl DiagnosticRenderingContext {
    pub(crate) fn from_corresponding_inputs(
        connector_index: DiagnosticConnectorIndex,
        materialized: Arc<MaterializedView>,
    ) -> Self {
        Self {
            connector_index,
            materialized,
            nvlink_owners: OnceLock::new(),
            detail_indexes: OnceLock::new(),
        }
    }

    /// Use the exact NVLink projection of the saved compute and its NVLink
    /// peers. The same context may also hold network-only rows for the NIC view.
    #[cfg(feature = "verilog")]
    pub(crate) fn with_scoped_nvlink_projection(
        mut self,
        projection: fabric_model::nvlink_projection::NvlinkProjection,
    ) -> Self {
        self.nvlink_owners = OnceLock::from(Ok(projection.ports));
        self
    }

    pub const fn connector_index(&self) -> &DiagnosticConnectorIndex {
        &self.connector_index
    }

    pub fn fabric_for_diagnostic_rendering(&self) -> &FabricDef {
        self.connector_index.fabric_for_diagnostic_rendering()
    }

    pub fn fabric_arc_for_diagnostic_rendering(&self) -> Arc<FabricDef> {
        self.connector_index.fabric_arc_for_diagnostic_rendering()
    }

    pub fn materialized_for_diagnostic_rendering(&self) -> &MaterializedView {
        &self.materialized
    }

    pub fn materialized_arc_for_diagnostic_rendering(&self) -> Arc<MaterializedView> {
        Arc::clone(&self.materialized)
    }

    /// Authority carried by responses rendered from this diagnostic context.
    pub const fn diagnostic_rendering_authority(&self) -> DiagnosticRenderingAuthority {
        DiagnosticRenderingAuthority::from_connector_profile(
            self.connector_index.connector_profile_status(),
        )
    }
}

// ─── Panel Detail ────────────────────────────────────────────

/// Detail view of a patch panel.
#[derive(Debug, Serialize)]
pub struct PanelDetailResponse {
    pub diagnostic_rendering_authority: DiagnosticRenderingAuthority,
    pub id: String,
    pub rack_id: String,
    pub positions: u32,
    pub back_positions: u32,
    /// Schema fallback connector type, retained for round-trip fidelity.
    pub connector_type: String,
    /// Exact effective front-face connector type (RT-ARCH-112).
    pub front_connector_type: String,
    /// Exact effective back-face connector type (RT-ARCH-112).
    pub back_connector_type: String,
    pub panel_type: String,
    pub label: Option<String>,
    pub ports_front: Vec<String>,
    pub ports_back: Vec<String>,
    pub strands: Vec<PanelStrand>,
    pub wiring: Vec<PanelWiringLink>,
}

/// A strand passing through a panel.
#[derive(Debug, Serialize)]
pub struct PanelStrand {
    pub strand_id: String,
    pub cable_id: String,
    pub position: u8,
    pub side: String,
    pub peer_connector: String,
}

/// A front-to-back wiring link through a panel.
#[derive(Debug, Serialize)]
pub struct PanelWiringLink {
    pub front_position: u32,
    pub back_position: u32,
    pub front_cable_id: Option<String>,
    pub front_peer: Option<String>,
    pub back_cable_id: Option<String>,
    pub back_peer: Option<String>,
    pub strand_count: Option<u16>,
}

// ─── Switch Detail ───────────────────────────────────────────

/// Detail view of a switch.
#[derive(Debug, Serialize)]
pub struct SwitchDetailResponse {
    pub diagnostic_rendering_authority: DiagnosticRenderingAuthority,
    pub path: String,
    pub name: String,
    pub tier: String,
    pub num_ports: u32,
    pub ports: Vec<SwitchPort>,
    /// Exact catalog-backed physical layout, when the part and cage count are known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub faceplate: Option<SwitchFaceplate>,
    pub transceivers: Vec<SwitchTransceiverGroup>,
}

/// Physical faceplate layout used by the schematic view.
#[derive(Debug, Serialize)]
pub struct SwitchFaceplate {
    pub layout: String,
    pub rows: u32,
    pub columns: u32,
    pub numbering: String,
    pub image_url: Option<String>,
    pub image_alt: Option<String>,
    /// Versioned catalog format that supplied this layout (RT-ARCH-116).
    pub catalog_format: String,
    /// Catalog review state; `pending_human_review` is not vendor-certified.
    pub review_state: String,
    pub ports: Vec<SwitchFaceplatePort>,
}

/// A transceiver cage/port position on the physical switch faceplate.
#[derive(Debug, Serialize)]
pub struct SwitchFaceplatePort {
    pub index: u32,
    pub label: String,
    pub row: u32,
    pub column: u32,
}

/// A port on a switch with its connection info.
#[derive(Debug, Serialize)]
pub struct SwitchPort {
    pub index: u32,
    pub path: String,
    pub connected_to: Option<String>,
    pub cable_id: Option<String>,
    pub cable_ids: Vec<String>,
    pub trunk_cable_ids: Vec<String>,
    pub connector_type: Option<String>,
    pub strand_count: Option<u16>,
    pub direction: String,
    pub medium: Option<String>,
    pub peer_device_name: Option<String>,
}

/// A physical transceiver cage on a switch, with its breakout connectors nested below it.
#[derive(Debug, Serialize)]
pub struct SwitchTransceiverGroup {
    pub port_index: u32,
    pub port_label: String,
    pub bind_port: String,
    pub transceiver_id: String,
    pub catalog_ref: Option<String>,
    pub form_factor: Option<String>,
    pub connectors: Vec<SwitchTransceiverConnector>,
}

/// A single breakout connector exposed by a transceiver cage.
#[derive(Debug, Serialize)]
pub struct SwitchTransceiverConnector {
    pub connector_index: u32,
    pub label: String,
    pub port_index: u32,
    pub path: String,
    /// Every logical lane carried by this physical connector face, in
    /// connector-position order. Legacy connector-mode records contain the
    /// single `path` entry.
    pub lane_ports: Vec<String>,
    pub connected_to: Option<String>,
    pub cable_id: Option<String>,
    pub cable_ids: Vec<String>,
    pub trunk_cable_ids: Vec<String>,
    pub connector_type: Option<String>,
    pub strand_count: Option<u16>,
    pub direction: String,
    pub medium: Option<String>,
    pub peer_device_name: Option<String>,
}

// ─── Compute Detail ──────────────────────────────────────────

/// Detail view of a compute node / GPU tray.
#[derive(Debug, Serialize)]
pub struct ComputeDetailResponse {
    pub diagnostic_rendering_authority: DiagnosticRenderingAuthority,
    pub path: String,
    pub name: String,
    pub num_nics: u32,
    pub nics: Vec<ComputeNic>,
    pub nvlink_summary: Option<NvLinkSummary>,
}

/// A NIC on a compute node with connection info.
#[derive(Debug, Serialize)]
pub struct ComputeNic {
    pub index: u32,
    pub port_path: String,
    pub connected_to: Option<String>,
    pub cable_id: Option<String>,
    pub cable_ids: Vec<String>,
    pub trunk_cable_ids: Vec<String>,
    pub connector_type: Option<String>,
    pub strand_count: Option<u16>,
    pub cable_label: Option<String>,
}

/// Summary of NVLink internal connectivity for a compute tray.
#[derive(Debug, Serialize)]
pub struct NvLinkSummary {
    pub gpu_count: u32,
    pub nvswitch_count: u32,
    pub total_nvlink_lanes: u32,
    pub gpus: Vec<GpuDetail>,
    pub nvswitches: Vec<NvSwitchDetail>,
}

/// Detail of a single GPU within a compute tray.
#[derive(Debug, Serialize)]
pub struct GpuDetail {
    pub index: u32,
    pub path: String,
    pub nvlink_connections: Vec<NvLinkConnection>,
}

/// Detail of a single NVSwitch within a compute tray.
#[derive(Debug, Serialize)]
pub struct NvSwitchDetail {
    pub index: u32,
    pub path: String,
    pub connected_gpu_count: u32,
}

/// What an NVLink connection's far end is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NvLinkPeerKind {
    Nvswitch,
    Gpu,
}

/// A single NVLink connection from a GPU to an NVSwitch or, for an NVLink
/// bridge, to another GPU. `peer_*` names the far end in both cases;
/// `nvswitch_path`/`nvswitch_port` repeat it for NVSwitch peers only.
#[derive(Debug, Serialize)]
pub struct NvLinkConnection {
    pub gpu_port: String,
    pub peer_kind: NvLinkPeerKind,
    pub peer_path: String,
    pub peer_port: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nvswitch_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nvswitch_port: Option<String>,
}

// ─── Panel Detail Builder ────────────────────────────────────

/// Build panel detail from the exact fabric bound to a diagnostic index.
pub fn diagnose_panel_detail(
    panel_id: &str,
    context: &DiagnosticRenderingContext,
) -> anyhow::Result<Option<PanelDetailResponse>> {
    panel_detail(
        panel_id,
        context.fabric_for_diagnostic_rendering(),
        context.materialized_for_diagnostic_rendering(),
        context.connector_index().index_for_diagnostic_rendering(),
        context.diagnostic_rendering_authority(),
        &context.detail_indexes,
    )
}

pub(crate) fn panel_detail(
    panel_id: &str,
    fabric: &FabricDef,
    mv: &MaterializedView,
    idx: &ConnectorIndex,
    diagnostic_rendering_authority: DiagnosticRenderingAuthority,
    detail_indexes: &DetailIndexCache,
) -> anyhow::Result<Option<PanelDetailResponse>> {
    let Some(panel) = mv.panels.iter().find(|p| p.id == panel_id) else {
        return Ok(None);
    };
    let mate_to_mv = &detail_indexes_for(detail_indexes, fabric, mv)?.mate_to_mv;
    // The materialized panel carries both exact face profiles; the detail
    // projection is self-contained and never reopens FabricDef for them.
    let back_positions = panel.back_positions.unwrap_or(panel.positions);

    let strands = Vec::new();
    let wiring = build_panel_wiring(panel_id, fabric, idx, mate_to_mv)?;

    Ok(Some(PanelDetailResponse {
        diagnostic_rendering_authority,
        id: panel.id.clone(),
        rack_id: panel.rack_id.clone(),
        positions: panel.positions,
        back_positions,
        connector_type: panel.connector_type.clone(),
        front_connector_type: panel.side_profile_label(true),
        back_connector_type: panel.side_profile_label(false),
        panel_type: panel.panel_type.clone(),
        label: panel.label.clone(),
        ports_front: panel.ports_front.clone(),
        ports_back: panel.ports_back.clone(),
        strands,
        wiring,
    }))
}

/// Reconstruct front→back wiring links for a panel.
///
/// Uses the panel's declared wiring pattern instead of assuming same-index
/// front/back pairs. Cable/peer info comes from mate_key pairing.
fn build_panel_wiring(
    panel_id: &str,
    fabric: &FabricDef,
    idx: &ConnectorIndex,
    mate_to_mv: &HashMap<String, String>,
) -> anyhow::Result<Vec<PanelWiringLink>> {
    let Some(panel) = fabric.panels.iter().find(|p| p.id == panel_id) else {
        anyhow::bail!("panel '{}' is missing from the physical fabric", panel_id);
    };
    let connectors = &fabric.connectors;
    let wiring_pattern = panel_wiring_pattern(panel)?;
    let back_positions = panel.back_positions.unwrap_or(panel.positions);
    let mut wiring = Vec::new();

    for front_pos in 0..panel.positions {
        for back_pos in wiring_pattern
            .map_front_to_back(front_pos, panel.positions, back_positions)?
            .into_iter()
        {
            let front_id = panel_connector_id(panel_id, front_pos, PanelSide::Front).to_string();
            let back_id = panel_connector_id(panel_id, back_pos, PanelSide::Back).to_string();
            let (front_cable_id, front_strand_count, front_peer) =
                cable_info_for_connector(&front_id, idx, connectors, mate_to_mv)?;
            let (back_cable_id, back_strand_count, back_peer) =
                cable_info_for_connector(&back_id, idx, connectors, mate_to_mv)?;

            wiring.push(PanelWiringLink {
                front_position: front_pos,
                back_position: back_pos,
                front_cable_id,
                front_peer,
                back_cable_id,
                back_peer,
                strand_count: front_strand_count.or(back_strand_count),
            });
        }
    }

    Ok(wiring)
}

fn cable_info_for_connector(
    connector_id: &str,
    idx: &ConnectorIndex,
    connectors: &[ConnectorDef],
    mate_to_mv: &HashMap<String, String>,
) -> anyhow::Result<(Option<String>, Option<u16>, Option<String>)> {
    if let Some((end, mate_key)) = idx.by_id.get(connector_id).and_then(|&connector_index| {
        idx.mated_end(connector_index)
            .map(|end| (end, connectors[connector_index].mate_key.as_deref()))
    }) {
        let mate_key = mate_key.expect("indexed mated connector carries its mate key");
        let peer_port = connectors[end.peer_index].bind_port.clone();
        Ok((
            Some(public_cable_id(mate_key, mate_to_mv)?.to_string()),
            Some(end.strands),
            peer_port,
        ))
    } else {
        Ok((None, None, None))
    }
}

fn public_cable_id<'a>(
    mate_key: &str,
    mate_to_mv: &'a HashMap<String, String>,
) -> anyhow::Result<&'a str> {
    mate_to_mv.get(mate_key).map(String::as_str).ok_or_else(|| {
        anyhow::anyhow!(
            "physical route mate key '{}' has no exact materialized cable identity",
            mate_key
        )
    })
}

fn route_cable_ids(
    route: &PhysicalRoute,
    mate_to_mv: &HashMap<String, String>,
) -> anyhow::Result<(Vec<String>, Vec<String>)> {
    let mut cable_ids = Vec::new();
    let mut trunk_ids = Vec::new();
    for segment in &route.segments {
        let PhysicalRouteSegment::Cable { mate_key, role, .. } = segment else {
            continue;
        };
        let cable_id = public_cable_id(mate_key, mate_to_mv)?.to_string();
        cable_ids.push(cable_id.clone());
        if *role == PhysicalCableRole::Trunk {
            trunk_ids.push(cable_id);
        }
    }
    Ok((cable_ids, trunk_ids))
}

fn panel_wiring_pattern(panel: &PatchPanelDef) -> anyhow::Result<&WiringPattern> {
    panel.wiring.as_ref().ok_or_else(|| {
        anyhow::anyhow!(
            "patch panel '{}' is missing required wiring metadata",
            panel.id
        )
    })
}

use fabric_model::connector_id::{panel_face as panel_connector_id, PanelSide};

/// Whole-model lookup maps shared by the panel, switch and compute detail
/// builders. They depend only on the immutable fabric and materialized view,
/// so a context builds them once and every request borrows them.
#[derive(Debug)]
pub(crate) struct DetailIndexes {
    /// Connector mate key to public materialized cable id.
    mate_to_mv: HashMap<String, String>,
    /// Direct assembly legs have no two-ended mate key.
    assembly_ports: HashMap<String, AssemblyPortDetail>,
    /// Logical port path to the first peer path of its connection.
    logical_peers: HashMap<String, String>,
    /// Exact authored graph port to its connection's medium; an error when two
    /// connections disagree about one port.
    port_to_medium: Result<HashMap<String, CableMedium>, String>,
    /// Exact authored graph port to (owning device path, owning device name); an
    /// error when a port has two device owners.
    port_device_names: Result<HashMap<String, (String, String)>, String>,
}

#[derive(Debug)]
struct AssemblyPortDetail {
    cable_id: String,
    connector_type: Option<String>,
    strands: u16,
}

pub(crate) type DetailIndexCache = OnceLock<Result<DetailIndexes, String>>;

thread_local! {
    static DETAIL_INDEX_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Number of [`DetailIndexes`] builds on this thread: a guard that a context
/// builds them once, not once per request.
pub fn detail_index_builds() -> usize {
    DETAIL_INDEX_BUILDS.with(std::cell::Cell::get)
}

fn detail_indexes_for<'a>(
    cache: &'a DetailIndexCache,
    fabric: &FabricDef,
    mv: &MaterializedView,
) -> anyhow::Result<&'a DetailIndexes> {
    cache
        .get_or_init(|| DetailIndexes::build(fabric, mv).map_err(|error| format!("{error:#}")))
        .as_ref()
        .map_err(|reason| anyhow::anyhow!("{reason}"))
}

impl DetailIndexes {
    fn build(fabric: &FabricDef, mv: &MaterializedView) -> anyhow::Result<Self> {
        DETAIL_INDEX_BUILDS.with(|builds| builds.set(builds.get() + 1));
        let mate_to_mv = exact_materialized_cable_ids_by_mate_key(mv)?
            .into_iter()
            .map(|(mate_key, id)| (mate_key.to_string(), id.to_string()))
            .collect();
        let mut logical_peers = HashMap::with_capacity(fabric.connections.len() * 2);
        for connection in &fabric.connections {
            logical_peers
                .entry(connection.src_path.clone())
                .or_insert_with(|| connection.dst_path.clone());
            logical_peers
                .entry(connection.dst_path.clone())
                .or_insert_with(|| connection.src_path.clone());
        }
        Ok(Self {
            mate_to_mv,
            assembly_ports: Self::build_assembly_ports(fabric)?,
            logical_peers,
            port_to_medium: Self::build_port_to_medium(fabric).map_err(|e| format!("{e:#}")),
            port_device_names: Self::build_port_device_names(mv).map_err(|e| format!("{e:#}")),
        })
    }

    fn build_assembly_ports(
        fabric: &FabricDef,
    ) -> anyhow::Result<HashMap<String, AssemblyPortDetail>> {
        use fabric_model::cable_assembly::AssemblyTermination;

        let assemblies: HashMap<_, _> = fabric
            .cable_assemblies
            .iter()
            .filter(|assembly| assembly.members.is_empty())
            .map(|assembly| (assembly.id.as_str(), assembly))
            .collect();
        let mut ports = HashMap::new();
        if assemblies.is_empty() {
            return Ok(ports);
        }
        // The immutable diagnostic connector context has validated the
        // assembly's active pairs, connector catalog and connection rows.
        for connection in &fabric.connections {
            let [segment] = connection.segment_cable_ids.as_slice() else {
                continue;
            };
            let Some(assembly) = assemblies.get(segment.as_str()) else {
                continue;
            };
            for port in [&connection.src_path, &connection.dst_path] {
                let mut ends = assembly.terminals.iter().filter(|terminal| {
                    matches!(&terminal.termination, AssemblyTermination::Mated { lane_ports, .. }
                        if lane_ports.contains(port))
                });
                let terminal = ends
                    .next()
                    .with_context(|| format!("assembly {segment} has no mated lane {port}"))?;
                anyhow::ensure!(
                    ends.next().is_none(),
                    "assembly {segment} has ambiguous lane {port}"
                );
                let previous = ports.insert(
                    port.clone(),
                    AssemblyPortDetail {
                        cable_id: segment.clone(),
                        connector_type: terminal.connector_type.clone(),
                        strands: connection.positions,
                    },
                );
                anyhow::ensure!(
                    previous.is_none(),
                    "multiple assembly legs hold logical port {port}"
                );
            }
        }
        let mut seen = HashSet::new();
        for connection in &fabric.connections {
            for port in [&connection.src_path, &connection.dst_path] {
                anyhow::ensure!(
                    !ports.contains_key(port.as_str()) || seen.insert(port.as_str()),
                    "multiple physical routes hold assembly port {port}"
                );
            }
        }
        Ok(ports)
    }

    fn build_port_to_medium(fabric: &FabricDef) -> anyhow::Result<HashMap<String, CableMedium>> {
        let mut port_to_medium: HashMap<String, CableMedium> = HashMap::new();
        for conn in &fabric.connections {
            for path in [conn.src_path.as_str(), conn.dst_path.as_str()] {
                if let Some(previous) = port_to_medium.insert(path.to_string(), conn.medium) {
                    anyhow::ensure!(
                        previous == conn.medium,
                        "logical port '{}' has contradictory exact media {:?} and {:?}",
                        path,
                        previous,
                        conn.medium
                    );
                }
            }
        }
        Ok(port_to_medium)
    }

    /// Port paths are opaque identities; a dotted suffix is not ownership evidence.
    fn build_port_device_names(
        mv: &MaterializedView,
    ) -> anyhow::Result<HashMap<String, (String, String)>> {
        let mut port_device_names: HashMap<String, (String, String)> = HashMap::new();
        for device in &mv.devices {
            for port in device.all_ports() {
                if let Some((previous_path, previous_name)) = port_device_names.insert(
                    port.path.clone(),
                    (device.path.clone(), device.name.clone()),
                ) {
                    anyhow::ensure!(
                        previous_path == device.path,
                        "materialized port '{}' has ambiguous device owners '{}' ({}) and '{}' ({})",
                        port.path,
                        previous_name,
                        previous_path,
                        device.name,
                        device.path
                    );
                }
            }
        }
        Ok(port_device_names)
    }

    fn port_to_medium(&self) -> anyhow::Result<&HashMap<String, CableMedium>> {
        self.port_to_medium
            .as_ref()
            .map_err(|reason| anyhow::anyhow!("{reason}"))
    }

    fn port_device_names(&self) -> anyhow::Result<&HashMap<String, (String, String)>> {
        self.port_device_names
            .as_ref()
            .map_err(|reason| anyhow::anyhow!("{reason}"))
    }
}

// ─── Switch Detail Builder ───────────────────────────────────

/// Build switch detail from the exact fabric bound to a diagnostic index.
pub fn diagnose_switch_detail(
    switch_path: &str,
    context: &DiagnosticRenderingContext,
) -> anyhow::Result<Option<SwitchDetailResponse>> {
    switch_detail(
        switch_path,
        context.fabric_for_diagnostic_rendering(),
        context.materialized_for_diagnostic_rendering(),
        context.connector_index().index_for_diagnostic_rendering(),
        context.diagnostic_rendering_authority(),
        &context.detail_indexes,
    )
}

pub(crate) fn switch_detail(
    switch_path: &str,
    fabric: &FabricDef,
    mv: &MaterializedView,
    idx: &ConnectorIndex,
    diagnostic_rendering_authority: DiagnosticRenderingAuthority,
    detail_indexes: &DetailIndexCache,
) -> anyhow::Result<Option<SwitchDetailResponse>> {
    let sw = fabric
        .switches
        .iter()
        .find(|s| s.path == switch_path)
        .or_else(|| {
            fabric
                .groups
                .iter()
                .flat_map(|g| g.switches.iter())
                .find(|s| s.path == switch_path)
        });
    let Some(sw) = sw else {
        return Ok(None);
    };

    let connectors = &fabric.connectors;
    let indexes = detail_indexes_for(detail_indexes, fabric, mv)?;
    let mate_to_mv = &indexes.mate_to_mv;
    let logical_peers = &indexes.logical_peers;
    let port_to_medium = indexes.port_to_medium()?;
    let port_device_names = indexes.port_device_names()?;
    // One panel index for every port of this device (RT-ARCH-760).
    let tracer = RouteTracer::new(fabric, idx)?;

    let mut ports = Vec::new();
    for port in &sw.ports {
        let mut connected_to = logical_peers.get(port.path.as_str()).cloned();
        let mut cable_id = None;
        let mut cable_ids = Vec::new();
        let mut trunk_cable_ids = Vec::new();
        let mut connector_type = None;
        let mut strand_count = None;
        let mut medium = None;
        let mut peer_device_name = None;

        if let Some(assembly) = indexes.assembly_ports.get(&port.path) {
            cable_id = Some(assembly.cable_id.clone());
            cable_ids.push(assembly.cable_id.clone());
            connector_type = assembly.connector_type.clone();
            strand_count = Some(assembly.strands);
            peer_device_name = connected_to
                .as_deref()
                .and_then(|port| port_device_names.get(port).map(|(_, name)| name.clone()));
        } else {
            if let Some(route) = tracer.port(&port.path)? {
                (cable_ids, trunk_cable_ids) = route_cable_ids(&route, mate_to_mv)?;
                if connected_to.is_none() {
                    connected_to = Some(route.end_port);
                }
            }

            // O(1) connector lookup by bind_port
            if let Some(port_ref) = idx.port_ref(port.path.as_str()) {
                let connector = &connectors[port_ref.connector_index];
                connector_type = Some(connector.connector_type.clone());
                // O(1) ordinal cable lookup (from exact mate_key pairing)
                if let Some(end) = idx.mated_end(port_ref.connector_index) {
                    let mate_key = connector
                        .mate_key
                        .as_deref()
                        .expect("indexed mated connector carries its mate key");
                    cable_id = Some(public_cable_id(mate_key, mate_to_mv)?.to_string());
                    strand_count = Some(end.strands);
                    if connected_to.is_none() {
                        connected_to = idx
                            .logical_port_for_connector(
                                end.peer_index,
                                port_ref.lane_ordinal,
                                fabric,
                            )
                            .map(str::to_string);
                    }
                }

                peer_device_name = connected_to
                    .as_deref()
                    .and_then(|port| port_device_names.get(port).map(|(_, name)| name.clone()));

                // Medium is evidence about a mated cable, not the structural connector.
                medium = connector.medium.map(format_medium);
            }
        }

        // An unplugged structural connector has no medium; an exact authored
        // ConnectionDef may still provide the logical port's cable medium.
        if medium.is_none() {
            if let Some(&m) = port_to_medium.get(port.path.as_str()) {
                medium = Some(format_medium(m));
            }
        }

        let direction = match port.direction {
            PortDirection::Up => "up",
            PortDirection::Down => "down",
            PortDirection::Fabric => "fabric",
        };

        ports.push(SwitchPort {
            index: port.index,
            path: port.path.clone(),
            connected_to,
            cable_id,
            trunk_cable_ids,
            cable_ids,
            connector_type,
            strand_count,
            direction: direction.to_string(),
            medium,
            peer_device_name,
        });
    }

    let transceivers = build_switch_transceiver_groups(sw, mv, idx, connectors, &ports)?;
    let physical_port_count = if transceivers.is_empty() {
        sw.num_ports
    } else {
        transceivers.len() as u32
    };

    Ok(Some(SwitchDetailResponse {
        diagnostic_rendering_authority,
        path: sw.path.clone(),
        name: sw.name.clone(),
        tier: sw.tier.clone(),
        num_ports: physical_port_count,
        ports,
        faceplate: build_switch_faceplate(sw, physical_port_count),
        transceivers,
    }))
}

fn build_switch_transceiver_groups(
    sw: &fabric_model::SwitchDef,
    mv: &MaterializedView,
    idx: &ConnectorIndex,
    connectors: &[ConnectorDef],
    ports: &[SwitchPort],
) -> anyhow::Result<Vec<SwitchTransceiverGroup>> {
    let port_by_path: HashMap<&str, &SwitchPort> = ports
        .iter()
        .map(|port| (port.path.as_str(), port))
        .collect();
    let mut groups = Vec::new();
    for transceiver in &mv.transceivers {
        let bound_port = port_by_path.get(transceiver.bind_port.as_str()).copied();
        match (transceiver.device_path.as_deref(), bound_port) {
            (Some(owner), Some(_)) if owner != sw.path => {
                anyhow::bail!(
                    "transceiver '{}' has contradictory owner '{}' and bind_port '{}' on switch '{}'",
                    transceiver.id,
                    owner,
                    transceiver.bind_port,
                    sw.path
                );
            }
            (Some(owner), None) if owner == sw.path => {
                anyhow::bail!(
                    "transceiver '{}' names switch '{}' as owner but bind_port '{}' is not one of its exact ports",
                    transceiver.id,
                    sw.path,
                    transceiver.bind_port
                );
            }
            (Some(owner), None) if owner != sw.path => continue,
            (None, None) => continue,
            _ => {}
        }

        let breakout_connectors = transceiver
            .connectors
            .iter()
            .enumerate()
            .map(|(connector_index, connector_ref)| {
                let lane_ports = transceiver
                    .connector_lane_ports
                    .get(connector_index)
                    .filter(|ports| !ports.is_empty())
                    .cloned()
                    .unwrap_or_else(|| vec![connector_ref.clone()]);
                lane_ports
                    .iter()
                    .find_map(|lane_port| port_by_path.get(lane_port.as_str()).copied())
                    .or_else(|| {
                        switch_port_for_transceiver_connector(
                            connector_ref,
                            idx,
                            connectors,
                            &port_by_path,
                        )
                    })
                    .map(|port| {
                        let mut detail = switch_transceiver_connector(
                            connector_index as u32,
                            breakout_label(connector_index),
                            port,
                            lane_ports,
                        );
                        if detail.connector_type.is_none() {
                            detail.connector_type =
                                transceiver.connector_types.get(connector_index).cloned();
                        }
                        detail
                    })
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "transceiver '{}' connector {} has no exact port on switch '{}'",
                            transceiver.id,
                            connector_index,
                            sw.path
                        )
                    })
            })
            .collect::<anyhow::Result<Vec<_>>>()?;

        if breakout_connectors.is_empty() {
            continue;
        }

        let port_index = match transceiver.port_index {
            Some(port_index) => port_index,
            None if transceiver.connector_lane_ports.is_empty()
                && transceiver.connectors.len() == 1 =>
            {
                bound_port
                    .expect("owner match without a bound port was rejected above")
                    .index
            }
            None => {
                anyhow::bail!(
                    "transceiver '{}' requires exact port_index for multi-face or lane-mode ownership",
                    transceiver.id
                );
            }
        };

        groups.push(SwitchTransceiverGroup {
            port_index,
            port_label: transceiver
                .port_label
                .clone()
                .unwrap_or_else(|| (port_index + 1).to_string()),
            bind_port: transceiver.bind_port.clone(),
            transceiver_id: transceiver.id.clone(),
            catalog_ref: transceiver.catalog_ref.clone(),
            form_factor: transceiver.form_factor.clone(),
            connectors: breakout_connectors,
        });
    }

    groups.sort_by_key(|group| group.port_index);
    Ok(groups)
}

fn switch_port_for_transceiver_connector<'a>(
    connector_ref: &str,
    idx: &ConnectorIndex,
    connectors: &[ConnectorDef],
    port_by_path: &HashMap<&'a str, &'a SwitchPort>,
) -> Option<&'a SwitchPort> {
    if let Some(port) = port_by_path.get(connector_ref) {
        return Some(*port);
    }

    idx.by_id
        .get(connector_ref)
        .and_then(|&connector_index| connectors.get(connector_index))
        .and_then(|connector| connector.bind_port.as_deref())
        .and_then(|bind_port| port_by_path.get(bind_port).copied())
}

fn switch_part_number(sw: &fabric_model::SwitchDef) -> Option<&str> {
    sw.part.as_ref().map(|part| part.part_number.as_str())
}

fn breakout_label(index: usize) -> String {
    if index < 26 {
        ((b'A' + index as u8) as char).to_string()
    } else {
        (index + 1).to_string()
    }
}

fn switch_transceiver_connector(
    connector_index: u32,
    label: String,
    port: &SwitchPort,
    lane_ports: Vec<String>,
) -> SwitchTransceiverConnector {
    SwitchTransceiverConnector {
        connector_index,
        label,
        port_index: port.index,
        path: port.path.clone(),
        lane_ports,
        connected_to: port.connected_to.clone(),
        cable_id: port.cable_id.clone(),
        cable_ids: port.cable_ids.clone(),
        trunk_cable_ids: port.trunk_cable_ids.clone(),
        connector_type: port.connector_type.clone(),
        strand_count: port.strand_count,
        direction: port.direction.clone(),
        medium: port.medium.clone(),
        peer_device_name: port.peer_device_name.clone(),
    }
}

fn build_switch_faceplate(
    sw: &fabric_model::SwitchDef,
    port_count: u32,
) -> Option<SwitchFaceplate> {
    let part_number = switch_part_number(sw);

    // A faceplate is a physical claim. Emit one only for a typed catalog
    // record whose byte-exact product identity and physical cage count match.
    // Product-to-layout policy lives in the versioned catalog, not here.
    let record = fabric_model::device_geometry::faceplate_layout(part_number?, port_count)?;
    let ports = record
        .cages
        .iter()
        .zip(0u32..)
        .map(|(&[row, column], index)| SwitchFaceplatePort {
            index,
            label: (index + 1).to_string(),
            row,
            column,
        })
        .collect();

    Some(SwitchFaceplate {
        layout: record.layout.clone(),
        rows: record.rows,
        columns: record.columns,
        numbering: record.numbering.clone(),
        image_url: record.image.as_ref().map(|image| image.url.clone()),
        image_alt: record.image.as_ref().map(|image| image.alt.clone()),
        catalog_format: fabric_model::device_geometry::FACEPLATE_LAYOUT_FORMAT.to_string(),
        review_state: record.provenance.review_state.as_str().to_string(),
        ports,
    })
}

// ─── Compute Detail Builder ──────────────────────────────────

/// Build compute detail from the exact fabric bound to a diagnostic index.
pub fn diagnose_compute_detail(
    compute_path: &str,
    context: &DiagnosticRenderingContext,
) -> anyhow::Result<Option<ComputeDetailResponse>> {
    compute_detail(
        compute_path,
        context.fabric_for_diagnostic_rendering(),
        context.materialized_for_diagnostic_rendering(),
        context.connector_index().index_for_diagnostic_rendering(),
        context.diagnostic_rendering_authority(),
        &context.nvlink_owners,
        &context.detail_indexes,
    )
}

pub(crate) fn compute_detail(
    compute_path: &str,
    fabric: &FabricDef,
    mv: &MaterializedView,
    idx: &ConnectorIndex,
    diagnostic_rendering_authority: DiagnosticRenderingAuthority,
    nvlink_owners: &NvlinkOwners,
    detail_indexes: &DetailIndexCache,
) -> anyhow::Result<Option<ComputeDetailResponse>> {
    let comp = fabric
        .computes
        .iter()
        .find(|c| c.path == compute_path)
        .or_else(|| {
            fabric
                .groups
                .iter()
                .flat_map(|g| g.computes.iter())
                .find(|c| c.path == compute_path)
        });
    let Some(comp) = comp else {
        return Ok(None);
    };

    let connectors = &fabric.connectors;
    let indexes = detail_indexes_for(detail_indexes, fabric, mv)?;
    let mate_to_mv = &indexes.mate_to_mv;
    let logical_peers = &indexes.logical_peers;
    // One panel index for every port of this device (RT-ARCH-760).
    let tracer = RouteTracer::new(fabric, idx)?;

    let mut nics = Vec::new();
    for port in &comp.ports {
        let mut connected_to = logical_peers.get(port.path.as_str()).cloned();
        let mut cable_id = None;
        let mut cable_ids = Vec::new();
        let mut trunk_cable_ids = Vec::new();
        let mut connector_type = None;
        let mut strand_count = None;
        let mut cable_label = None;

        if let Some(assembly) = indexes.assembly_ports.get(&port.path) {
            cable_id = Some(assembly.cable_id.clone());
            cable_ids.push(assembly.cable_id.clone());
            connector_type = assembly.connector_type.clone();
            strand_count = Some(assembly.strands);
        } else {
            if let Some(route) = tracer.port(&port.path)? {
                (cable_ids, trunk_cable_ids) = route_cable_ids(&route, mate_to_mv)?;
                if connected_to.is_none() {
                    connected_to = Some(route.end_port);
                }
            }

            // O(1) connector lookup by bind_port
            if let Some(port_ref) = idx.port_ref(port.path.as_str()) {
                let connector = &connectors[port_ref.connector_index];
                connector_type = Some(connector.connector_type.clone());
                cable_label = connector.label.clone();
                // O(1) ordinal cable lookup (from exact mate_key pairing)
                if let Some(end) = idx.mated_end(port_ref.connector_index) {
                    let mate_key = connector
                        .mate_key
                        .as_deref()
                        .expect("indexed mated connector carries its mate key");
                    cable_id = Some(public_cable_id(mate_key, mate_to_mv)?.to_string());
                    strand_count = Some(end.strands);
                    if connected_to.is_none() {
                        connected_to = idx
                            .logical_port_for_connector(
                                end.peer_index,
                                port_ref.lane_ordinal,
                                fabric,
                            )
                            .map(str::to_string);
                    }
                }
            }
        }

        nics.push(ComputeNic {
            index: port.index,
            port_path: port.path.clone(),
            connected_to,
            cable_id,
            trunk_cable_ids,
            cable_ids,
            connector_type,
            strand_count,
            cable_label,
        });
    }

    let nvlink_summary = exact_nvlink_summary(fabric, comp, nvlink_owners)?;

    Ok(Some(ComputeDetailResponse {
        diagnostic_rendering_authority,
        path: comp.path.clone(),
        name: comp.name.clone(),
        num_nics: comp.num_nics,
        nics,
        nvlink_summary,
    }))
}

/// NVLink port ownership of one immutable fabric, derived once on first use.
pub(crate) type NvlinkOwners = OnceLock<Result<BTreeMap<String, NvlinkPortOwner>, String>>;

/// One NVLink connection seen from one of its GPU ends.
struct ExactNvlinkConnection<'a> {
    gpu_path: &'a str,
    gpu_port: Cow<'a, str>,
    peer_kind: NvLinkPeerKind,
    peer_path: &'a str,
    peer_port: Cow<'a, str>,
}

/// Build NVLink detail from typed native evidence.
///
/// Chip kinds come from the typed graph hierarchy; endpoint owners come from
/// [`fabric_model::nvlink_projection::NvlinkProjection`] (exported-terminal
/// bindings and device forwarding, scoped by the NVLink switch tier); and
/// incidence comes from internal-topology logical links and internal fabric
/// links that touch one of the compute's NVLink ports. Cable medium and
/// display-path spelling do not enter the decision. A `FabricDef` without
/// hierarchy evidence reports no summary; contradictory or untyped evidence
/// is an error.
fn exact_nvlink_summary(
    fabric: &FabricDef,
    comp: &ComputeDef,
    nvlink_owners: &NvlinkOwners,
) -> anyhow::Result<Option<NvLinkSummary>> {
    if fabric.graph_hierarchy.is_empty() {
        return Ok(None);
    }
    let hierarchy =
        GraphHierarchyIndex::build(&fabric.graph_hierarchy).map_err(anyhow::Error::msg)?;
    let chips: Vec<_> = hierarchy
        .descendants(&comp.path, None)
        .map_err(anyhow::Error::msg)?
        .into_iter()
        .filter(|node| matches!(node.kind, NodeKind::Gpu | NodeKind::NvSwitch))
        .collect();
    if chips.is_empty() {
        return Ok(None);
    }
    let chip_kinds: HashMap<&str, &NodeKind> = chips
        .iter()
        .map(|node| (node.path.as_str(), &node.kind))
        .collect();
    let view = fabric.internal_topology.as_ref().ok_or_else(|| {
        anyhow::anyhow!(
            "typed NVLink chips under '{}' have no internal topology evidence",
            comp.path
        )
    })?;

    let ours: HashSet<ScopedPath<'_>> = comp
        .nvlink_ports
        .iter()
        .map(|port| ScopedPath::from(port.path.as_str()))
        .collect();
    let logical = view
        .logical_links
        .iter()
        .map(|link| (link.from_port, link.to_port));
    let physical = view.fabric_links.iter().map(|link| {
        (
            ScopedPath::from(link.from_port.as_str()),
            ScopedPath::from(link.to_port.as_str()),
        )
    });

    let mut owners = None;
    let mut nvlink_connections = Vec::new();
    let mut nvlink_links = 0usize;
    for (from, to) in logical.chain(physical) {
        let (from_ours, to_ours) = (ours.contains(&from), ours.contains(&to));
        if !from_ours && !to_ours {
            continue;
        }
        let owners = match owners {
            Some(owners) => owners,
            None => *owners.insert(
                nvlink_owners
                    .get_or_init(|| {
                        fabric
                            .nvlink_projection()
                            .map(|projection| projection.ports.clone())
                    })
                    .as_ref()
                    .map_err(|error| anyhow::anyhow!("{error}"))?,
            ),
        };
        let (from, to) = (from.as_cow(), to.as_cow());
        let endpoint = |port: &str, compute_side: bool| -> anyhow::Result<(&str, &NodeKind)> {
            let owner = owners.get(port).ok_or_else(|| {
                anyhow::anyhow!(
                    "NVLink link '{from}' -> '{to}' at '{}' has endpoint '{port}' without typed \
                     NVLink ownership",
                    comp.path
                )
            })?;
            if compute_side {
                let (path, kind) =
                    chip_kinds
                        .get_key_value(owner.path.as_str())
                        .ok_or_else(|| {
                            anyhow::anyhow!(
                            "NVLink link '{from}' -> '{to}' at '{}' has endpoint '{port}' owned \
                             by '{}' outside the compute's typed chips",
                            comp.path,
                            owner.path
                        )
                        })?;
                Ok((*path, *kind))
            } else {
                let node = hierarchy.node(&owner.path).map_err(anyhow::Error::msg)?;
                Ok((node.path.as_str(), &node.kind))
            }
        };
        let (from_owner, from_kind) = endpoint(&from, from_ours)?;
        let (to_owner, to_kind) = endpoint(&to, to_ours)?;
        match (from_kind, to_kind) {
            (NodeKind::Gpu, NodeKind::NvSwitch) => nvlink_connections.push(ExactNvlinkConnection {
                gpu_path: from_owner,
                gpu_port: from,
                peer_kind: NvLinkPeerKind::Nvswitch,
                peer_path: to_owner,
                peer_port: to,
            }),
            (NodeKind::NvSwitch, NodeKind::Gpu) => nvlink_connections.push(ExactNvlinkConnection {
                gpu_path: to_owner,
                gpu_port: to,
                peer_kind: NvLinkPeerKind::Nvswitch,
                peer_path: from_owner,
                peer_port: from,
            }),
            // An NVLink bridge is listed under each of this compute's GPUs it
            // joins, with the other GPU as its peer; it is one link.
            (NodeKind::Gpu, NodeKind::Gpu) => {
                if from_ours {
                    nvlink_connections.push(ExactNvlinkConnection {
                        gpu_path: from_owner,
                        gpu_port: from.clone(),
                        peer_kind: NvLinkPeerKind::Gpu,
                        peer_path: to_owner,
                        peer_port: to.clone(),
                    });
                }
                if to_ours {
                    nvlink_connections.push(ExactNvlinkConnection {
                        gpu_path: to_owner,
                        gpu_port: to,
                        peer_kind: NvLinkPeerKind::Gpu,
                        peer_path: from_owner,
                        peer_port: from,
                    });
                }
            }
            _ => anyhow::bail!(
                "NVLink link '{from}' -> '{to}' at '{}' does not join a typed GPU to a typed \
                 NVSwitch or GPU",
                comp.path
            ),
        }
        nvlink_links += 1;
    }

    let gpus: Vec<GpuDetail> = chips
        .iter()
        .filter(|node| node.kind == NodeKind::Gpu)
        .enumerate()
        .map(|(index, node)| GpuDetail {
            index: index as u32,
            path: node.path.clone(),
            nvlink_connections: nvlink_connections
                .iter()
                .filter(|exact| exact.gpu_path == node.path)
                .map(|exact| {
                    let nvswitch = exact.peer_kind == NvLinkPeerKind::Nvswitch;
                    NvLinkConnection {
                        gpu_port: exact.gpu_port.to_string(),
                        peer_kind: exact.peer_kind,
                        peer_path: exact.peer_path.to_string(),
                        peer_port: exact.peer_port.to_string(),
                        nvswitch_path: nvswitch.then(|| exact.peer_path.to_string()),
                        nvswitch_port: nvswitch.then(|| exact.peer_port.to_string()),
                    }
                })
                .collect(),
        })
        .collect();
    let nvswitches: Vec<NvSwitchDetail> = chips
        .iter()
        .filter(|node| node.kind == NodeKind::NvSwitch)
        .enumerate()
        .map(|(index, node)| NvSwitchDetail {
            index: index as u32,
            path: node.path.clone(),
            connected_gpu_count: nvlink_connections
                .iter()
                .filter(|exact| {
                    exact.peer_kind == NvLinkPeerKind::Nvswitch && exact.peer_path == node.path
                })
                .map(|exact| exact.gpu_path)
                .collect::<HashSet<_>>()
                .len() as u32,
        })
        .collect();

    Ok(Some(NvLinkSummary {
        gpu_count: gpus.len() as u32,
        nvswitch_count: nvswitches.len() as u32,
        total_nvlink_lanes: u32::try_from(nvlink_links)
            .map_err(|_| anyhow::anyhow!("NVLink connection count exceeds u32"))?,
        gpus,
        nvswitches,
    }))
}

fn format_medium(m: CableMedium) -> String {
    match m {
        CableMedium::Fiber => "fiber".to_string(),
        CableMedium::Copper => "copper".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::materialization::{materialize, materialize_base_only};
    use crate::physical_routes::{trace_physical_route_from_connector, validate_physical_routes};
    use fabric_model::schema::NodeKind;
    use fabric_model::{
        ComputeDef, ConnectionDef, ConnectorDef, GraphHierarchyNodeDef, GroupDef, PartSpec,
        PatchPanelDef, PortDef, PortDirection, SwitchDef, TransceiverDef,
    };

    fn hierarchy_node(
        local_id: &str,
        path: &str,
        parent_path: Option<&str>,
        kind: NodeKind,
        traversal_order: u32,
    ) -> GraphHierarchyNodeDef {
        GraphHierarchyNodeDef {
            local_id: local_id.to_string(),
            path: path.to_string(),
            parent_path: parent_path.map(str::to_string),
            kind,
            logical_plane_ordinal: None,
            sibling_order: traversal_order,
            traversal_order,
        }
    }

    fn switch_with_exact_port(path: &str, tier: &str, port_path: &str) -> SwitchDef {
        SwitchDef {
            name: path.to_string(),
            path: path.to_string(),
            tier: tier.to_string(),
            num_ports: 1,
            ports: vec![PortDef {
                index: 0,
                path: port_path.to_string(),
                direction: PortDirection::Fabric,
            }],
            height_u: Some(1),
            ..SwitchDef::default()
        }
    }

    /// The 800G lane fixture compiled from native Verilog: one 8-lane NIC
    /// face per MPO, cabled directly or through MPO-to-LC panels. Returns the
    /// fabric, its materialized view and the compute path.
    #[cfg(feature = "verilog")]
    fn native_lane_fabric(through_panels: bool) -> (FabricDef, MaterializedView, &'static str) {
        let (fixture, compute) = if through_panels {
            ("tests/fixtures/verilog/lane-trace-panels", "SRC/node")
        } else {
            ("tests/fixtures/verilog/lane-trace-direct", "RACK/node")
        };
        let (fabric, mv, _) = native_nvlink::compiled(fixture);
        (fabric, mv, compute)
    }

    fn switch_ports(path: &str, num_ports: u32) -> Vec<PortDef> {
        (0..num_ports)
            .map(|index| PortDef {
                index,
                path: format!("{}.p{}", path, index),
                direction: PortDirection::default(),
            })
            .collect()
    }

    fn retain_exact_switch_hierarchy(fabric: &mut FabricDef) {
        fabric.graph_hierarchy = fabric
            .switches
            .iter()
            .enumerate()
            .map(|(index, switch)| {
                hierarchy_node(
                    &switch.name,
                    &switch.path,
                    None,
                    NodeKind::Switch,
                    index as u32,
                )
            })
            .collect();
    }

    fn aria_part() -> PartSpec {
        PartSpec {
            manufacturer: String::new(),
            part_number: "ARIA-SW-800G-64-TH5-ACF".to_string(),
            sku: None,
            vendor: None,
            model: Some("ARIA-SW-800G-64-TH5-ACF".to_string()),
            description: None,
            uom: "each".to_string(),
            qty: 1,
            tags: Vec::new(),
            unit_price: None,
            currency: None,
        }
    }

    fn add_explicit_aria_transceivers(fabric: &mut FabricDef, switch_path: &str) {
        for port_index in 0..64 {
            let first = port_index * 2;
            let connector_ids = vec![
                format!("{switch_path}.p{first}"),
                format!("{switch_path}.p{}", first + 1),
            ];
            fabric.transceivers.push(TransceiverDef {
                id: format!("{switch_path}.xcvr{port_index}"),
                catalog_ref: None,
                form_factor: Some("OSFP-XD".into()),
                capacity_bps: 800_000_000_000,
                bind_port: connector_ids[0].clone(),
                connector_ids,
                connector_types: vec!["Mpo8".into(), "Mpo8".into()],
                connector_lane_ports: Vec::new(),
                device_path: Some(switch_path.into()),
                port_index: Some(port_index),
                port_label: Some((port_index + 1).to_string()),
                part: None,
            });
        }
    }

    fn direct_connector(
        endpoint: &str,
        bind_port: Option<&str>,
        mate_key: Option<&str>,
    ) -> ConnectorDef {
        ConnectorDef {
            authored_cable_id: None,
            id: fabric_model::connector_id::direct(endpoint, "test-peer"),
            connector_type: "Mpo8".into(),
            bind_port: bind_port.map(str::to_string),
            parent: None,
            parent_index: None,
            position: None,
            mate_key: mate_key.map(str::to_string),
            bundle_name: None,
            label: None,
            label_positions: None,
            length_m: Some(1.0),
            part: None,
            medium: Some(CableMedium::Fiber),
        }
    }

    fn index_error(connectors: &[ConnectorDef]) -> String {
        match ConnectorIndex::build(connectors) {
            Ok(_) => panic!("malformed connectors must be rejected"),
            Err(error) => error.to_string(),
        }
    }

    #[test]
    fn connector_index_rejects_duplicate_ids_and_bind_ports() {
        let first = direct_connector("a", Some("DC.node.nic0"), None);
        let mut duplicate_id = direct_connector("b", Some("DC.node.nic1"), None);
        duplicate_id.id = first.id.clone();
        let error = index_error(&[first.clone(), duplicate_id]);
        assert!(error.contains("duplicate connector id"), "{error}");

        let duplicate_bind = direct_connector("b", Some("DC.node.nic0"), None);
        let error = index_error(&[first, duplicate_bind]);
        assert!(error.contains("duplicate bind_port"), "{error}");
        assert!(error.contains("DC.node.nic0"), "{error}");
    }

    #[test]
    fn fabric_connector_index_rejects_duplicate_port_ownership_before_lookup() {
        let duplicate_port = "opaque-port-identity";
        let mut fabric = FabricDef::default();
        fabric.switches.push(switch_with_exact_port(
            "top-level-switch",
            "leaf",
            duplicate_port,
        ));
        fabric.groups.push(GroupDef {
            name: "group".into(),
            computes: vec![ComputeDef {
                name: "group-compute".into(),
                path: "group-compute".into(),
                num_nics: 1,
                ports: vec![PortDef {
                    index: 0,
                    path: duplicate_port.into(),
                    direction: PortDirection::Fabric,
                }],
                ..ComputeDef::default()
            }],
            ..GroupDef::default()
        });

        let error = ConnectorIndex::build_for_fabric(&fabric)
            .expect_err("all exact port ownership must be validated before lookup")
            .to_string();
        assert!(error.contains(duplicate_port), "{error}");
        assert!(error.contains("top-level-switch"), "{error}");
        assert!(error.contains("group-compute"), "{error}");
    }

    #[test]
    fn exact_port_owner_index_covers_every_inventory_with_one_port_scan() {
        fn exact_ports(prefix: &str, count: u32) -> Vec<PortDef> {
            (0..count)
                .map(|index| PortDef {
                    index,
                    path: format!("{prefix}|{index}"),
                    direction: PortDirection::Fabric,
                })
                .collect()
        }

        let mut fabric = FabricDef::default();
        fabric.switches.push(SwitchDef {
            name: "top-switch".into(),
            path: "top-switch".into(),
            num_ports: 2,
            ports: exact_ports("top-switch-port", 2),
            ..SwitchDef::default()
        });
        fabric.computes.push(ComputeDef {
            name: "top-compute".into(),
            path: "top-compute".into(),
            num_nics: 3,
            ports: exact_ports("top-compute-fabric-port", 3),
            num_nvlink_ports: 5,
            nvlink_ports: exact_ports("top-compute-nvlink-port", 5),
            ..ComputeDef::default()
        });
        fabric.groups.push(GroupDef {
            name: "group".into(),
            switches: vec![SwitchDef {
                name: "group-switch".into(),
                path: "group-switch".into(),
                num_ports: 7,
                ports: exact_ports("group-switch-port", 7),
                ..SwitchDef::default()
            }],
            computes: vec![ComputeDef {
                name: "group-compute".into(),
                path: "group-compute".into(),
                num_nics: 11,
                ports: exact_ports("group-compute-fabric-port", 11),
                num_nvlink_ports: 13,
                nvlink_ports: exact_ports("group-compute-nvlink-port", 13),
                ..ComputeDef::default()
            }],
        });

        let index = ExactPortOwnerIndex::build(&fabric).expect("all exact port owners are unique");
        assert_eq!(index.owner("top-switch-port|1"), Some("top-switch"));
        assert_eq!(
            index.owner("top-compute-fabric-port|2"),
            Some("top-compute")
        );
        assert_eq!(
            index.owner("top-compute-nvlink-port|4"),
            Some("top-compute")
        );
        assert_eq!(index.owner("group-switch-port|6"), Some("group-switch"));
        assert_eq!(
            index.owner("group-compute-fabric-port|10"),
            Some("group-compute")
        );
        assert_eq!(
            index.owner("group-compute-nvlink-port|12"),
            Some("group-compute")
        );
        assert_eq!(index.scanned_port_count, 2 + 3 + 5 + 7 + 11 + 13);
        assert_eq!(index.owners.len(), index.scanned_port_count);
    }

    #[test]
    fn exact_port_owner_index_scans_large_inventory_once() {
        const DEVICE_COUNT: u32 = 1_024;
        const PORTS_PER_DEVICE: u32 = 16;

        let mut fabric = FabricDef::default();
        fabric.switches = (0..DEVICE_COUNT)
            .map(|device_index| {
                let path = format!("opaque-device-{device_index}");
                SwitchDef {
                    name: path.clone(),
                    path: path.clone(),
                    tier: "leaf".into(),
                    num_ports: PORTS_PER_DEVICE,
                    ports: switch_ports(&path, PORTS_PER_DEVICE),
                    ..SwitchDef::default()
                }
            })
            .collect();

        let index = ExactPortOwnerIndex::build(&fabric).expect("large exact inventory is unique");
        let expected = (DEVICE_COUNT * PORTS_PER_DEVICE) as usize;
        assert_eq!(index.scanned_port_count, expected);
        assert_eq!(index.owners.len(), expected);
        assert_eq!(
            index.owner("opaque-device-1023.p15"),
            Some("opaque-device-1023")
        );
    }

    #[test]
    fn connector_index_rejects_non_pair_mate_groups_and_unknown_types() {
        for count in [1, 3] {
            let connectors = (0..count)
                .map(|index| {
                    direct_connector(
                        &format!("mate-{index}"),
                        Some(&format!("DC.node.nic{index}")),
                        Some("bad-group"),
                    )
                })
                .collect::<Vec<_>>();
            let error = index_error(&connectors);
            assert!(error.contains("mate_key 'bad-group'"), "{error}");
            assert!(error.contains("exactly 2"), "{error}");
            assert!(error.contains(&format!("found {count}")), "{error}");
        }

        let mut unknown = direct_connector("unknown", Some("DC.node.nic0"), None);
        unknown.connector_type = "NotAConnector".into();
        let error = index_error(&[unknown]);
        assert!(error.contains("NotAConnector"), "{error}");
        assert!(error.contains("unknown connector type"), "{error}");
    }

    #[test]
    fn connector_index_strand_counts_match_standard_connector_catalog() {
        for (connector_type, spec) in fabric_model::breakout::default_connector_catalog() {
            let mut first = direct_connector("catalog-a", Some("DC.a.nic0"), Some("catalog"));
            first.connector_type = connector_type.clone();
            let first_id = first.id.to_string();
            let mut second = direct_connector("catalog-b", Some("DC.b.nic0"), Some("catalog"));
            second.connector_type = connector_type.clone();
            let index = ConnectorIndex::build(&[first, second]).expect("catalog connector pair");
            assert_eq!(
                index.mated_end_by_id(&first_id).map(|end| end.strands),
                Some(u16::from(spec.position_count)),
                "catalog parity for {connector_type}"
            );
        }
    }

    #[test]
    fn connector_index_retains_exact_ordinal_peers_without_owned_peer_strings() {
        // Mate keys deliberately out of connector order; one unmated end.
        let connectors = [
            direct_connector("z-a", Some("DC.z.a"), Some("mate-z")),
            direct_connector("a-a", Some("DC.a.a"), Some("mate-a")),
            direct_connector("loose", Some("DC.loose"), None),
            direct_connector("z-b", Some("DC.z.b"), Some("mate-z")),
            direct_connector("a-b", Some("DC.a.b"), Some("mate-a")),
        ];
        let index = ConnectorIndex::build(&connectors).expect("valid ordinal index");
        let peers = (0..connectors.len())
            .map(|i| index.mated_end(i).map(|end| (end.peer_index, end.strands)))
            .collect::<Vec<_>>();
        assert_eq!(
            peers,
            [Some((3, 8)), Some((4, 8)), None, Some((0, 8)), Some((1, 8))]
        );
        // Cable ordinals follow ascending mate-key order, as the previous
        // BTree pairing did.
        assert_eq!(index.cable_ordinal_by_connector, [1, 0, u32::MAX, 1, 0]);
        assert_eq!(
            index.mated_end_by_id(&connectors[4].id.to_string()),
            Some(MatedConnectorEnd {
                peer_index: 1,
                strands: 8
            })
        );
        assert_eq!(index.mated_end_by_id(&connectors[2].id.to_string()), None);
        assert_eq!(index.mated_end_by_id("absent"), None);
    }

    #[test]
    fn connector_index_reports_first_non_binary_mate_key_in_key_order() {
        let error = index_error(&[
            direct_connector("late-1", Some("DC.l1"), Some("mate-late")),
            direct_connector("early-1", Some("DC.e1"), Some("mate-early")),
            direct_connector("late-2", Some("DC.l2"), Some("mate-late")),
            direct_connector("late-3", Some("DC.l3"), Some("mate-late")),
        ]);
        assert!(
            error.contains("mate_key 'mate-early' must contain exactly 2 connectors, found 1"),
            "{error}"
        );
        let error = index_error(&[
            direct_connector("late-1", Some("DC.l1"), Some("mate-late")),
            direct_connector("late-2", Some("DC.l2"), Some("mate-late")),
            direct_connector("late-3", Some("DC.l3"), Some("mate-late")),
        ]);
        assert!(
            error.contains("mate_key 'mate-late' must contain exactly 2 connectors, found 3"),
            "{error}"
        );
    }

    #[test]
    fn connector_index_construction_retains_no_per_key_or_per_end_string_state() {
        const SOURCE: &str = include_str!("detail.rs");
        let start = SOURCE
            .find("pub struct ConnectorIndex {")
            .expect("index struct");
        let end = SOURCE[start..]
            .find("pub(crate) fn build_for_fabric_using_current_process_defaults(")
            .expect("index construction");
        let construction = &SOURCE[start..start + end];
        for forbidden in [
            ["HashMap<String, (String, ", "String, u16)>"].concat(),
            ["BTreeMap<&str, ", "Vec<usize>>"].concat(),
            ["HashMap<(&str, u32), ", "Vec<usize>>"].concat(),
        ] {
            assert!(
                !construction.contains(&forbidden),
                "connector index construction must not retain {forbidden}"
            );
        }
    }

    #[test]
    fn connector_index_rejects_mated_faces_with_different_strand_counts() {
        let mut first = direct_connector("capacity-a", Some("DC.a.nic0"), Some("capacity"));
        first.connector_type = "Mpo8".into();
        let mut second = direct_connector("capacity-b", Some("DC.b.nic0"), Some("capacity"));
        second.connector_type = "Mpo12".into();

        let error = index_error(&[first, second]);
        assert!(error.contains("mate_key 'capacity'"), "{error}");
        assert!(error.contains("strand capacities differ"), "{error}");
        assert!(error.contains("8 vs 12"), "{error}");
    }

    #[test]
    fn fabric_connector_index_rejects_unresolved_and_ambiguous_transceiver_faces() {
        let mut unresolved = FabricDef::default();
        unresolved
            .connectors
            .push(direct_connector("lane-face", Some("DC.node.nic0"), None));
        unresolved.transceivers.push(TransceiverDef {
            id: "tx0".into(),
            catalog_ref: None,
            form_factor: Some("OSFP".into()),
            capacity_bps: 400_000_000_000,
            bind_port: "DC.node.nic0".into(),
            connector_ids: vec!["missing-face".into()],
            connector_types: vec!["Mpo8".into()],
            connector_lane_ports: vec![vec![
                "DC.node.nic0".into(),
                "DC.node.nic1".into(),
                "DC.node.nic2".into(),
                "DC.node.nic3".into(),
            ]],
            device_path: Some("DC.node".into()),
            port_index: Some(0),
            port_label: Some("1".into()),
            part: None,
        });
        let error = match ConnectorIndex::build_for_fabric(&unresolved) {
            Ok(_) => panic!("unresolved face must fail"),
            Err(error) => error.to_string(),
        };
        assert!(error.contains("tx0"), "{error}");
        assert!(error.contains("unresolved"), "{error}");

        let mut ambiguous = FabricDef::default();
        ambiguous.switches.push(SwitchDef {
            name: "node".into(),
            path: "DC.node".into(),
            tier: "leaf".into(),
            num_ports: 4,
            ports: (0..4)
                .map(|index| PortDef {
                    index,
                    path: format!("DC.node.nic{index}"),
                    direction: PortDirection::Fabric,
                })
                .collect(),
            height_u: Some(1),
            ..SwitchDef::default()
        });
        let mut connector_ids = Vec::new();
        for endpoint in ["face-a", "face-b"] {
            let mut connector = direct_connector(endpoint, None, None);
            connector.parent = Some("tx0".into());
            connector.parent_index = Some(0);
            connector_ids.push(connector.id.to_string());
            ambiguous.connectors.push(connector);
        }
        ambiguous.transceivers.push(TransceiverDef {
            id: "tx0".into(),
            catalog_ref: None,
            form_factor: Some("OSFP".into()),
            capacity_bps: 400_000_000_000,
            bind_port: "DC.node.nic0".into(),
            connector_ids: vec![connector_ids[0].clone()],
            connector_types: vec!["Mpo8".into()],
            connector_lane_ports: vec![vec![
                "DC.node.nic0".into(),
                "DC.node.nic1".into(),
                "DC.node.nic2".into(),
                "DC.node.nic3".into(),
            ]],
            device_path: Some("DC.node".into()),
            port_index: Some(0),
            port_label: Some("1".into()),
            part: None,
        });
        let error = match ConnectorIndex::build_for_fabric(&ambiguous) {
            Ok(_) => panic!("ambiguous face must fail"),
            Err(error) => error.to_string(),
        };
        assert!(error.contains("tx0"), "{error}");
        assert!(error.contains("ambiguous"), "{error}");
    }

    #[test]
    fn fabric_connector_index_accepts_exact_unplugged_transceiver_faces_without_sentinels() {
        let device_path = "DC.node";
        let lane_ports = (0..4)
            .map(|index| format!("{device_path}.p{index}"))
            .collect::<Vec<_>>();
        let mut fabric = FabricDef::default();
        fabric.switches.push(SwitchDef {
            name: "node".into(),
            path: device_path.into(),
            tier: "leaf".into(),
            num_ports: 4,
            ports: switch_ports(device_path, 4),
            height_u: Some(1),
            ..SwitchDef::default()
        });
        fabric.transceivers.push(TransceiverDef {
            id: "tx0".into(),
            catalog_ref: None,
            form_factor: Some("OSFP".into()),
            capacity_bps: 400_000_000_000,
            bind_port: lane_ports[0].clone(),
            connector_ids: vec![lane_ports[0].clone()],
            connector_types: vec!["Mpo8".into()],
            connector_lane_ports: vec![lane_ports.clone()],
            device_path: Some(device_path.into()),
            port_index: Some(0),
            port_label: Some("1".into()),
            part: None,
        });

        let index = ConnectorIndex::build_for_fabric(&fabric)
            .expect("an unplugged physical face needs no synthetic cable connector");
        for lane_port in lane_ports {
            assert_eq!(index.port_ref(&lane_port), None);
        }
        assert!(index.by_id.is_empty());
    }

    #[test]
    fn fabric_connector_index_rejects_lane_metadata_shorter_than_connector_pair_count() {
        let mut fabric = FabricDef::default();
        let mut connector = direct_connector("lane-face", None, None);
        connector.connector_type = "Mpo8".into();
        connector.parent = Some("tx0".into());
        connector.parent_index = Some(0);
        let connector_id = connector.id.to_string();
        fabric.connectors.push(connector);
        fabric.transceivers.push(TransceiverDef {
            id: "tx0".into(),
            catalog_ref: None,
            form_factor: Some("OSFP".into()),
            capacity_bps: 400_000_000_000,
            bind_port: "DC.node.nic0".into(),
            connector_ids: vec![connector_id],
            connector_types: vec!["Mpo8".into()],
            connector_lane_ports: vec![vec!["DC.node.nic0".into(), "DC.node.nic1".into()]],
            device_path: Some("DC.node".into()),
            port_index: Some(0),
            port_label: Some("1".into()),
            part: None,
        });

        let error = ConnectorIndex::build_for_fabric(&fabric)
            .expect_err("Mpo8 must expose all four tx/rx pairs")
            .to_string();
        assert!(error.contains("2 lane ports"), "{error}");
        assert!(error.contains("4 tx/rx pairs"), "{error}");
    }

    fn long_panel_chain(panel_count: u32) -> (FabricDef, String, String) {
        assert!(panel_count >= 7);
        let source_port = "DC.SRC.node.nic0";
        let target_port = "DC.DST.leaf.p0";
        let first_front = panel_connector_id("DC.PANEL_0", 0, PanelSide::Front).to_string();
        let source_id = fabric_model::connector_id::direct(source_port, &first_front);
        let source_id_string = source_id.to_string();
        let mut fabric = FabricDef::default();
        let mut source = direct_connector("source-placeholder", Some(source_port), Some("chain-0"));
        source.id = source_id;
        fabric.connectors.push(source);

        for panel_index in 0..panel_count {
            let panel_id = format!("DC.PANEL_{panel_index}");
            fabric.panels.push(PatchPanelDef {
                front_ports: None,
                back_ports: None,
                geometry: None,
                row_layout: None,
                id: panel_id.clone(),
                rack_id: "DC.RACK".into(),
                positions: 1,
                connector_type: "Mpo8".into(),
                panel_type: "pass-through".into(),
                label: None,
                position_3d: None,
                height_u: Some(1),
                tray: None,
                part: None,
                modules: Vec::new(),
                accessories: Vec::new(),
                template: None,
                wiring: Some(WiringPattern::Named(WiringPatternName::StraightThrough)),
                front_connector: Some("Mpo8".into()),
                back_connector: Some("Mpo8".into()),
                back_positions: Some(1),
            });
            for (side, cable_index) in [
                (PanelSide::Front, panel_index),
                (PanelSide::Back, panel_index + 1),
            ] {
                fabric.connectors.push(ConnectorDef {
                    authored_cable_id: None,
                    id: panel_connector_id(&panel_id, 0, side),
                    connector_type: "Mpo8".into(),
                    bind_port: None,
                    parent: Some(panel_id.clone()),
                    parent_index: Some(0),
                    position: None,
                    mate_key: Some(format!("chain-{cable_index}")),
                    bundle_name: None,
                    label: None,
                    label_positions: None,
                    length_m: Some(1.0),
                    part: None,
                    medium: Some(CableMedium::Fiber),
                });
            }
        }

        let last_panel = format!("DC.PANEL_{}", panel_count - 1);
        let last_back = panel_connector_id(&last_panel, 0, PanelSide::Back).to_string();
        let mut target = direct_connector(
            "target-placeholder",
            Some(target_port),
            Some(&format!("chain-{panel_count}")),
        );
        target.id = fabric_model::connector_id::direct(&last_back, target_port);
        fabric.connectors.push(target);
        (fabric, source_id_string, target_port.into())
    }

    #[test]
    fn physical_panel_traversal_uses_cycle_detection_not_a_hop_cap() {
        let (fabric, source_id, target_port) = long_panel_chain(8);
        let index = ConnectorIndex::build(&fabric.connectors).expect("valid long panel chain");
        let source_connector = &fabric.connectors[index.by_id[&source_id]];
        let route =
            trace_physical_route_from_connector(&fabric, &index, &source_connector.id, 0, 1)
                .expect("trace long physical cable chain");
        assert_eq!(
            route
                .segments
                .iter()
                .filter(|segment| matches!(segment, PhysicalRouteSegment::Cable { .. }))
                .count(),
            9
        );
        assert_eq!(route.end_port, target_port);
    }

    #[test]
    fn incomplete_physical_route_rejects_nonempty_partial_cable_path() {
        let (mut fabric, source_id, _target_port) = long_panel_chain(8);
        fabric
            .connectors
            .last_mut()
            .expect("target connector")
            .bind_port = None;
        let index = ConnectorIndex::build(&fabric.connectors).expect("valid incomplete index");
        let source_connector = &fabric.connectors[index.by_id[&source_id]];

        let error =
            trace_physical_route_from_connector(&fabric, &index, &source_connector.id, 0, 1)
                .expect_err("an unbound terminal connector must reject the partial route");

        assert!(
            error.to_string().contains("complete physical route"),
            "{error:#}"
        );
        assert!(error.connector_id.is_some(), "{error:#}");
        assert!(matches!(
            error.reason,
            crate::physical_routes::PhysicalRouteFailure::UnboundTermination
        ));
    }

    #[test]
    fn switch_detail_groups_aria_breakouts_under_physical_transceivers() {
        let switch_path = "DC.HALL.ROW_0.LEAF_RACK_0.leaf0";
        let mut fabric = FabricDef::default();
        fabric.switches.push(SwitchDef {
            name: "leaf0".to_string(),
            path: switch_path.to_string(),
            tier: "leaf".to_string(),
            num_ports: 128,
            populated_ports: None,
            ports: switch_ports(switch_path, 128),
            location: None,
            position_3d: None,
            part: Some(aria_part()),
            height_u: Some(1),
        });
        add_explicit_aria_transceivers(&mut fabric, switch_path);
        retain_exact_switch_hierarchy(&mut fabric);

        let mv = materialize_base_only(&fabric).expect("materialize base view");
        let idx = ConnectorIndex::build(&fabric.connectors).expect("valid connector index");
        let detail = switch_detail(
            switch_path,
            &fabric,
            &mv,
            &idx,
            DiagnosticRenderingAuthority::from_connector_profile(
                NoCheckedConnectorProfileCommitment::current_process_default(),
            ),
            &OnceLock::new(),
        )
        .expect("build switch detail")
        .expect("switch detail");

        assert_eq!(detail.num_ports, 64);
        assert_eq!(detail.ports.len(), 128);
        let faceplate = detail
            .faceplate
            .as_ref()
            .expect("exact Aria part and cage count have an authored layout");
        assert_eq!(faceplate.ports.len(), 64);
        assert_eq!(faceplate.layout, "aria_800g_4x16");
        assert_eq!(faceplate.rows, 4);
        assert_eq!(faceplate.columns, 16);
        assert!(faceplate
            .ports
            .iter()
            .all(|port| port.row < faceplate.rows && port.column < faceplate.columns));
        assert_eq!(detail.transceivers.len(), 64);

        let first = &detail.transceivers[0];
        assert_eq!(first.port_index, 0);
        assert_eq!(first.port_label, "1");
        assert_eq!(first.form_factor.as_deref(), Some("OSFP-XD"));
        assert_eq!(first.connectors.len(), 2);
        assert_eq!(first.connectors[0].label, "A");
        assert_eq!(first.connectors[0].port_index, 0);
        assert_eq!(first.connectors[1].label, "B");
        assert_eq!(first.connectors[1].port_index, 1);

        let last = &detail.transceivers[63];
        assert_eq!(last.port_label, "64");
        assert_eq!(last.connectors[1].port_index, 127);
    }

    #[test]
    fn switch_faceplate_requires_byte_exact_catalog_identity() {
        let mut switch = SwitchDef {
            num_ports: 64,
            part: Some(aria_part()),
            ..SwitchDef::default()
        };

        assert!(build_switch_faceplate(&switch, 64).is_some());
        switch.part.as_mut().unwrap().part_number = "aria-sw-800g-64-th5-acf".into();
        assert!(
            build_switch_faceplate(&switch, 64).is_none(),
            "case-normalized text is not exact catalog identity evidence"
        );

        switch.part.as_mut().unwrap().part_number = "920-9N42F-00RI-7C0".into();
        assert!(
            build_switch_faceplate(&switch, 64).is_some(),
            "the exact source-backed SN5600 OPN owns the physical layout"
        );
        switch.part.as_mut().unwrap().part_number = "NVIDIA-SN5600".into();
        assert!(
            build_switch_faceplate(&switch, 64).is_none(),
            "a generic family alias is not exact physical-layout evidence"
        );
    }

    #[test]
    fn switch_detail_does_not_guess_transceivers_from_part_text() {
        let switch_path = "DC.HALL.ROW_0.LEAF_RACK_0.leaf0";
        let mut fabric = FabricDef::default();
        fabric.switches.push(SwitchDef {
            name: "leaf0".to_string(),
            path: switch_path.to_string(),
            tier: "leaf".to_string(),
            num_ports: 128,
            populated_ports: None,
            ports: switch_ports(switch_path, 128),
            location: None,
            position_3d: None,
            part: Some(aria_part()),
            height_u: Some(1),
        });
        retain_exact_switch_hierarchy(&mut fabric);

        let mv = materialize_base_only(&fabric).expect("materialize base view");
        let idx = ConnectorIndex::build(&fabric.connectors).expect("valid connector index");
        let detail = switch_detail(
            switch_path,
            &fabric,
            &mv,
            &idx,
            DiagnosticRenderingAuthority::from_connector_profile(
                NoCheckedConnectorProfileCommitment::current_process_default(),
            ),
            &OnceLock::new(),
        )
        .expect("build switch detail")
        .expect("switch detail");

        assert_eq!(detail.num_ports, 128);
        assert!(detail.transceivers.is_empty());
        assert!(
            detail.faceplate.is_none(),
            "a part number without the exact physical cage count must not invent a layout"
        );
    }

    #[test]
    fn switch_detail_rejects_contradictory_transceiver_owner() {
        let switch_path = "DC.HALL.ROW_0.RACK_0.leaf0";
        let mut fabric = FabricDef::default();
        fabric.switches.push(SwitchDef {
            name: "leaf0".to_string(),
            path: switch_path.to_string(),
            tier: "leaf".to_string(),
            num_ports: 1,
            populated_ports: None,
            ports: switch_ports(switch_path, 1),
            location: None,
            position_3d: None,
            part: None,
            height_u: Some(1),
        });
        fabric.transceivers.push(TransceiverDef {
            id: format!("{switch_path}.xcvr0"),
            catalog_ref: None,
            form_factor: Some("OSFP".to_string()),
            capacity_bps: 400_000_000_000,
            bind_port: format!("{switch_path}.p0"),
            connector_ids: vec![format!("{switch_path}.p0")],
            connector_types: vec!["Mpo8".to_string()],
            connector_lane_ports: Vec::new(),
            device_path: Some("DC.HALL.ROW_0.RACK_9.other".to_string()),
            port_index: Some(0),
            port_label: Some("1".to_string()),
            part: None,
        });
        retain_exact_switch_hierarchy(&mut fabric);

        let mv = materialize_base_only(&fabric).expect("materialize contradictory owner");
        let idx = ConnectorIndex::build(&fabric.connectors).expect("valid connector index");
        let error = switch_detail(
            switch_path,
            &fabric,
            &mv,
            &idx,
            DiagnosticRenderingAuthority::from_connector_profile(
                NoCheckedConnectorProfileCommitment::current_process_default(),
            ),
            &OnceLock::new(),
        )
        .expect_err("exact owner and bound port must not disagree");
        assert!(error.to_string().contains("contradictory owner"), "{error}");
    }

    #[test]
    fn switch_detail_resolves_peer_name_from_exact_opaque_port_identity() {
        let source_path = "source-device";
        let peer_path = "peer-device";
        let source_port = "opaque::source-port";
        let peer_port = "peer.port.with.misleading.dots";
        let mut fabric = FabricDef::default();
        fabric.switches.push(SwitchDef {
            name: "source-display".to_string(),
            path: source_path.to_string(),
            tier: "leaf".to_string(),
            num_ports: 1,
            populated_ports: None,
            ports: vec![PortDef {
                index: 0,
                path: source_port.to_string(),
                direction: PortDirection::Fabric,
            }],
            location: None,
            position_3d: None,
            part: None,
            height_u: Some(1),
        });
        fabric.switches.push(SwitchDef {
            name: "peer-display".to_string(),
            path: peer_path.to_string(),
            tier: "spine".to_string(),
            num_ports: 1,
            populated_ports: None,
            ports: vec![PortDef {
                index: 0,
                path: peer_port.to_string(),
                direction: PortDirection::Fabric,
            }],
            location: None,
            position_3d: None,
            part: None,
            height_u: Some(1),
        });
        fabric.connections.push(ConnectionDef {
            src_path: source_port.to_string(),
            dst_path: peer_port.to_string(),
            positions: 8,
            length_nm: Some(fabric_model::Length::from_cm(100).unwrap()),
            length_unknown: None,
            cable_name: None,
            segment_cable_ids: Vec::new(),
            bundle_name: None,
            medium: CableMedium::Fiber,
            mate_key: None,
            polarity: None,
        });
        fabric.connectors.push(direct_connector(
            "opaque-source-face",
            Some(source_port),
            Some("opaque-link"),
        ));
        fabric.connectors.push(direct_connector(
            "opaque-peer-face",
            Some(peer_port),
            Some("opaque-link"),
        ));
        retain_exact_switch_hierarchy(&mut fabric);

        let mv = materialize(&fabric, Default::default()).expect("materialize opaque exact ports");
        let idx = ConnectorIndex::build(&fabric.connectors).expect("valid connector index");
        let detail = switch_detail(
            source_path,
            &fabric,
            &mv,
            &idx,
            DiagnosticRenderingAuthority::from_connector_profile(
                NoCheckedConnectorProfileCommitment::current_process_default(),
            ),
            &OnceLock::new(),
        )
        .expect("build switch detail")
        .expect("switch detail");

        assert_eq!(detail.ports[0].connected_to.as_deref(), Some(peer_port));
        assert_eq!(
            detail.ports[0].peer_device_name.as_deref(),
            Some("peer-display")
        );
    }

    #[test]
    fn switch_detail_keeps_generic_128_port_switch_flat() {
        let switch_path = "DC.HALL.ROW_0.RACK_0.spine0";
        let mut fabric = FabricDef::default();
        fabric.switches.push(SwitchDef {
            name: "spine0".to_string(),
            path: switch_path.to_string(),
            tier: "spine".to_string(),
            num_ports: 128,
            populated_ports: None,
            ports: switch_ports(switch_path, 128),
            location: None,
            position_3d: None,
            part: None,
            height_u: Some(1),
        });
        retain_exact_switch_hierarchy(&mut fabric);

        let mv = materialize_base_only(&fabric).expect("materialize base view");
        let idx = ConnectorIndex::build(&fabric.connectors).expect("valid connector index");
        let detail = switch_detail(
            switch_path,
            &fabric,
            &mv,
            &idx,
            DiagnosticRenderingAuthority::from_connector_profile(
                NoCheckedConnectorProfileCommitment::current_process_default(),
            ),
            &OnceLock::new(),
        )
        .expect("build switch detail")
        .expect("switch detail");

        assert_eq!(detail.num_ports, 128);
        assert_eq!(detail.ports.len(), 128);
        assert!(
            detail.faceplate.is_none(),
            "a generic high-radix switch has no authored physical layout"
        );
        assert!(detail.transceivers.is_empty());
    }

    #[test]
    fn switch_detail_uses_explicit_transceiver_metadata_for_generic_breakout() {
        let switch_path = "DC.HALL.ROW_0.RACK_0.leaf0";
        let mut fabric = FabricDef::default();
        fabric.switches.push(SwitchDef {
            name: "leaf0".to_string(),
            path: switch_path.to_string(),
            tier: "leaf".to_string(),
            num_ports: 4,
            populated_ports: None,
            ports: switch_ports(switch_path, 4),
            location: None,
            position_3d: None,
            part: None,
            height_u: Some(1),
        });
        fabric.transceivers.push(TransceiverDef {
            id: format!("{}.xcvr0", switch_path),
            catalog_ref: None,
            form_factor: Some("QSFP-DD".to_string()),
            capacity_bps: 800_000_000_000,
            bind_port: format!("{}.p0", switch_path),
            connector_ids: vec![format!("{}.p0", switch_path), format!("{}.p1", switch_path)],
            connector_types: vec!["Mpo8".into(), "Mpo8".into()],
            connector_lane_ports: Vec::new(),
            device_path: Some(switch_path.to_string()),
            port_index: Some(0),
            port_label: Some("1".to_string()),
            part: None,
        });
        fabric.transceivers.push(TransceiverDef {
            id: format!("{}.xcvr1", switch_path),
            catalog_ref: None,
            form_factor: Some("QSFP-DD".to_string()),
            capacity_bps: 800_000_000_000,
            bind_port: format!("{}.p2", switch_path),
            connector_ids: vec![format!("{}.p2", switch_path), format!("{}.p3", switch_path)],
            connector_types: vec!["Mpo8".into(), "Mpo8".into()],
            connector_lane_ports: Vec::new(),
            device_path: Some(switch_path.to_string()),
            port_index: Some(1),
            port_label: Some("2".to_string()),
            part: None,
        });
        retain_exact_switch_hierarchy(&mut fabric);

        let mv = materialize_base_only(&fabric).expect("materialize base view");
        let idx = ConnectorIndex::build(&fabric.connectors).expect("valid connector index");
        let detail = switch_detail(
            switch_path,
            &fabric,
            &mv,
            &idx,
            DiagnosticRenderingAuthority::from_connector_profile(
                NoCheckedConnectorProfileCommitment::current_process_default(),
            ),
            &OnceLock::new(),
        )
        .expect("build switch detail")
        .expect("switch detail");

        assert_eq!(detail.num_ports, 2);
        assert_eq!(detail.ports.len(), 4);
        assert!(
            detail.faceplate.is_none(),
            "explicit transceiver grouping does not prove chassis geometry"
        );
        assert_eq!(detail.transceivers.len(), 2);
        assert_eq!(
            detail.transceivers[0].form_factor.as_deref(),
            Some("QSFP-DD")
        );
        assert_eq!(detail.transceivers[0].connectors[0].port_index, 0);
        assert_eq!(detail.transceivers[0].connectors[1].port_index, 1);
        assert_eq!(detail.transceivers[1].connectors[0].port_index, 2);
        assert_eq!(detail.transceivers[1].connectors[1].port_index, 3);
    }

    #[test]
    fn materialized_switch_detail_preserves_every_lane_on_grouped_connector_faces() {
        let switch_path = "DC.HALL.ROW_0.RACK_0.leaf0";
        let mut fabric = FabricDef::default();
        fabric.switches.push(SwitchDef {
            name: "leaf0".to_string(),
            path: switch_path.to_string(),
            tier: "leaf".to_string(),
            num_ports: 8,
            populated_ports: None,
            ports: switch_ports(switch_path, 8),
            location: None,
            position_3d: None,
            part: None,
            height_u: Some(1),
        });
        let lane_ports = vec![
            (0..4)
                .map(|lane| format!("{switch_path}.p{lane}"))
                .collect::<Vec<_>>(),
            (4..8)
                .map(|lane| format!("{switch_path}.p{lane}"))
                .collect::<Vec<_>>(),
        ];
        fabric.transceivers.push(TransceiverDef {
            id: format!("{switch_path}.xcvr0"),
            catalog_ref: None,
            form_factor: Some("OSFP".to_string()),
            capacity_bps: 800_000_000_000,
            bind_port: format!("{switch_path}.p0"),
            connector_ids: vec![format!("{switch_path}.p0"), format!("{switch_path}.p4")],
            connector_types: vec!["Mpo8".to_string(), "Mpo8".to_string()],
            connector_lane_ports: lane_ports.clone(),
            device_path: Some(switch_path.to_string()),
            port_index: Some(0),
            port_label: Some("1".to_string()),
            part: None,
        });
        retain_exact_switch_hierarchy(&mut fabric);

        let mv =
            materialize(&fabric, Default::default()).expect("materialize grouped connector faces");

        assert_eq!(mv.transceivers[0].connector_lane_ports, lane_ports);
        let idx = ConnectorIndex::build(&fabric.connectors).expect("valid connector index");
        let detail = switch_detail(
            switch_path,
            &fabric,
            &mv,
            &idx,
            DiagnosticRenderingAuthority::from_connector_profile(
                NoCheckedConnectorProfileCommitment::current_process_default(),
            ),
            &OnceLock::new(),
        )
        .expect("build switch detail")
        .expect("switch detail");
        assert_eq!(
            detail.transceivers[0].connectors[0].lane_ports,
            lane_ports[0]
        );
        assert_eq!(
            detail.transceivers[0].connectors[1].lane_ports,
            lane_ports[1]
        );
        for lane in 0..8 {
            let lane_path = format!("{switch_path}.p{lane}");
            let containing_faces = detail.transceivers[0]
                .connectors
                .iter()
                .filter(|face| face.lane_ports.contains(&lane_path))
                .count();
            assert_eq!(
                containing_faces, 1,
                "logical lane {lane_path} must map to exactly one physical connector face"
            );
        }
    }

    #[cfg(feature = "verilog")]
    #[test]
    fn grouped_direct_face_resolves_one_physical_cable_for_every_logical_lane() {
        let (fabric, mv, compute_path) = native_lane_fabric(false);
        let idx = ConnectorIndex::build_for_fabric(&fabric).expect("valid fabric connector index");
        let compute = compute_detail(
            compute_path,
            &fabric,
            &mv,
            &idx,
            DiagnosticRenderingAuthority::from_connector_profile(
                NoCheckedConnectorProfileCommitment::current_process_default(),
            ),
            &OnceLock::new(),
            &OnceLock::new(),
        )
        .expect("build compute detail")
        .expect("compute detail");

        assert_eq!(compute.nics.len(), 8);
        for lane in 0..8 {
            let nic = &compute.nics[lane];
            assert_eq!(
                nic.connected_to.as_deref(),
                Some(format!("RACK/leaf/p{lane}").as_str())
            );
            assert_eq!(nic.connector_type.as_deref(), Some("Mpo8"));
            assert_eq!(
                nic.cable_ids.len(),
                1,
                "lane {lane} must resolve a physical MPO cable"
            );
        }
        assert_eq!(compute.nics[0].cable_ids, compute.nics[3].cable_ids);
        assert_eq!(compute.nics[4].cable_ids, compute.nics[7].cable_ids);
        assert_ne!(compute.nics[0].cable_ids, compute.nics[4].cable_ids);
    }

    #[cfg(feature = "verilog")]
    #[test]
    fn detail_rejects_physical_route_without_exact_materialized_cable_identity() {
        let (fabric, mut mv, compute_path) = native_lane_fabric(false);
        let missing = mv.cables.remove(0);
        let idx = ConnectorIndex::build_for_fabric(&fabric).expect("valid fabric connector index");

        let error = compute_detail(
            compute_path,
            &fabric,
            &mv,
            &idx,
            DiagnosticRenderingAuthority::from_connector_profile(
                NoCheckedConnectorProfileCommitment::current_process_default(),
            ),
            &OnceLock::new(),
            &OnceLock::new(),
        )
        .expect_err("route cable without artifact identity must fail closed");

        assert!(error.to_string().contains(&missing.mate_key), "{error}");
        assert!(
            error.to_string().contains("materialized cable identity"),
            "{error}"
        );
    }

    #[cfg(feature = "verilog")]
    #[test]
    fn detail_rejects_duplicate_materialized_mate_key_identity() {
        let (fabric, mut mv, compute_path) = native_lane_fabric(false);
        mv.cables[1].mate_key = mv.cables[0].mate_key.clone();
        let duplicate = mv.cables[0].mate_key.clone();
        let idx = ConnectorIndex::build_for_fabric(&fabric).expect("valid fabric connector index");

        let error = compute_detail(
            compute_path,
            &fabric,
            &mv,
            &idx,
            DiagnosticRenderingAuthority::from_connector_profile(
                NoCheckedConnectorProfileCommitment::current_process_default(),
            ),
            &OnceLock::new(),
            &OnceLock::new(),
        )
        .expect_err("duplicate artifact mate-key identity must fail closed");

        assert!(error.to_string().contains(&duplicate), "{error}");
        assert!(error.to_string().contains("duplicate"), "{error}");
    }

    #[cfg(feature = "verilog")]
    #[test]
    fn grouped_through_panel_face_selects_each_lanes_distinct_trunk() {
        let (fabric, mv, compute_path) = native_lane_fabric(true);
        let idx = ConnectorIndex::build_for_fabric(&fabric).expect("valid fabric connector index");
        let compute = compute_detail(
            compute_path,
            &fabric,
            &mv,
            &idx,
            DiagnosticRenderingAuthority::from_connector_profile(
                NoCheckedConnectorProfileCommitment::current_process_default(),
            ),
            &OnceLock::new(),
            &OnceLock::new(),
        )
        .expect("build compute detail")
        .expect("compute detail");

        let mut trunks = HashSet::new();
        for lane in 0..8 {
            let nic = &compute.nics[lane];
            assert_eq!(
                nic.connected_to.as_deref(),
                Some(format!("DST/leaf/p{lane}").as_str())
            );
            assert_eq!(
                nic.cable_ids.len(),
                3,
                "lane {lane} must resolve patch, trunk, and drop"
            );
            assert_eq!(
                nic.trunk_cable_ids.len(),
                1,
                "lane {lane} must select one exact trunk"
            );
            trunks.insert(nic.trunk_cable_ids[0].clone());
        }
        assert_eq!(
            trunks.len(),
            8,
            "the breakout panel must expose one distinct trunk per lane"
        );
        assert_eq!(compute.nics[0].cable_ids[0], compute.nics[3].cable_ids[0]);
        assert_eq!(compute.nics[4].cable_ids[0], compute.nics[7].cable_ids[0]);
    }

    #[test]
    fn missing_panel_wiring_is_an_error_not_straight_through() {
        let panel_id = "DC.RACK.pp-missing-wiring";
        let mut fabric = FabricDef::default();
        fabric.panels.push(PatchPanelDef {
            front_ports: None,
            back_ports: None,
            geometry: None,
            row_layout: None,
            id: panel_id.into(),
            rack_id: "DC.RACK".into(),
            positions: 1,
            connector_type: "Mpo8".into(),
            panel_type: "MPO pass-through".into(),
            label: None,
            position_3d: None,
            height_u: Some(1),
            tray: None,
            part: None,
            modules: Vec::new(),
            accessories: Vec::new(),
            template: None,
            wiring: None,
            front_connector: Some("Mpo8".into()),
            back_connector: Some("Mpo8".into()),
            back_positions: Some(1),
        });
        for side in [PanelSide::Front, PanelSide::Back] {
            fabric.connectors.push(ConnectorDef {
                authored_cable_id: None,
                id: panel_connector_id(panel_id, 0, side),
                connector_type: "Mpo8".into(),
                bind_port: None,
                parent: Some(panel_id.into()),
                parent_index: Some(0),
                position: None,
                mate_key: None,
                bundle_name: None,
                label: None,
                label_positions: None,
                length_m: None,
                part: None,
                medium: None,
            });
        }
        let error = validate_physical_routes(&fabric)
            .expect_err("missing wiring must not become straight-through")
            .to_string();
        assert!(error.contains(panel_id), "{error}");
        assert!(error.contains("wiring"), "{error}");
    }

    /// RT-ARCH-112: the panel detail projection is self-contained and carries
    /// both exact face profiles from the materialized panel.
    #[cfg(feature = "verilog")]
    #[test]
    fn panel_detail_carries_exact_face_profiles_without_reopening_fabricdef() {
        let (fabric, materialized, connectors) =
            native_nvlink::compiled("tests/fixtures/verilog/panel-breakout");
        let authority = DiagnosticRenderingAuthority::from_connector_profile(
            NoCheckedConnectorProfileCommitment::current_process_default(),
        );
        let panel = &materialized.panels[0];
        let detail = panel_detail(
            &panel.id,
            &fabric,
            &materialized,
            &connectors,
            authority,
            &OnceLock::new(),
        )
        .expect("panel detail")
        .expect("panel exists");
        assert_eq!(detail.front_connector_type, "Mpo8");
        assert_eq!(detail.back_connector_type, "LcDuplex");
        assert_eq!(detail.back_positions, 16);
        assert_eq!(detail.back_positions, panel.back_positions.unwrap());
        assert_eq!(detail.positions, 4);
        assert_ne!(detail.back_positions, detail.positions);

        // Face profiles come from the materialized projection itself.
        let mut wider = materialized.clone();
        wider.panels[0].back_connector = Some("Mpo16".into());
        let detail = panel_detail(
            &panel.id,
            &fabric,
            &wider,
            &connectors,
            authority,
            &OnceLock::new(),
        )
        .expect("panel detail")
        .expect("panel exists");
        assert_eq!(detail.back_positions, panel.back_positions.unwrap());
        assert_eq!(detail.back_connector_type, "Mpo16");
        assert_eq!(detail.front_connector_type, "Mpo8");
    }

    /// RT-ARCH-116: the typed catalog record is emitted unchanged, including
    /// its provenance state, and production engine code owns no product table.
    #[test]
    fn switch_faceplate_emits_typed_catalog_record_and_engine_has_no_product_policy() {
        let switch = SwitchDef {
            num_ports: 128,
            part: Some(aria_part()),
            ..SwitchDef::default()
        };
        let faceplate = build_switch_faceplate(&switch, 64).expect("exact Aria record");
        let json = serde_json::to_value(&faceplate).unwrap();
        assert_eq!(
            json["catalog_format"],
            fabric_model::device_geometry::FACEPLATE_LAYOUT_FORMAT
        );
        assert_eq!(
            fabric_model::device_geometry::FACEPLATE_LAYOUT_FORMAT,
            "computwin.faceplate-layouts/v1"
        );
        assert_eq!(json["review_state"], "pending_human_review");
        assert_eq!(json["numbering"], "column_major_top_bottom");
        assert_eq!(json["ports"].as_array().unwrap().len(), 64);
        for (index, port) in faceplate.ports.iter().enumerate() {
            let index = index as u32;
            assert_eq!((port.row, port.column), (index % 4, index / 4));
            assert_eq!(port.label, (index + 1).to_string());
        }
        // Logical port count is not cage count.
        assert!(build_switch_faceplate(&switch, 128).is_none());

        // Engine, native viewer, and desktop client production sources: none
        // may perform its own product lookup or carry layout policy.
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut production = String::new();
        for dir in [
            "src",
            "../fabric-viewer/src",
            "../fabric-viewer-core/src",
            "../../apps/desktop/scripts",
        ] {
            let Ok(entries) = std::fs::read_dir(root.join(dir)) else {
                continue;
            };
            for entry in entries {
                let path = entry.unwrap().path();
                if path
                    .extension()
                    .is_some_and(|ext| ext == "rs" || ext == "gd")
                {
                    let text = std::fs::read_to_string(&path).unwrap();
                    let cut = text.find("#[cfg(test)]\nmod tests").unwrap_or(text.len());
                    production.push_str(&text[..cut]);
                }
            }
        }
        for literal in [
            "ARIA-SW-800G-64-TH5-ACF",
            "920-9N42F-00RI-7C0",
            "aria_800g_4x16",
            "osfp_2x32",
        ] {
            // Packaged image bytes (`assets/hardware/*.webp`) are static asset
            // packaging addressed by the catalog record's image URL, not a
            // product-to-layout lookup, so the asset file name is not scanned.
            assert!(
                !production.contains(literal),
                "fabric-engine production code must not own product layout policy: {literal}"
            );
        }
    }

    /// Compute detail on compiled native designs (RT-ARCH-755). Every
    /// mutation is applied to a fabric clone after the materialized view and
    /// connector index were built from the unmodified fabric.
    #[cfg(feature = "verilog")]
    mod native_nvlink {
        use super::*;
        use std::collections::BTreeSet;

        const C04: &str = "tests/fixtures/verilog/progression/C04";
        const C04_NODE0: &str = "DC/HALL/COMPUTE_ROW/COMPUTE_RACK0/node0";
        const C04_NVS: &str = "DC/HALL/COMPUTE_ROW/COMPUTE_RACK0/nvs";
        const GB200_TRAY0: &str = "rack0/computes[0]/gb200/tray";

        pub(super) fn compiled(relative: &str) -> (FabricDef, MaterializedView, ConnectorIndex) {
            compiled_design(
                &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../..")
                    .join(relative)
                    .join("design.v"),
            )
        }

        fn compiled_design(
            design: &std::path::Path,
        ) -> (FabricDef, MaterializedView, ConnectorIndex) {
            let archive = tempfile::tempdir().unwrap();
            crate::model_store::physical::build_archive(
                design,
                archive.path(),
                Default::default(),
                false,
            )
            .unwrap_or_else(|error| panic!("compile {}: {error:#}", design.display()));
            let (_, db) = crate::model_store::physical::open_archive(archive.path()).unwrap();
            let fabric = crate::model_store::physical::load_primary(&db)
                .unwrap()
                .fabric()
                .unwrap();
            let mv = materialize(&fabric, Default::default()).expect("materialize native design");
            let index = ConnectorIndex::build_for_fabric(&fabric).expect("native connector index");
            (fabric, mv, index)
        }

        fn context(
            fabric: FabricDef,
            mv: MaterializedView,
            index: ConnectorIndex,
        ) -> DiagnosticRenderingContext {
            DiagnosticRenderingContext::from_corresponding_inputs(
                DiagnosticConnectorIndex::from_current_process_defaults(Arc::new(fabric), index),
                Arc::new(mv),
            )
        }

        fn summary(context: &DiagnosticRenderingContext, compute: &str) -> NvLinkSummary {
            diagnose_compute_detail(compute, context)
                .unwrap_or_else(|error| panic!("compute detail for '{compute}': {error:#}"))
                .unwrap_or_else(|| panic!("compute '{compute}' exists"))
                .nvlink_summary
                .unwrap_or_else(|| panic!("'{compute}' has typed NVLink chips"))
        }

        fn error(context: &DiagnosticRenderingContext, compute: &str) -> String {
            format!(
                "{:#}",
                diagnose_compute_detail(compute, context)
                    .expect_err("compute detail must fail closed")
            )
        }

        fn compute_paths(fabric: &FabricDef) -> Vec<String> {
            fabric
                .computes
                .iter()
                .chain(fabric.groups.iter().flat_map(|group| group.computes.iter()))
                .map(|compute| compute.path.clone())
                .collect()
        }

        /// RT-ARCH-760: the whole-model detail maps are built once per loaded
        /// model, not once per request. Every detail kind shares them.
        #[test]
        fn detail_requests_share_one_set_of_whole_model_indexes() {
            let (fabric, mv, index) = compiled("examples/designs/nvl72-gb200");
            let computes = compute_paths(&fabric);
            let switches: Vec<String> = fabric
                .switches
                .iter()
                .chain(fabric.groups.iter().flat_map(|group| group.switches.iter()))
                .map(|switch| switch.path.clone())
                .collect();
            let panels: Vec<String> = mv.panels.iter().map(|panel| panel.id.clone()).collect();
            assert!(computes.len() >= 3, "the design has computes to request");
            let context = context(fabric, mv, index);
            let before = detail_index_builds();
            let mut requests = 0;
            for path in computes.iter().take(3) {
                diagnose_compute_detail(path, &context)
                    .expect("compute detail")
                    .expect("compute exists");
                requests += 1;
            }
            for path in switches.iter().take(3) {
                diagnose_switch_detail(path, &context)
                    .expect("switch detail")
                    .expect("switch exists");
                requests += 1;
            }
            for id in panels.iter().take(3) {
                // A design without wiring metadata on its panels fails closed;
                // the request still counts, the indexes are shared either way.
                let _ = diagnose_panel_detail(id, &context);
                requests += 1;
            }
            assert!(requests >= 3);
            assert_eq!(
                detail_index_builds() - before,
                1,
                "{requests} detail requests must build the whole-model indexes once"
            );
        }

        #[test]
        fn native_logical_nvlink_compute_detail_matches_chip_bindings() {
            let (fabric, mv, index) = compiled("examples/designs/nvl72-gb200");
            let view = fabric.internal_topology.clone().expect("internal topology");
            // Independent oracle: exported-terminal bindings name the chip
            // (owner_path + '/' + component) behind every fabric NVLink port.
            let mut chip_of_port = HashMap::new();
            for instance in &view.instances {
                for binding in &instance.bindings {
                    chip_of_port.insert(
                        binding.fabric_port_path.clone(),
                        fabric_model::internal_graph::component_path(
                            &instance.owner_path,
                            &binding.endpoint.component,
                        ),
                    );
                }
            }
            let mut expected: HashMap<String, BTreeSet<(String, String, String)>> = HashMap::new();
            for link in view.logical_links.iter() {
                let (from, to) = (link.from_port.to_string(), link.to_port.to_string());
                let from_chip = chip_of_port[&from].clone();
                let to_chip = chip_of_port[&to].clone();
                expected
                    .entry(from_chip)
                    .or_default()
                    .insert((from, to_chip, to));
            }
            let hierarchy_rows = fabric.graph_hierarchy.clone();
            let hierarchy = fabric_model::GraphHierarchyIndex::build(&hierarchy_rows).unwrap();
            let computes = compute_paths(&fabric);
            assert_eq!(computes.len(), 18);
            let logical_links = view.logical_links.len();
            let context = context(fabric, mv, index);
            let links_per_gpu = crate::nvlink_asic_incidence::GB200_NVL72.links_per_gpu() as usize;
            let mut total = 0usize;
            for compute in &computes {
                let summary = summary(&context, compute);
                let gpus: Vec<String> = hierarchy
                    .descendants(compute, Some(NodeKind::Gpu))
                    .unwrap()
                    .into_iter()
                    .map(|node| node.path.clone())
                    .collect();
                assert_eq!(gpus.len(), 4, "{compute}");
                assert_eq!(
                    summary
                        .gpus
                        .iter()
                        .map(|gpu| gpu.path.clone())
                        .collect::<Vec<_>>(),
                    gpus
                );
                assert_eq!(summary.gpu_count, 4);
                assert_eq!(summary.nvswitch_count, 0);
                assert_eq!(summary.total_nvlink_lanes, 72);
                for gpu in &summary.gpus {
                    assert_eq!(gpu.nvlink_connections.len(), links_per_gpu, "{}", gpu.path);
                    let actual: BTreeSet<_> = gpu
                        .nvlink_connections
                        .iter()
                        .map(|c| {
                            (
                                c.gpu_port.clone(),
                                c.nvswitch_path.clone().expect("NVSwitch peer"),
                                c.nvswitch_port.clone().expect("NVSwitch peer"),
                            )
                        })
                        .collect();
                    assert_eq!(&actual, &expected[&gpu.path], "{}", gpu.path);
                }
                total += summary.total_nvlink_lanes as usize;
            }
            assert_eq!(total, logical_links);
            assert_eq!(total, 1296);
        }

        #[test]
        fn native_physical_nvlink_compute_detail_reads_internal_fabric_links() {
            let (fabric, mv, index) = compiled(C04);
            let mut materialized_only = fabric.clone();
            materialized_only.connections.clear();
            let mut other_medium = fabric.clone();
            for link in &mut other_medium
                .internal_topology
                .as_mut()
                .unwrap()
                .fabric_links
            {
                link.medium = match link.medium {
                    CableMedium::Copper => CableMedium::Fiber,
                    CableMedium::Fiber => CableMedium::Copper,
                };
            }
            let mv_only = Arc::new(mv.clone());
            let source = context(fabric, mv.clone(), index);
            let source_summary = summary(&source, C04_NODE0);
            assert_eq!(source_summary.gpu_count, 8);
            assert_eq!(source_summary.nvswitch_count, 0);
            assert_eq!(source_summary.total_nvlink_lanes, 8);
            for (i, gpu) in source_summary.gpus.iter().enumerate() {
                assert_eq!(gpu.path, format!("{C04_NODE0}/gpu{i}"));
                assert_eq!(gpu.nvlink_connections.len(), 1, "{}", gpu.path);
                let connection = &gpu.nvlink_connections[0];
                assert_eq!(connection.gpu_port, format!("{C04_NODE0}/nv{i}"));
                assert_eq!(connection.peer_kind, NvLinkPeerKind::Nvswitch);
                assert_eq!(connection.peer_path, C04_NVS);
                assert_eq!(connection.peer_port, format!("{C04_NVS}/p{i}"));
                assert_eq!(connection.nvswitch_path.as_deref(), Some(C04_NVS));
                assert_eq!(
                    connection.nvswitch_port.as_deref(),
                    Some(format!("{C04_NVS}/p{i}").as_str())
                );
            }
            let json = serde_json::to_value(&source_summary).unwrap();

            let materialized = crate::physical_routes::diagnose_materialized_rendering_context(
                materialized_only,
                mv_only,
            )
            .expect("materialized-only rendering context validates");
            assert_eq!(
                serde_json::to_value(summary(&materialized, C04_NODE0)).unwrap(),
                json
            );
            // NVLink is a role of typed chips, never a cable medium.
            let index = ConnectorIndex::build_for_fabric(&other_medium).unwrap();
            let flipped = context(other_medium, mv, index);
            assert_eq!(
                serde_json::to_value(summary(&flipped, C04_NODE0)).unwrap(),
                json
            );
        }

        #[test]
        fn native_compute_detail_is_independent_of_logical_link_orientation() {
            let (fabric, mv, index) = compiled("examples/designs/nvl72-gb200");
            let computes = compute_paths(&fabric);
            let mut swapped = fabric.clone();
            for link in swapped
                .internal_topology
                .as_mut()
                .unwrap()
                .logical_links
                .iter_mut()
            {
                std::mem::swap(&mut link.from_port, &mut link.to_port);
            }
            let swapped_index = ConnectorIndex::build_for_fabric(&fabric).unwrap();
            let original = context(fabric, mv.clone(), index);
            let swapped = context(swapped, mv, swapped_index);
            for compute in &computes {
                assert_eq!(
                    serde_json::to_value(summary(&swapped, compute)).unwrap(),
                    serde_json::to_value(summary(&original, compute)).unwrap(),
                    "{compute}"
                );
            }
        }

        #[test]
        fn native_compute_detail_rejects_typed_chips_without_internal_topology() {
            let (fabric, mv, index) = compiled("examples/designs/nvl72-gb200");
            let mut without = fabric.clone();
            without.internal_topology = None;
            let error_text = materialize(&without, Default::default())
                .expect_err("materializing without internal topology fails")
                .to_string();
            assert!(
                error_text.contains("source origin refers to an absent internal owner"),
                "{error_text}"
            );
            let context = context(without, mv, index);
            let error = error(&context, GB200_TRAY0);
            assert!(
                error.contains(&format!(
                    "typed NVLink chips under '{GB200_TRAY0}' have no internal topology evidence"
                )),
                "{error}"
            );
        }

        /// C04 with its last NVSwitch cables replaced by one NVLink bridge
        /// joining node0's gpu7 to node1's gpu7 (a scratch copy; the
        /// committed fixture is unchanged).
        fn compiled_c04_with_bridge() -> (FabricDef, MaterializedView, ConnectorIndex) {
            let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
            let fixture = root.join(C04);
            let scratch = tempfile::tempdir().expect("scratch project");
            for name in ["design.json", "specifications.json", "constraints.tcl"] {
                std::fs::copy(fixture.join(name), scratch.path().join(name)).unwrap();
            }
            std::fs::copy(
                root.join("libraries/topologies/full_bipartite.v"),
                scratch.path().join("full_bipartite.v"),
            )
            .unwrap();
            let manifest = std::fs::read_to_string(scratch.path().join("design.json")).unwrap();
            let library = "../../../../../libraries/topologies/full_bipartite.v";
            assert!(manifest.contains(library));
            std::fs::write(
                scratch.path().join("design.json"),
                manifest.replace(library, "full_bipartite.v"),
            )
            .unwrap();
            let design = std::fs::read_to_string(fixture.join("design.v")).unwrap();
            let to_nvswitch_0 = " nvlink_cable nv_0_7(.a(gpu_nv0[7]), .b(nv[7]));\n";
            let to_nvswitch_1 = " nvlink_cable nv_1_7(.a(gpu_nv1[7]), .b(nv[15]));\n";
            assert!(design.contains(to_nvswitch_0) && design.contains(to_nvswitch_1));
            let design = design.replace(to_nvswitch_0, "").replace(
                to_nvswitch_1,
                " nvlink_cable nv_0_7(.a(gpu_nv0[7]), .b(gpu_nv1[7]));\n",
            );
            std::fs::write(scratch.path().join("design.v"), design).unwrap();
            compiled_design(&scratch.path().join("design.v"))
        }

        /// RT-ARCH-766 F4: an NVLink bridge between two GPUs is listed with
        /// the other GPU as its peer, from each side.
        #[test]
        fn native_compute_detail_reports_gpu_to_gpu_bridge_peer() {
            let (fabric, mv, index) = compiled_c04_with_bridge();
            let context = context(fabric, mv, index);
            let rack = "DC/HALL/COMPUTE_ROW/COMPUTE_RACK0";
            for (node, peer) in [("node0", "node1"), ("node1", "node0")] {
                let compute = format!("{rack}/{node}");
                let summary = summary(&context, &compute);
                let json = serde_json::to_value(&summary).unwrap();
                assert_eq!(summary.gpu_count, 8, "{json}");
                assert_eq!(summary.total_nvlink_lanes, 8, "{json}");
                let gpu7 = &json["gpus"][7];
                assert_eq!(gpu7["path"], format!("{compute}/gpu7"));
                let connections = gpu7["nvlink_connections"].as_array().unwrap();
                assert_eq!(connections.len(), 1, "{gpu7}");
                let bridge = &connections[0];
                assert_eq!(bridge["gpu_port"], format!("{compute}/nv7"), "{bridge}");
                assert_eq!(bridge["peer_kind"], "gpu", "{bridge}");
                assert_eq!(
                    bridge["peer_path"],
                    format!("{rack}/{peer}/gpu7"),
                    "{bridge}"
                );
                assert_eq!(
                    bridge["peer_port"],
                    format!("{rack}/{peer}/nv7"),
                    "{bridge}"
                );
                assert!(bridge.get("nvswitch_path").is_none(), "{bridge}");
                for gpu in &json["gpus"].as_array().unwrap()[..7] {
                    let connection = &gpu["nvlink_connections"][0];
                    assert_eq!(connection["peer_kind"], "nvswitch", "{connection}");
                    assert_eq!(connection["peer_path"], connection["nvswitch_path"]);
                    assert_eq!(connection["peer_port"], connection["nvswitch_port"]);
                }
            }
        }

        #[test]
        fn native_compute_detail_rejects_untyped_nvlink_peer() {
            let (fabric, mv, index) = compiled(C04);
            let mut doctored = fabric.clone();
            let leaf = doctored
                .switches
                .iter()
                .chain(
                    doctored
                        .groups
                        .iter()
                        .flat_map(|group| group.switches.iter()),
                )
                .find(|switch| switch.tier == "leaf")
                .expect("C04 has a leaf switch");
            let leaf_port = leaf.ports.last().expect("leaf ports").path.clone();
            let nv0 = format!("{C04_NODE0}/nv0");
            let link = doctored
                .internal_topology
                .as_mut()
                .unwrap()
                .fabric_links
                .iter_mut()
                .find(|link| link.from_port == nv0)
                .expect("node0/nv0 internal fabric link");
            link.to_port = leaf_port.clone();
            doctored
                .nvlink_projection()
                .expect("the projection still accepts the retargeted link");
            let context = context(doctored, mv, index);
            let error = error(&context, C04_NODE0);
            assert!(
                error.contains(&format!(
                    "has endpoint '{leaf_port}' without typed NVLink ownership"
                )),
                "{error}"
            );
        }

        #[test]
        fn native_compute_detail_rejects_nvlink_port_owned_outside_the_compute() {
            let (fabric, mv, index) = compiled(C04);
            let mut doctored = fabric.clone();
            let gpu0 = format!("{C04_NODE0}/gpu0");
            let node = doctored
                .graph_hierarchy
                .iter_mut()
                .find(|node| node.path == gpu0)
                .expect("gpu0 hierarchy node");
            node.parent_path = Some("DC/HALL/COMPUTE_ROW/COMPUTE_RACK0/node1".into());
            doctored
                .nvlink_projection()
                .expect("the projection still accepts the reparented chip");
            let context = context(doctored, mv, index);
            let error = error(&context, C04_NODE0);
            assert!(
                error.contains(&format!(
                    "has endpoint '{C04_NODE0}/nv0' owned by '{gpu0}' outside the compute's typed chips"
                )),
                "{error}"
            );
        }
    }
}
