use std::collections::{BTreeMap, BTreeSet};

use fabric_model::connector_id::{ConnectorId, PanelSide};
use fabric_model::materialized::{
    LengthMethod, MvBundle, MvCable, MvConnector, MvPatchPanel, MvRack, MvStrand, MvWeightSource,
};
use fabric_model::schema::WiringPattern;
use fabric_model::{
    BundleTypeDef, CableMedium, ConnectorDef, FabricDef, GraphHierarchyIndex, MaterializeDefaults,
    MaterializedView, PartSpec, PolarityType, PortDef, PortDirection, PositionDef,
};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::{TrustError, TrustHash};

/// Exact ordered port row covered by the materialization obligation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterializedPortContract {
    pub index: u32,
    pub path: String,
    pub direction: PortDirection,
}

impl From<&PortDef> for MaterializedPortContract {
    fn from(port: &PortDef) -> Self {
        Self {
            index: port.index,
            path: port.path.clone(),
            direction: port.direction,
        }
    }
}

/// Exact typed endpoint banks owned by one materialized device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterializedDevicePortsContract {
    pub interface: Vec<MaterializedPortContract>,
    pub nvlink: Vec<MaterializedPortContract>,
}

impl MaterializedDevicePortsContract {
    fn new(interface: &[PortDef], nvlink: &[PortDef]) -> Self {
        Self {
            interface: interface
                .iter()
                .map(MaterializedPortContract::from)
                .collect(),
            nvlink: nvlink.iter().map(MaterializedPortContract::from).collect(),
        }
    }
}

/// Exact bit-preserving position projected into a materialized row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaterializedPositionContract {
    pub x_bits: u64,
    pub y_bits: u64,
    pub z_bits: u64,
}

impl From<PositionDef> for MaterializedPositionContract {
    fn from(position: PositionDef) -> Self {
        Self {
            x_bits: position.x.to_bits(),
            y_bits: position.y.to_bits(),
            z_bits: position.z.to_bits(),
        }
    }
}

/// Exact part facts retained by a materialized physical row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterializedPartContract {
    pub manufacturer: String,
    pub part_number: String,
    pub sku: Option<String>,
    pub vendor: Option<String>,
    pub model: Option<String>,
    pub description: Option<String>,
    pub uom: String,
    pub qty: u32,
    pub tags: Vec<String>,
    pub unit_price_bits: Option<u64>,
    pub currency: Option<String>,
}

impl From<&PartSpec> for MaterializedPartContract {
    fn from(part: &PartSpec) -> Self {
        Self {
            manufacturer: part.manufacturer.clone(),
            part_number: part.part_number.clone(),
            sku: part.sku.clone(),
            vendor: part.vendor.clone(),
            model: part.model.clone(),
            description: part.description.clone(),
            uom: part.uom.clone(),
            qty: part.qty,
            tags: part.tags.clone(),
            unit_price_bits: part.unit_price.map(f64::to_bits),
            currency: part.currency.clone(),
        }
    }
}

/// Complete source-backed connector projection behind one stable identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterializedConnectorContract {
    pub connector_type: String,
    pub capacity: u8,
    pub bind_port: Option<String>,
    pub parent: Option<String>,
    pub parent_index: Option<u32>,
    pub position: Option<MaterializedPositionContract>,
    pub mate_key: Option<String>,
    pub bundle: Option<String>,
    pub label: Option<String>,
    pub position_labels: Option<Vec<String>>,
    pub part: Option<MaterializedPartContract>,
    pub medium: Option<CableMedium>,
}

/// Complete source-backed panel projection behind one stable identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterializedPanelContract {
    pub row_layout: Option<fabric_model::PanelRowLayout>,
    pub port_indexing: fabric_model::materialized::PanelPortIndexing,
    pub rack_id: String,
    pub positions: u32,
    pub connector_type: String,
    pub front_connector: Option<String>,
    pub back_connector: Option<String>,
    pub panel_type: String,
    pub label: Option<String>,
    pub back_positions: Option<u32>,
    pub wiring: Option<WiringPattern>,
    pub position: Option<MaterializedPositionContract>,
    /// Absent for a tray module, which has no height of its own; exactly one of this and `tray`.
    pub height_u: Option<u32>,
    pub tray: Option<fabric_model::materialized::MvTrayPosition>,
    pub ports_front: Vec<String>,
    pub ports_back: Vec<String>,
}

/// Complete cable facts that are independently derivable from a source mate pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterializedCableContract {
    pub public_id: String,
    pub connector_a: String,
    pub connector_b: String,
    pub strand_count: u16,
    /// `None` for an authored unknown length (RT-ARCH-794).
    pub length_bits: Option<u64>,
    /// The authored reason for an unknown length (RT-ARCH-794).
    pub length_unknown: Option<String>,
    pub bundle: Option<String>,
    pub mate_key: String,
    pub part: Option<MaterializedPartContract>,
    pub medium: CableMedium,
    pub polarity: Option<PolarityType>,
}

/// Source facts that determine every strand row of one cable (RT-ARCH-034).
///
/// Retained once per cable, never per strand: [`Self::strands`] derives the
/// exact rows on demand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterializedStrandBasis {
    /// Public cable identity that owns and names the strands.
    pub cable_id: String,
    pub connector_a: ConnectorId,
    pub connector_b: ConnectorId,
    /// Catalogued position count of the (equal-capacity) mated connectors.
    pub strand_count: u8,
    /// `None` for an authored unknown length (RT-ARCH-794).
    pub length_bits: Option<u64>,
    /// Far-end position for each near-end position, from the cable's authored
    /// binary position map; `None` is a straight cable (position to the same
    /// position). A position the map does not carry stays `None` in the
    /// vector and no materialized row can meet it.
    pub far_positions: Option<Vec<Option<u16>>>,
}

/// One exact strand row derived from source cable and connector facts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaterializedStrandFact<'a> {
    pub cable_id: &'a str,
    pub index: u8,
    pub connector_a: &'a ConnectorId,
    pub position_a: u8,
    pub connector_b: &'a ConnectorId,
    pub position_b: Option<u16>,
    pub length_bits: Option<u64>,
}

impl MaterializedStrandFact<'_> {
    /// Canonical strand identity `<cable_id>:<index>`.
    pub fn id(&self) -> String {
        format!("{}:{}", self.cable_id, self.index)
    }

    /// Whether `id` is exactly [`Self::id`], without allocating.
    pub fn is_id(&self, id: &str) -> bool {
        exact_strand_identity_matches(id, self.cable_id, self.index)
    }
}

impl MaterializedStrandBasis {
    /// Every strand row of this cable, in index order: strand `i` leaves
    /// `connector_a` at position `i` and reaches `connector_b` at the same
    /// position or at the authored map's counterpart.
    pub fn strands(&self) -> impl ExactSizeIterator<Item = MaterializedStrandFact<'_>> + '_ {
        (0..self.strand_count).map(move |index| MaterializedStrandFact {
            cable_id: &self.cable_id,
            index,
            connector_a: &self.connector_a,
            position_a: index,
            connector_b: &self.connector_b,
            position_b: match &self.far_positions {
                None => Some(u16::from(index)),
                Some(map) => map[usize::from(index)],
            },
            length_bits: self.length_bits,
        })
    }
}

/// Complete source-backed rack projection behind one stable rack identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterializedRackContract {
    /// Exact typed Hall ancestor in the persisted hierarchy, if any.
    pub hall_id: Option<String>,
    pub row: Option<String>,
    pub position: Option<u32>,
    pub position_3d: Option<MaterializedPositionContract>,
    pub rack_type: String,
    pub template: Option<String>,
}

/// Complete source-backed transceiver projection behind one stable identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterializedTransceiverContract {
    pub catalog_ref: Option<String>,
    pub form_factor: Option<String>,
    pub capacity_bps: u64,
    pub bind_port: String,
    pub connectors: Vec<String>,
    pub connector_types: Vec<String>,
    pub connector_lane_ports: Vec<Vec<String>>,
    pub device_path: Option<String>,
    pub port_index: Option<u32>,
    pub port_label: Option<String>,
    pub part: Option<MaterializedPartContract>,
}

fn source_transceiver_contract(
    tx: &fabric_model::TransceiverDef,
) -> MaterializedTransceiverContract {
    MaterializedTransceiverContract {
        catalog_ref: tx.catalog_ref.clone(),
        form_factor: tx.form_factor.clone(),
        capacity_bps: tx.capacity_bps,
        bind_port: tx.bind_port.clone(),
        connectors: tx.connector_ids.clone(),
        connector_types: tx.connector_types.clone(),
        connector_lane_ports: tx.connector_lane_ports.clone(),
        device_path: tx.device_path.clone(),
        port_index: tx.port_index,
        port_label: tx.port_label.clone(),
        part: part_contract(tx.part.as_ref()),
    }
}

fn observed_transceiver_contract(
    tx: &fabric_model::materialized::MvTransceiver,
) -> MaterializedTransceiverContract {
    MaterializedTransceiverContract {
        catalog_ref: tx.catalog_ref.clone(),
        form_factor: tx.form_factor.clone(),
        capacity_bps: tx.capacity_bps,
        bind_port: tx.bind_port.clone(),
        connectors: tx.connectors.clone(),
        connector_types: tx.connector_types.clone(),
        connector_lane_ports: tx.connector_lane_ports.clone(),
        device_path: tx.device_path.clone(),
        port_index: tx.port_index,
        port_label: tx.port_label.clone(),
        part: part_contract(tx.part.as_ref()),
    }
}

/// Exact bundle kind, independent of the DSL enum's trait surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaterializedBundleType {
    Conduit,
    CableTray,
    Pathway,
    Logical,
    RedundancyGroup,
}

impl From<BundleTypeDef> for MaterializedBundleType {
    fn from(kind: BundleTypeDef) -> Self {
        match kind {
            BundleTypeDef::Conduit => Self::Conduit,
            BundleTypeDef::CableTray => Self::CableTray,
            BundleTypeDef::Pathway => Self::Pathway,
            BundleTypeDef::Logical => Self::Logical,
            BundleTypeDef::RedundancyGroup => Self::RedundancyGroup,
        }
    }
}

/// Complete bundle projection behind one stable bundle identity.
///
/// Membership is the exact multiset of public cable identities, sorted for
/// comparison because producer cable order is not a physical fact. Weight
/// aggregates are exact bit patterns recomputed from the member cable rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterializedBundleContract {
    pub bundle_type: MaterializedBundleType,
    pub description: Option<String>,
    pub location: Option<String>,
    pub cables: Vec<String>,
    pub weight_kg_per_m_bits: Option<u64>,
    pub total_weight_kg_bits: Option<u64>,
    pub weight_source: Option<MvWeightSource>,
}

/// Source-backed facts of one standalone bundle row (RT-ARCH-034).
///
/// Membership is the exact sorted multiset of public cable identities. Weight
/// aggregates are not source facts: the validator recomputes them bit-exactly
/// from the member cable rows (see [`MaterializedBundleContract`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterializedBundleRowContract {
    pub bundle_type: MaterializedBundleType,
    pub description: Option<String>,
    pub location: Option<String>,
    pub cables: Vec<String>,
}

/// Complete bill-of-materials row behind one stable BOM identity
/// (RT-ARCH-034).
///
/// Expected rows are derived from the exact source part facts of rack
/// equipment, racks, panel chassis/modules/accessories, switches, GPUs,
/// NVSwitches, computes, independently derived binary cables and cable
/// assemblies. Transceiver parts are carried by
/// [`MaterializedTransceiverContract::part`]; materialization semantics emit
/// no transceiver BOM row, so such a row is phantom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterializedBomRowContract {
    pub category: String,
    pub component: String,
    pub part: MaterializedPartContract,
    pub length_bits: Option<u64>,
}

/// Materialized-view contract used by the trust validator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterializedContract {
    devices: BTreeSet<String>,
    device_ports: BTreeMap<String, MaterializedDevicePortsContract>,
    device_heights: BTreeMap<String, Option<u32>>,
    device_positions: BTreeMap<String, Option<MaterializedPositionContract>>,
    device_parts: BTreeMap<String, Option<MaterializedPartContract>>,
    device_rack_placements: BTreeMap<String, fabric_model::RackPlacement>,
    faceplate_labels: BTreeMap<String, String>,
    rack_elevation_absences: BTreeMap<String, fabric_model::RackElevationAbsence>,
    device_hardware_facts: BTreeMap<String, fabric_model::DeviceHardwareFacts>,
    rack_positions: BTreeMap<String, Option<MaterializedPositionContract>>,
    rack_rows: BTreeMap<String, Option<String>>,
    device_forwarding: BTreeMap<String, fabric_model::internal_topology::DeviceLogicalForwarding>,
    logical_physical_intents:
        BTreeMap<String, Option<fabric_model::internal_topology::LogicalLinkPhysicalIntent>>,
    connectors: BTreeSet<String>,
    connector_contracts: BTreeMap<String, MaterializedConnectorContract>,
    panels: BTreeSet<String>,
    panel_contracts: BTreeMap<String, MaterializedPanelContract>,
    transceivers: BTreeSet<String>,
    /// Every transceiver fact behind each stable transceiver identity.
    transceiver_contracts: BTreeMap<String, MaterializedTransceiverContract>,
    /// Every rack fact behind each stable rack identity. A FabricDef whose
    /// hierarchy cannot resolve a rack's typed Hall contributes no row for it;
    /// the validator reports that rack as `RackProjectionInvalid`.
    rack_contracts: BTreeMap<String, MaterializedRackContract>,
    /// Every standalone bundle row behind each stable bundle identity.
    bundle_contracts: BTreeMap<String, MaterializedBundleRowContract>,
    /// Every BOM row behind each stable BOM identity.
    bom_contracts: BTreeMap<String, MaterializedBomRowContract>,
    /// Identities repeated by the source (bundles) or by the rows a contract
    /// was derived from; normalizing them into one map row must not hide them.
    duplicate_bundle_ids: BTreeSet<String>,
    duplicate_bom_ids: BTreeSet<String>,
    /// Exact source mate-key identities, independent of public display IDs.
    cables: BTreeSet<String>,
    /// Strand cardinality per exact source mate key. Exact rows are checked in
    /// deterministic cable-local order without retaining per-strand keys.
    strands: BTreeMap<String, usize>,
    /// Per-cable strand derivation inputs, keyed by exact source mate key.
    /// Empty on an observed (view) contract and on the validator's internal
    /// contract, which derives each basis per cable and drops it.
    strand_bases: BTreeMap<String, MaterializedStrandBasis>,
}

impl MaterializedContract {
    pub fn devices(&self) -> &BTreeSet<String> {
        &self.devices
    }

    pub fn device_ports(&self) -> &BTreeMap<String, MaterializedDevicePortsContract> {
        &self.device_ports
    }

    /// Exact authored height, including unknown, keyed by device identity.
    pub fn device_heights(&self) -> &BTreeMap<String, Option<u32>> {
        &self.device_heights
    }

    pub fn connectors(&self) -> &BTreeSet<String> {
        &self.connectors
    }

    pub fn connector_contracts(&self) -> &BTreeMap<String, MaterializedConnectorContract> {
        &self.connector_contracts
    }

    pub fn panels(&self) -> &BTreeSet<String> {
        &self.panels
    }

    pub fn panel_contracts(&self) -> &BTreeMap<String, MaterializedPanelContract> {
        &self.panel_contracts
    }

    pub fn transceivers(&self) -> &BTreeSet<String> {
        &self.transceivers
    }

    pub fn transceiver_contracts(&self) -> &BTreeMap<String, MaterializedTransceiverContract> {
        &self.transceiver_contracts
    }

    pub fn rack_contracts(&self) -> &BTreeMap<String, MaterializedRackContract> {
        &self.rack_contracts
    }

    /// Exact standalone bundle rows, including implicit Logical bundles named
    /// only by source mate pairs.
    pub fn bundle_contracts(&self) -> &BTreeMap<String, MaterializedBundleRowContract> {
        &self.bundle_contracts
    }

    /// Exact bill-of-materials rows keyed by BOM identity.
    pub fn bom_contracts(&self) -> &BTreeMap<String, MaterializedBomRowContract> {
        &self.bom_contracts
    }

    pub fn cables(&self) -> &BTreeSet<String> {
        &self.cables
    }

    pub fn strands(&self) -> &BTreeMap<String, usize> {
        &self.strands
    }

    /// Exact, total strand rows of the source cable behind `mate_key`
    /// (RT-ARCH-034), derived from its retained per-cable basis. `None` when
    /// the source has no valid named cable for the key, or when this is an
    /// observed contract.
    pub fn expected_strands(
        &self,
        mate_key: &str,
    ) -> Option<impl ExactSizeIterator<Item = MaterializedStrandFact<'_>> + '_> {
        self.strand_bases
            .get(mate_key)
            .map(MaterializedStrandBasis::strands)
    }

    pub fn strand_bases(&self) -> &BTreeMap<String, MaterializedStrandBasis> {
        &self.strand_bases
    }
}

/// First conflicting fact behind one typed identity (RT-ARCH-034).
///
/// Only the first conflicting key is carried, so a mismatch stays small at any
/// scale. `expected_rows`/`observed_rows` count the rows each side holds for
/// the key: `0` means absent (the value is `None`), more than `1` means a
/// duplicate identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterializedFactConflict<V> {
    pub key: String,
    pub expected: Option<V>,
    pub observed: Option<V>,
    pub expected_rows: usize,
    pub observed_rows: usize,
}

/// First conflicting row of an identity-keyed physical family (RT-ARCH-034).
/// Rows are canonical JSON (exact finite floats round-trip), listed for the
/// one conflicting key only; an empty side means the key is absent there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterializedRowConflict {
    pub family: &'static str,
    pub key: String,
    pub expected: Vec<String>,
    pub observed: Vec<String>,
}

/// Structured materialization obligations that failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MaterializedUnmet {
    /// The claimed source assembly fails the shared engine-free admission rules.
    InvalidCableAssembly {
        reason: String,
    },
    MissingDevice {
        path: String,
    },
    PhantomDevice {
        path: String,
    },
    DuplicateDevice {
        path: String,
    },
    DuplicateSourceDevice {
        path: String,
    },
    DevicePortsMismatch {
        path: String,
        expected: MaterializedDevicePortsContract,
        actual: MaterializedDevicePortsContract,
    },
    /// Source provenance differs. `conflict.key` names the first differing
    /// member (`attribution`, `documents[i]`, `devices[<path>]`, ...) and both
    /// sides carry its canonical JSON.
    SourceOriginsMismatch {
        conflict: Box<MaterializedFactConflict<String>>,
    },
    /// Passive physical inventory differs in identity, role, owner, height or
    /// part. Keyed by rack-equipment path.
    RackEquipmentMismatch {
        conflict: Box<MaterializedRowConflict>,
    },
    /// The source rack-equipment inventory is itself invalid.
    RackEquipmentSourceInvalid {
        reason: String,
    },
    /// Authored facility geometry or the independently recomputed constraint
    /// results changed. Keyed by family and row identity.
    PhysicalContextMismatch {
        conflict: Box<MaterializedRowConflict>,
    },
    /// One cable's independently recomputed fixed-route assessment differs.
    /// Keyed by cable id; producer order is not a fact.
    CableRouteMismatch {
        conflict: Box<MaterializedRowConflict>,
    },
    /// The source's fixed-route assessment could not be recomputed.
    PhysicalAssessmentInvalid {
        reason: String,
    },
    DeviceHardwareFactsMismatch {
        conflict: Box<MaterializedFactConflict<fabric_model::DeviceHardwareFacts>>,
    },
    DevicePositionsMismatch {
        conflict: Box<MaterializedFactConflict<Option<MaterializedPositionContract>>>,
    },
    /// Source-backed device part identity or optional part attributes changed.
    DevicePartsMismatch {
        conflict: Box<MaterializedFactConflict<Option<MaterializedPartContract>>>,
    },
    /// Exact authored rack-relative placement was added, removed or changed.
    DeviceRackPlacementsMismatch {
        conflict: Box<MaterializedFactConflict<fabric_model::RackPlacement>>,
    },
    /// RT-ARCH-813: the vendor faceplate labels of ports differ between source and view.
    FaceplateLabelsMismatch {
        conflict: Box<MaterializedFactConflict<String>>,
    },
    /// RT-ARCH-088: typed rack-U absences differ between source and view.
    RackElevationAbsencesMismatch {
        conflict: Box<MaterializedFactConflict<fabric_model::RackElevationAbsence>>,
    },
    InvalidRackPlacement {
        reason: String,
    },
    RackPositionsMismatch {
        conflict: Box<MaterializedFactConflict<Option<MaterializedPositionContract>>>,
    },
    RackRowsMismatch {
        conflict: Box<MaterializedFactConflict<Option<String>>>,
    },
    MissingRack {
        id: String,
    },
    PhantomRack {
        id: String,
    },
    DuplicateRack {
        id: String,
    },
    DuplicateSourceRack {
        id: String,
    },
    RackPhysicalMismatch {
        id: String,
        expected: MaterializedRackContract,
        actual: MaterializedRackContract,
    },
    RackProjectionInvalid {
        reason: String,
    },
    /// A transceiver fact other than capacity and connector lists (which have
    /// their own variants) differs behind a stable identity.
    TransceiverFactsMismatch {
        id: String,
        expected: Box<MaterializedTransceiverContract>,
        actual: Box<MaterializedTransceiverContract>,
    },
    /// A row of an identity-projected physical family (`facility`,
    /// `pathways`, `power_domains`, `route_policies`) is absent from the view.
    /// `row` is the row's canonical JSON.
    MissingPhysicalRow {
        family: &'static str,
        row: String,
    },
    /// The view carries a row (or an extra copy of a row) of an
    /// identity-projected physical family that the source does not.
    PhantomPhysicalRow {
        family: &'static str,
        row: String,
    },
    MissingBundle {
        id: String,
    },
    PhantomBundle {
        id: String,
    },
    DuplicateBundle {
        id: String,
    },
    DuplicateSourceBundle {
        id: String,
    },
    BundlePhysicalMismatch {
        id: String,
        expected: MaterializedBundleContract,
        actual: MaterializedBundleContract,
    },
    LogicalLinkPhysicalIntentMismatch {
        conflict: Box<
            MaterializedFactConflict<
                Option<fabric_model::internal_topology::LogicalLinkPhysicalIntent>,
            >,
        >,
    },
    DeviceLogicalForwardingMismatch {
        conflict:
            Box<MaterializedFactConflict<fabric_model::internal_topology::DeviceLogicalForwarding>>,
    },
    /// An internal-topology row (logical link, instance, fabric link,
    /// required NVLink port, fabric services or hierarchy node) differs from
    /// the authored row with the same identity. Both sides are canonical JSON.
    InternalTopologyMismatch {
        conflict: Box<MaterializedRowConflict>,
    },
    DeviceHeightMismatch {
        path: String,
        expected: Option<u32>,
        actual: Option<u32>,
    },
    MissingConnector {
        id: String,
    },
    PhantomConnector {
        id: String,
    },
    DuplicateConnector {
        id: String,
    },
    DuplicateSourceConnector {
        id: String,
    },
    ConnectorPhysicalMismatch {
        id: String,
        expected: MaterializedConnectorContract,
        actual: MaterializedConnectorContract,
    },
    ConnectorProjectionInvalid {
        id: String,
        reason: String,
    },
    MissingPanel {
        id: String,
    },
    PhantomPanel {
        id: String,
    },
    DuplicatePanel {
        id: String,
    },
    DuplicateSourcePanel {
        id: String,
    },
    PanelPhysicalMismatch {
        id: String,
        expected: MaterializedPanelContract,
        actual: MaterializedPanelContract,
    },
    PanelProjectionInvalid {
        id: String,
        reason: String,
    },
    MissingTransceiver {
        id: String,
    },
    PhantomTransceiver {
        id: String,
    },
    DuplicateTransceiver {
        id: String,
    },
    DuplicateSourceTransceiver {
        id: String,
    },
    TransceiverCapacityMismatch {
        id: String,
        expected_bps: u64,
        actual_bps: u64,
    },
    TransceiverConnectorsMismatch {
        id: String,
        expected: Vec<String>,
        actual: Vec<String>,
    },
    TransceiverConnectorTypesMismatch {
        id: String,
        expected: Vec<String>,
        actual: Vec<String>,
    },
    TransceiverPhysicalModelInvalid {
        id: String,
        reason: String,
    },
    DuplicateCable {
        id: String,
    },
    DuplicateCableMateKey {
        mate_key: String,
    },
    MissingCable {
        mate_key: String,
    },
    PhantomCable {
        mate_key: String,
    },
    SourceCablePairInvalid {
        mate_key: String,
        reason: String,
    },
    CablePhysicalMismatch {
        mate_key: String,
        expected: MaterializedCableContract,
        actual: MaterializedCableContract,
    },
    CableProjectionInvalid {
        mate_key: String,
        reason: String,
    },
    CableNamingProjectionInvalid {
        reason: String,
    },
    /// Trunk groups differ from the shared materializer projection
    /// (RT-ARCH-135): forged mass, split, limit, violation, or unassessed data.
    TrunkGroupProjectionInvalid {
        reason: String,
    },
    DuplicateStrand {
        id: String,
    },
    MissingStrands {
        mate_key: String,
        expected: usize,
        actual: usize,
    },
    PhantomStrands {
        mate_key: String,
        expected: usize,
        actual: usize,
    },
    StrandPhysicalMismatch {
        strand_id: String,
        reason: String,
    },
    StrandOrderMismatch {
        expected_cable_id: Option<String>,
        actual_cable_id: Option<String>,
    },
    MaterializationUnitsMismatch {
        expected: String,
        actual: String,
    },
    CableConnectorMissing {
        cable_id: String,
        connector_id: String,
    },
    CableHasZeroStrands {
        cable_id: String,
    },
    CableHasNonPositiveLength {
        cable_id: String,
    },
    StrandCableMissing {
        strand_id: String,
        cable_id: String,
    },
    StrandConnectorMissing {
        strand_id: String,
        connector_id: String,
    },
    StrandHasNonPositiveLength {
        strand_id: String,
    },
    BomHasZeroQuantity {
        part_number: String,
    },
    /// RT-ARCH-034: a source-derived BOM row is absent from the view.
    MissingBomRow {
        id: String,
    },
    /// RT-ARCH-034: the view carries a BOM row no source fact derives.
    PhantomBomRow {
        id: String,
    },
    /// RT-ARCH-034: the view repeats one BOM identity.
    DuplicateBomRow {
        id: String,
    },
    /// RT-ARCH-034: the source derives the same BOM identity twice.
    DuplicateSourceBomRow {
        id: String,
    },
    /// RT-ARCH-034: a BOM row's facts differ behind a stable identity.
    BomRowMismatch {
        id: String,
        expected: Box<MaterializedBomRowContract>,
        actual: Box<MaterializedBomRowContract>,
    },
}

/// Materialized validator failures.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum MaterializedValidationError {
    #[error(
        "authoritative materialized validation does not accept projection-eliding policy fields: {fields:?}"
    )]
    UnsupportedAuthoritativeProjection { fields: Vec<&'static str> },
    #[error("materialized view does not realize FabricDef contract: {0:?}")]
    Unmet(Vec<MaterializedUnmet>),
    #[error("materialized view could not be canonicalized for receipt hash: {0}")]
    Canonicalize(String),
    #[error(transparent)]
    Trust(#[from] TrustError),
    #[error(
        "materialized-view admission requires a predecessor that bound a checked connector catalog (RT-ARCH-361)"
    )]
    UnboundConnectorCatalog,
}

fn position_contract(position: Option<PositionDef>) -> Option<MaterializedPositionContract> {
    position.map(MaterializedPositionContract::from)
}

fn part_contract(part: Option<&PartSpec>) -> Option<MaterializedPartContract> {
    part.map(MaterializedPartContract::from)
}

/// Profiles of the catalog a contract resolves connector positions through.
type Catalog = BTreeMap<String, fabric_model::connector_geometry::ConnectorSpec>;

/// Position count through the given catalog, the tolerant persisted-model
/// lookup (RT-ARCH-766). Admission passes the predecessor's bound checked
/// catalog; the non-admitting comparators pass the built-in one.
fn connector_capacity(source: &ConnectorDef, catalog: &Catalog) -> Result<u8, String> {
    fabric_model::connector_geometry::connector_position_count(catalog, &source.connector_type)
        .map_err(|error| error.to_string())
}

fn expected_position_labels(source: &ConnectorDef, capacity: u8) -> Option<Vec<String>> {
    source.label_positions.as_ref().map(|template| {
        (0..capacity)
            .map(|position| {
                template
                    .replace("{pos}", &position.to_string())
                    .replace("{id}", &source.id.to_string())
                    .replace("{label}", source.label.as_deref().unwrap_or(""))
            })
            .collect()
    })
}

fn source_connector_contract(
    source: &ConnectorDef,
    catalog: &Catalog,
) -> Result<MaterializedConnectorContract, String> {
    let capacity = connector_capacity(source, catalog)?;
    Ok(MaterializedConnectorContract {
        connector_type: source.connector_type.clone(),
        capacity,
        bind_port: source.bind_port.clone(),
        parent: source.parent.clone(),
        parent_index: source.parent_index,
        position: position_contract(source.position),
        mate_key: source.mate_key.clone(),
        bundle: source.bundle_name.clone(),
        label: source.label.clone(),
        position_labels: expected_position_labels(source, capacity),
        part: part_contract(source.part.as_ref()),
        medium: source.medium,
    })
}

fn observed_connector_contract(connector: &MvConnector) -> MaterializedConnectorContract {
    MaterializedConnectorContract {
        connector_type: connector.connector_type.clone(),
        capacity: connector.capacity,
        bind_port: connector.bind_port.clone(),
        parent: connector.parent.clone(),
        parent_index: connector.parent_index,
        position: position_contract(connector.position),
        mate_key: connector.mate_key.clone(),
        bundle: connector.bundle.clone(),
        label: connector.label.clone(),
        position_labels: connector.position_labels.clone(),
        part: part_contract(connector.part.as_ref()),
        medium: connector.medium,
    }
}

fn source_mate_groups(fabric: &FabricDef) -> BTreeMap<&str, Vec<&ConnectorDef>> {
    let mut groups = BTreeMap::<&str, Vec<&ConnectorDef>>::new();
    for connector in &fabric.connectors {
        if let Some(mate_key) = connector.mate_key.as_deref() {
            groups.entry(mate_key).or_default().push(connector);
        }
    }
    groups
}

fn source_public_cable_ids(
    fabric: &FabricDef,
    groups: &BTreeMap<&str, Vec<&ConnectorDef>>,
) -> Result<BTreeMap<String, String>, String> {
    fn add_device<'a>(
        hierarchy: &GraphHierarchyIndex<'a>,
        path: &'a str,
        ports: &'a [PortDef],
        port_locales: &mut BTreeMap<std::borrow::Cow<'a, str>, &'a str>,
    ) -> Result<(), String> {
        let locale = fabric_model::cable_naming::owner_locale(hierarchy, path)?;
        for port in ports {
            if let Some(previous) =
                port_locales.insert(std::borrow::Cow::Borrowed(port.path.as_str()), locale)
            {
                return Err(format!(
                    "exact port identity '{}' has contradictory locales '{}' and '{}'",
                    port.path, previous, locale
                ));
            }
        }
        Ok(())
    }

    let hierarchy =
        GraphHierarchyIndex::build(&fabric.graph_hierarchy).map_err(|error| error.to_string())?;
    let mut port_locales = BTreeMap::<std::borrow::Cow<'_, str>, &str>::new();
    for switch in &fabric.switches {
        add_device(&hierarchy, &switch.path, &switch.ports, &mut port_locales)?;
    }
    for compute in &fabric.computes {
        add_device(&hierarchy, &compute.path, &compute.ports, &mut port_locales)?;
        add_device(
            &hierarchy,
            &compute.path,
            &compute.nvlink_ports,
            &mut port_locales,
        )?;
    }
    for group in &fabric.groups {
        for switch in &group.switches {
            add_device(&hierarchy, &switch.path, &switch.ports, &mut port_locales)?;
        }
        for compute in &group.computes {
            add_device(&hierarchy, &compute.path, &compute.ports, &mut port_locales)?;
            add_device(
                &hierarchy,
                &compute.path,
                &compute.nvlink_ports,
                &mut port_locales,
            )?;
        }
    }
    // A fabric terminal (a UPS, a PDU, a power inlet, a board, a package, a die) is located by
    // the same rule as a device port: the nearest rack above its owner, else the owner.
    if let Some(topology) = &fabric.internal_topology {
        for (path, owner) in topology.fabric_terminal_owners(&hierarchy)? {
            let locale = fabric_model::cable_naming::owner_locale(&hierarchy, owner)?;
            if let Some(previous) = port_locales.insert(std::borrow::Cow::Owned(path), locale) {
                return Err(format!(
                    "exact terminal identity has contradictory locales '{previous}' and '{locale}'"
                ));
            }
        }
    }

    let mut panel_racks = BTreeMap::<&str, &str>::new();
    for panel in &fabric.panels {
        for port in panel
            .front_ports
            .iter()
            .chain(panel.back_ports.iter())
            .flatten()
        {
            if port_locales
                .insert(
                    std::borrow::Cow::Borrowed(port.as_str()),
                    panel.rack_id.as_str(),
                )
                .is_some()
            {
                return Err(format!(
                    "duplicate exact panel/device port identity '{port}'"
                ));
            }
        }
        if let Some(previous) = panel_racks.insert(panel.id.as_str(), panel.rack_id.as_str()) {
            return Err(format!(
                "duplicate exact panel identity '{}' has rack owners '{}' and '{}'",
                panel.id, previous, panel.rack_id
            ));
        }
    }
    let connector_locale = |connector: &ConnectorDef| -> Result<String, String> {
        if let Some(bind_port) = connector.bind_port.as_deref() {
            return port_locales
                .get(bind_port)
                .copied()
                .map(str::to_string)
                .ok_or_else(|| {
                    format!(
                        "connector '{}' bind_port '{}' has no exact PortDef ownership",
                        connector.id, bind_port
                    )
                });
        }
        if let ConnectorId::PanelFace(face) = &connector.id {
            return panel_racks
                .get(face.panel_path.as_str())
                .copied()
                .map(str::to_string)
                .ok_or_else(|| {
                    format!(
                        "connector '{}' references unknown exact panel '{}'",
                        connector.id, face.panel_path
                    )
                });
        }
        Err(format!(
            "unbound connector '{}' has no typed PanelFace ownership",
            connector.id
        ))
    };

    let roles = fabric_model::cable_naming::CableRouteRoles::from_connections(&fabric.connections);
    let mut classified = Vec::with_capacity(groups.len());
    let mut mate_keys = Vec::with_capacity(groups.len());
    for (mate_key, pair) in groups {
        if pair.len() != 2 {
            return Err(format!(
                "source mate-key '{}' has {} connectors, expected exactly 2",
                mate_key,
                pair.len()
            ));
        }
        // The exact shared medium is a mate-pair obligation; cable naming
        // itself does not read it.
        match (pair[0].medium, pair[1].medium) {
            (Some(left), Some(right)) if left == right => {}
            (left, right) => {
                return Err(format!(
                    "source mate-key '{}' connector media differ: {left:?} vs {right:?}",
                    mate_key
                ))
            }
        }
        let input = fabric_model::cable_naming::CableNameInput {
            connector_a: pair[0],
            connector_b: pair[1],
        };
        let kind = fabric_model::cable_naming::classify(&input, &roles)
            .map_err(|error| format!("source mate-key '{mate_key}': {error}"))?;
        let left = connector_locale(pair[0])?;
        let right = connector_locale(pair[1])?;
        let locale = if left == right {
            left
        } else if left < right {
            format!("{left}__{right}")
        } else {
            format!("{right}__{left}")
        };
        classified.push(fabric_model::cable_naming::ClassifiedCable {
            kind,
            locale,
            connector_a: pair[0],
            connector_b: pair[1],
        });
        mate_keys.push((*mate_key).to_string());
    }

    // Sequencing, authored-id precedence and uniqueness have one owner shared
    // with batch and streaming materialization. This validator independently
    // re-derives the typed kind inputs and locales it feeds to that owner.
    let public_ids = fabric_model::cable_naming::assign_classified_cable_ids(&classified)?;
    Ok(mate_keys.into_iter().zip(public_ids).collect())
}

/// The source-projected length, or `None` for a cable whose authored length
/// is explicitly unknown (RT-ARCH-794): that length is never inferred.
fn expected_cable_length(
    pair: &[&ConnectorDef],
    policy: MaterializeDefaults,
    unknown_length: bool,
) -> Result<Option<f64>, String> {
    if unknown_length {
        return Ok(None);
    }
    fabric_model::materialized::materialized_cable_length_m(pair[0], pair[1], policy)
        .map(Some)
        .map_err(|error| error.to_string())
}

/// The source-side contract of one cable pair (RT-ARCH-1030): the capacities of its two connectors
/// agree, their media form one exact pair, the authored length is exact. The same check
/// [`validate_materialized_with_policy`] makes of every source pair, for a reader that holds
/// the pair of a cable type once and not a flat model.
pub fn check_source_cable_pair(
    mate_key: &str,
    pair: &[&ConnectorDef],
    catalog: &Catalog,
    unknown_length: Option<&str>,
    polarity: Option<fabric_model::PolarityType>,
) -> Result<(), MaterializedUnmet> {
    expected_cable_contract(
        mate_key,
        pair,
        mate_key,
        MaterializeDefaults::default(),
        catalog,
        unknown_length,
        polarity,
    )
    .map(|_| ())
    .map_err(|reason| MaterializedUnmet::SourceCablePairInvalid {
        mate_key: mate_key.to_owned(),
        reason,
    })
}

fn expected_cable_contract(
    mate_key: &str,
    pair: &[&ConnectorDef],
    public_id: &str,
    policy: MaterializeDefaults,
    catalog: &Catalog,
    unknown_length: Option<&str>,
    polarity: Option<fabric_model::PolarityType>,
) -> Result<MaterializedCableContract, String> {
    if pair.len() != 2 {
        return Err(format!(
            "source mate-key group has {} connectors, expected exactly 2",
            pair.len()
        ));
    }
    let left_capacity = connector_capacity(pair[0], catalog)?;
    let right_capacity = connector_capacity(pair[1], catalog)?;
    if left_capacity != right_capacity {
        return Err(format!(
            "source connector capacities differ: {left_capacity} vs {right_capacity}"
        ));
    }
    let medium = match (pair[0].medium, pair[1].medium) {
        (Some(left), Some(right)) if left == right => left,
        (left, right) => {
            return Err(format!(
                "source connector media do not form one exact pair: {left:?} vs {right:?}"
            ))
        }
    };
    let bundle = match (&pair[0].bundle_name, &pair[1].bundle_name) {
        (Some(left), Some(right)) if left == right => Some(left.clone()),
        _ => None,
    };
    let part = match (&pair[0].part, &pair[1].part) {
        (Some(left), Some(right)) if left.part_number == right.part_number => {
            let mut part = MaterializedPartContract::from(left);
            part.qty = 1;
            Some(part)
        }
        _ => None,
    };
    Ok(MaterializedCableContract {
        public_id: public_id.to_string(),
        connector_a: pair[0].id.to_string(),
        connector_b: pair[1].id.to_string(),
        strand_count: u16::from(left_capacity),
        length_bits: expected_cable_length(pair, policy, unknown_length.is_some())?
            .map(f64::to_bits),
        length_unknown: unknown_length.map(str::to_owned),
        bundle,
        mate_key: mate_key.to_string(),
        part,
        medium,
        polarity,
    })
}

fn observed_cable_contract(cable: &MvCable) -> MaterializedCableContract {
    MaterializedCableContract {
        public_id: cable.id.clone(),
        connector_a: cable.connector_a.to_string(),
        connector_b: cable.connector_b.to_string(),
        strand_count: cable.strand_count,
        length_bits: cable.length_m.map(f64::to_bits),
        length_unknown: cable.length_unknown.clone(),
        bundle: cable.bundle.clone(),
        mate_key: cable.mate_key.clone(),
        part: part_contract(cable.part.as_ref()),
        medium: cable.medium,
        polarity: cable.polarity,
    }
}

fn exact_strand_identity_matches(actual: &str, cable_id: &str, index: u8) -> bool {
    let Some(ordinal) = actual
        .strip_prefix(cable_id)
        .and_then(|suffix| suffix.strip_prefix(':'))
    else {
        return false;
    };
    if ordinal.is_empty()
        || !ordinal.bytes().all(|byte| byte.is_ascii_digit())
        || (ordinal.len() > 1 && ordinal.starts_with('0'))
    {
        return false;
    }
    ordinal.parse::<u8>() == Ok(index)
}

/// Per-cable strand derivation inputs from one exact source mate pair. The
/// pair, capacity, public identity and length are the same source facts the
/// cable contract uses; an authored binary position map is read directly,
/// never through either materializer's map helper.
fn source_strand_basis(
    fabric: &FabricDef,
    pair: &[&ConnectorDef],
    public_id: &str,
    policy: MaterializeDefaults,
    catalog: &Catalog,
    unknown_length: bool,
) -> Option<MaterializedStrandBasis> {
    let [left, right] = pair else {
        return None;
    };
    let strand_count = connector_capacity(left, catalog).ok()?;
    if connector_capacity(right, catalog).ok()? != strand_count {
        return None;
    }
    let length_bits = expected_cable_length(pair, policy, unknown_length)
        .ok()?
        .map(f64::to_bits);
    let near = left.id.to_string();
    let far_positions = left
        .authored_cable_id
        .as_ref()
        .and_then(|owner| fabric.binary_cable_position_maps.get(owner))
        .map(|mapping| {
            (0..u16::from(strand_count))
                .map(|position| {
                    mapping.strands.iter().find_map(|s| {
                        if s.a.terminal == near && s.a.position == position {
                            Some(s.b.position)
                        } else if s.b.terminal == near && s.b.position == position {
                            Some(s.a.position)
                        } else {
                            None
                        }
                    })
                })
                .collect()
        });
    Some(MaterializedStrandBasis {
        cable_id: public_id.to_string(),
        connector_a: left.id.clone(),
        connector_b: right.id.clone(),
        strand_count,
        length_bits,
        far_positions,
    })
}

/// Check one cable's contiguous strand block against the contract's exact
/// strand derivation (RT-ARCH-034); nothing here re-derives a strand fact.
fn validate_exact_strand_block<'a, 'e>(
    cable: &MvCable,
    expected: impl Iterator<Item = MaterializedStrandFact<'e>>,
    strands: &mut std::iter::Peekable<impl Iterator<Item = &'a MvStrand>>,
    unmet: &mut Vec<MaterializedUnmet>,
) {
    for fact in expected {
        let Some(next) = strands.peek() else {
            break;
        };
        if next.cable_id != cable.id {
            unmet.push(MaterializedUnmet::StrandOrderMismatch {
                expected_cable_id: Some(cable.id.clone()),
                actual_cable_id: Some(next.cable_id.clone()),
            });
            break;
        }
        let strand = strands
            .next()
            .expect("peeked materialized strand remains available");
        let exact = fact.is_id(&strand.id)
            && strand.cable_id == fact.cable_id
            && strand.index == fact.index
            && strand.end_a.connector_id == *fact.connector_a
            && strand.end_b.connector_id == *fact.connector_b
            && strand.end_a.position == fact.position_a
            && Some(u16::from(strand.end_b.position)) == fact.position_b
            && strand.length_m.map(f64::to_bits) == fact.length_bits;
        if !exact {
            unmet.push(MaterializedUnmet::StrandPhysicalMismatch {
                strand_id: strand.id.clone(),
                reason: "strand does not match its exact source cable identity, endpoint, position, or length projection".to_string(),
            });
        }
    }
}

fn source_panel_ports(
    fabric: &FabricDef,
    panel_id: &str,
    side: PanelSide,
    capacity: u32,
) -> Vec<String> {
    let mut ports = fabric
        .connectors
        .iter()
        .filter_map(|connector| match &connector.id {
            ConnectorId::PanelFace(face)
                if face.panel_path == panel_id && face.side == side && face.position < capacity =>
            {
                Some((face.position, connector.id.to_string()))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    ports.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
    ports.into_iter().map(|(_, id)| id).collect()
}

fn source_panel_contract(
    fabric: &FabricDef,
    panel_index: usize,
) -> Result<MaterializedPanelContract, String> {
    let panel = &fabric.panels[panel_index];
    panel.validate_authored_ports()?;
    let tray = panel
        .tray
        .as_ref()
        .map(|at| fabric_model::materialized::MvTrayPosition {
            tray_id: at.tray.clone(),
            position: at.position,
        });
    let height_u = match (panel.height_u, &tray) {
        (Some(height), None) if height > 0 => Some(height),
        (None, Some(_)) => None,
        _ => {
            return Err(
                "source panel has neither an explicit positive height_u nor a module tray position, or both"
                    .to_string(),
            )
        }
    };
    Ok(MaterializedPanelContract {
        row_layout: panel.row_layout,
        port_indexing: if panel.front_ports.is_some() {
            fabric_model::materialized::PanelPortIndexing::Ordered
        } else {
            fabric_model::materialized::PanelPortIndexing::PanelFaceIds
        },
        rack_id: panel.rack_id.clone(),
        positions: panel.positions,
        connector_type: panel.connector_type.clone(),
        front_connector: panel.front_connector.clone(),
        back_connector: panel.back_connector.clone(),
        panel_type: panel.panel_type.clone(),
        label: panel.label.clone(),
        back_positions: panel.back_positions,
        wiring: panel.wiring.clone(),
        position: position_contract(panel.position_3d),
        height_u,
        tray,
        ports_front: panel.front_ports.clone().unwrap_or_else(|| {
            source_panel_ports(fabric, &panel.id, PanelSide::Front, panel.positions)
        }),
        ports_back: panel.back_ports.clone().unwrap_or_else(|| {
            source_panel_ports(
                fabric,
                &panel.id,
                PanelSide::Back,
                panel.effective_back_positions(),
            )
        }),
    })
}

fn observed_panel_contract(panel: &MvPatchPanel) -> MaterializedPanelContract {
    MaterializedPanelContract {
        row_layout: panel.row_layout,
        port_indexing: panel.port_indexing,
        rack_id: panel.rack_id.clone(),
        positions: panel.positions,
        connector_type: panel.connector_type.clone(),
        front_connector: panel.front_connector.clone(),
        back_connector: panel.back_connector.clone(),
        panel_type: panel.panel_type.clone(),
        label: panel.label.clone(),
        back_positions: panel.back_positions,
        wiring: panel.wiring.clone(),
        position: position_contract(panel.position_3d),
        height_u: panel.height_u,
        tray: panel.tray.clone(),
        ports_front: panel.ports_front.clone(),
        ports_back: panel.ports_back.clone(),
    }
}

fn source_device_count(fabric: &FabricDef) -> usize {
    fabric
        .switches
        .len()
        .saturating_add(fabric.computes.len())
        .saturating_add(fabric.groups.iter().fold(0usize, |count, group| {
            count
                .saturating_add(group.switches.len())
                .saturating_add(group.computes.len())
        }))
}

fn source_device_paths(fabric: &FabricDef) -> impl Iterator<Item = &str> {
    fabric
        .switches
        .iter()
        .map(|device| device.path.as_str())
        .chain(fabric.computes.iter().map(|device| device.path.as_str()))
        .chain(fabric.groups.iter().flat_map(|group| {
            group
                .switches
                .iter()
                .map(|device| device.path.as_str())
                .chain(group.computes.iter().map(|device| device.path.as_str()))
        }))
}

/// Contract expected from the source FabricDef.
pub fn fabric_materialized_contract(fabric: &FabricDef) -> MaterializedContract {
    fabric_materialized_contract_with_strands(
        fabric,
        Some(MaterializeDefaults::default()),
        Some(MaterializeDefaults::default()),
        StrandBasisRetention::Retained,
        // Not an admission: a fabric whose authored connectors are invalid is rejected when it
        // is read and when its root is admitted; here the built-in catalog stands in for it.
        &fabric
            .connector_profiles()
            .unwrap_or_else(|_| fabric_model::breakout::default_connector_catalog()),
    )
    .contract
}

/// Source contract plus the exact source mate groups and public cable
/// identities it was derived from, so the validator derives them only once.
struct SourceContract<'a> {
    contract: MaterializedContract,
    mate_groups: BTreeMap<&'a str, Vec<&'a ConnectorDef>>,
    public_ids: Result<BTreeMap<String, String>, String>,
}

fn insert_contract_row<T>(
    rows: &mut BTreeMap<String, T>,
    duplicates: &mut BTreeSet<String>,
    id: String,
    row: T,
) {
    if rows.contains_key(&id) {
        duplicates.insert(id);
    } else {
        rows.insert(id, row);
    }
}

/// Independent BOM category of a switch-like device; mirrors the documented
/// materialization semantics, not the producer function.
fn source_switch_bom_category(tier: &str) -> &'static str {
    match tier {
        "gpu" => "gpu",
        "nvswitch" => "nvswitch",
        _ => "switch",
    }
}

fn bom_row(
    category: &str,
    component: &str,
    part: &PartSpec,
    length_bits: Option<u64>,
) -> MaterializedBomRowContract {
    MaterializedBomRowContract {
        category: category.to_string(),
        component: component.to_string(),
        part: MaterializedPartContract::from(part),
        length_bits,
    }
}

/// The BOM row an exact expected cable derives, if its source pair is priced.
fn cable_bom_row(
    cable: &MaterializedCableContract,
) -> Option<(String, MaterializedBomRowContract)> {
    cable.part.as_ref().map(|part| {
        (
            format!("cable:{}", cable.public_id),
            MaterializedBomRowContract {
                category: "cable".into(),
                component: cable.public_id.clone(),
                part: part.clone(),
                length_bits: cable.length_bits,
            },
        )
    })
}

/// RT-ARCH-105 schema 2 membership: mate keys of the authored binary members
/// of every purchased (part-bearing) membership assembly. Such an assembly is
/// one BOM unit, so its members derive no cable BOM row of their own.
fn purchased_member_mate_keys(fabric: &FabricDef) -> BTreeSet<&str> {
    let members: BTreeSet<&str> = fabric
        .cable_assemblies
        .iter()
        .filter(|assembly| assembly.part.is_some())
        .flat_map(|assembly| assembly.members.iter())
        .map(|member| member.segment_cable_id.as_str())
        .collect();
    fabric
        .connectors
        .iter()
        .filter(|connector| {
            connector
                .authored_cable_id
                .as_deref()
                .is_some_and(|id| members.contains(id))
        })
        .filter_map(|connector| connector.mate_key.as_deref())
        .collect()
}

/// RT-ARCH-034: every BOM row derivable from exact source part facts.
///
/// Cable rows need the full expected cable contract. The public contract
/// derives them here (`cable_policy` is `Some`); the validator passes `None`
/// and derives each cable row from the one expected cable contract it already
/// builds per cable, so no cable contract is computed twice.
fn source_bom_rows(
    fabric: &FabricDef,
    mate_groups: &BTreeMap<&str, Vec<&ConnectorDef>>,
    public_ids: Option<&BTreeMap<String, String>>,
    cable_policy: Option<MaterializeDefaults>,
    catalog: &Catalog,
) -> (
    BTreeMap<String, MaterializedBomRowContract>,
    BTreeSet<String>,
) {
    let mut rows = BTreeMap::new();
    let mut duplicates = BTreeSet::new();
    let mut add = |id: String, row| insert_contract_row(&mut rows, &mut duplicates, id, row);
    for item in &fabric.rack_equipment {
        if let Some(part) = &item.part {
            add(
                format!("rack_equipment:{}", item.path),
                bom_row("rack_equipment", &item.path, part, None),
            );
        }
    }
    for rack in &fabric.racks {
        if let Some(part) = &rack.part {
            add(
                format!("rack:{}", rack.id),
                bom_row("rack", &rack.id, part, None),
            );
        }
    }
    for panel in &fabric.panels {
        if let Some(part) = &panel.part {
            add(
                format!("panel:{}", panel.id),
                bom_row("patch_panel_chassis", &panel.id, part, None),
            );
        }
        for (index, part) in panel.modules.iter().enumerate() {
            add(
                format!("panel:{}:module:{index}", panel.id),
                bom_row("patch_panel_module", &panel.id, part, None),
            );
        }
        for (index, part) in panel.accessories.iter().enumerate() {
            add(
                format!("panel:{}:accessory:{index}", panel.id),
                bom_row("patch_panel_accessory", &panel.id, part, None),
            );
        }
    }
    let switches = fabric
        .switches
        .iter()
        .chain(fabric.groups.iter().flat_map(|group| group.switches.iter()));
    for sw in switches {
        if let Some(part) = &sw.part {
            let category = source_switch_bom_category(&sw.tier);
            add(
                format!("{category}:{}", sw.path),
                bom_row(category, &sw.path, part, None),
            );
        }
    }
    let computes = fabric
        .groups
        .iter()
        .flat_map(|group| group.computes.iter())
        .chain(fabric.computes.iter());
    for compute in computes {
        if let Some(part) = &compute.part {
            add(
                format!("compute:{}", compute.path),
                bom_row("compute", &compute.path, part, None),
            );
        }
    }
    if let (Some(public_ids), Some(policy)) = (public_ids, cable_policy) {
        let purchased_members = purchased_member_mate_keys(fabric);
        let unknown_length_cables = fabric_model::unknown_length_cables(fabric);
        let polarities = fabric_model::polarity::cable_polarities(fabric);
        for (mate_key, pair) in mate_groups {
            if purchased_members.contains(mate_key) {
                continue;
            }
            let Some(public_id) = public_ids.get(*mate_key) else {
                continue;
            };
            // An invalid source pair is reported by the cable family; it
            // derives no BOM row here.
            let Ok(cable) = expected_cable_contract(
                mate_key,
                pair,
                public_id,
                policy,
                catalog,
                unknown_length_cables.get(*mate_key).copied(),
                polarities.get(*mate_key).copied(),
            ) else {
                continue;
            };
            if let Some((id, row)) = cable_bom_row(&cable) {
                add(id, row);
            }
        }
    }
    for assembly in &fabric.cable_assemblies {
        if let Some(part) = &assembly.part {
            add(
                format!("cable_assembly:{}", assembly.id),
                bom_row(
                    "cable_assembly",
                    &assembly.id,
                    part,
                    assembly.length_nm.map(|length| length.meters().to_bits()),
                ),
            );
        }
    }
    (rows, duplicates)
}

fn observed_bom_rows(
    view: &MaterializedView,
) -> (
    BTreeMap<String, MaterializedBomRowContract>,
    BTreeSet<String>,
) {
    let mut rows = BTreeMap::new();
    let mut duplicates = BTreeSet::new();
    for item in &view.bom {
        insert_contract_row(
            &mut rows,
            &mut duplicates,
            item.id.clone(),
            MaterializedBomRowContract {
                category: item.category.clone(),
                component: item.component.clone(),
                part: MaterializedPartContract::from(&item.part),
                length_bits: item.length_m.map(f64::to_bits),
            },
        );
    }
    (rows, duplicates)
}

/// RT-ARCH-034: declared source bundles plus one implicit Logical row for
/// each bundle named by an exact source mate pair but not declared.
/// Membership is the sorted public cable IDs of source mate pairs whose two
/// connectors name the same bundle.
fn source_bundle_rows(
    fabric: &FabricDef,
    mate_groups: &BTreeMap<&str, Vec<&ConnectorDef>>,
    public_ids: Option<&BTreeMap<String, String>>,
) -> (
    BTreeMap<String, MaterializedBundleRowContract>,
    BTreeSet<String>,
) {
    let mut rows = BTreeMap::new();
    let mut duplicates = BTreeSet::new();
    for bundle in &fabric.bundles {
        insert_contract_row(
            &mut rows,
            &mut duplicates,
            bundle.name.clone(),
            MaterializedBundleRowContract {
                bundle_type: bundle.bundle_type.into(),
                description: bundle.description.clone(),
                location: bundle.location.clone(),
                cables: Vec::new(),
            },
        );
    }
    if let Some(public_ids) = public_ids {
        for (mate_key, pair) in mate_groups {
            if pair.len() != 2 {
                continue;
            }
            let (Some(left), Some(right)) = (&pair[0].bundle_name, &pair[1].bundle_name) else {
                continue;
            };
            if left != right {
                continue;
            }
            let Some(public_id) = public_ids.get(*mate_key) else {
                continue;
            };
            rows.entry(left.clone())
                .or_insert_with(|| MaterializedBundleRowContract {
                    bundle_type: MaterializedBundleType::Logical,
                    description: None,
                    location: None,
                    cables: Vec::new(),
                })
                .cables
                .push(public_id.clone());
        }
    }
    for row in rows.values_mut() {
        row.cables.sort_unstable();
    }
    (rows, duplicates)
}

fn observed_bundle_rows(
    view: &MaterializedView,
) -> (
    BTreeMap<String, MaterializedBundleRowContract>,
    BTreeSet<String>,
) {
    let mut rows = BTreeMap::new();
    let mut duplicates = BTreeSet::new();
    for bundle in &view.bundles {
        let mut cables = bundle.cables.clone();
        cables.sort_unstable();
        insert_contract_row(
            &mut rows,
            &mut duplicates,
            bundle.id.clone(),
            MaterializedBundleRowContract {
                bundle_type: bundle.bundle_type.into(),
                description: bundle.description.clone(),
                location: bundle.location.clone(),
                cables,
            },
        );
    }
    (rows, duplicates)
}

/// Whether a source contract retains its per-cable strand bases.
///
/// RT-ARCH-034 (coordinator decision 2026-10-19 under the no-compromise
/// directive): validation streams one basis per cable and drops it, so the
/// transient strand derivation never scales with the cable count; only the
/// public inspection contract retains the whole map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StrandBasisRetention {
    Retained,
    StreamedPerCable,
}

fn fabric_materialized_contract_with_strands<'a>(
    fabric: &'a FabricDef,
    strand_policy: Option<MaterializeDefaults>,
    cable_bom_policy: Option<MaterializeDefaults>,
    retention: StrandBasisRetention,
    catalog: &Catalog,
) -> SourceContract<'a> {
    let include_strands = strand_policy.is_some();
    let mut devices = BTreeSet::new();
    let mut device_ports = BTreeMap::new();
    let mut device_heights = BTreeMap::new();
    let mut device_positions = BTreeMap::new();
    let mut device_parts = BTreeMap::new();
    for sw in &fabric.switches {
        devices.insert(sw.path.clone());
        device_heights.insert(sw.path.clone(), sw.height_u);
        device_positions.insert(sw.path.clone(), position_contract(sw.position_3d));
        device_parts.insert(sw.path.clone(), part_contract(sw.part.as_ref()));
        device_ports.insert(
            sw.path.clone(),
            MaterializedDevicePortsContract::new(&sw.ports, &[]),
        );
    }
    for comp in &fabric.computes {
        devices.insert(comp.path.clone());
        device_heights.insert(comp.path.clone(), comp.height_u);
        device_positions.insert(comp.path.clone(), position_contract(comp.position_3d));
        device_parts.insert(comp.path.clone(), part_contract(comp.part.as_ref()));
        device_ports.insert(
            comp.path.clone(),
            MaterializedDevicePortsContract::new(&comp.ports, &comp.nvlink_ports),
        );
    }
    for group in &fabric.groups {
        for sw in &group.switches {
            devices.insert(sw.path.clone());
            device_heights.insert(sw.path.clone(), sw.height_u);
            device_positions.insert(sw.path.clone(), position_contract(sw.position_3d));
            device_parts.insert(sw.path.clone(), part_contract(sw.part.as_ref()));
            device_ports.insert(
                sw.path.clone(),
                MaterializedDevicePortsContract::new(&sw.ports, &[]),
            );
        }
        for comp in &group.computes {
            devices.insert(comp.path.clone());
            device_heights.insert(comp.path.clone(), comp.height_u);
            device_positions.insert(comp.path.clone(), position_contract(comp.position_3d));
            device_parts.insert(comp.path.clone(), part_contract(comp.part.as_ref()));
            device_ports.insert(
                comp.path.clone(),
                MaterializedDevicePortsContract::new(&comp.ports, &comp.nvlink_ports),
            );
        }
    }

    let connectors = fabric
        .connectors
        .iter()
        .map(|connector| connector.id.to_string())
        .collect::<BTreeSet<_>>();
    let connector_contracts = fabric
        .connectors
        .iter()
        .filter_map(|connector| {
            source_connector_contract(connector, catalog)
                .ok()
                .map(|contract| (connector.id.to_string(), contract))
        })
        .collect();
    let panels = fabric
        .panels
        .iter()
        .map(|panel| panel.id.clone())
        .collect::<BTreeSet<_>>();
    let panel_contracts = fabric
        .panels
        .iter()
        .enumerate()
        .filter_map(|(index, panel)| {
            source_panel_contract(fabric, index)
                .ok()
                .map(|contract| (panel.id.clone(), contract))
        })
        .collect();
    let transceivers = fabric
        .transceivers
        .iter()
        .map(|tx| tx.id.clone())
        .collect::<BTreeSet<_>>();
    let transceiver_contracts = fabric
        .transceivers
        .iter()
        .map(|tx| (tx.id.clone(), source_transceiver_contract(tx)))
        .collect();
    let rack_contracts = source_rack_contracts(fabric)
        .map(|rows| {
            rows.into_iter()
                .filter_map(|(id, row)| row.ok().map(|contract| (id.to_string(), contract)))
                .collect()
        })
        .unwrap_or_default();
    let mate_groups = source_mate_groups(fabric);
    let public_ids = source_public_cable_ids(fabric, &mate_groups);
    let (bundle_contracts, duplicate_bundle_ids) =
        source_bundle_rows(fabric, &mate_groups, public_ids.as_ref().ok());
    let (bom_contracts, duplicate_bom_ids) = source_bom_rows(
        fabric,
        &mate_groups,
        public_ids.as_ref().ok(),
        cable_bom_policy,
        catalog,
    );
    let cables = mate_groups.keys().map(|key| (*key).to_string()).collect();
    let mut strands = BTreeMap::new();
    if include_strands {
        for (mate_key, pair) in &mate_groups {
            if pair.len() != 2 {
                continue;
            }
            let (Ok(left_capacity), Ok(right_capacity)) = (
                connector_capacity(pair[0], catalog),
                connector_capacity(pair[1], catalog),
            ) else {
                continue;
            };
            if left_capacity == right_capacity {
                strands.insert(mate_key.to_string(), usize::from(left_capacity));
            }
        }
    }
    let unknown_length_cables = fabric_model::unknown_length_cables(fabric);
    let strand_bases = match (strand_policy, public_ids.as_ref(), retention) {
        (Some(policy), Ok(public_ids), StrandBasisRetention::Retained) => mate_groups
            .iter()
            .filter_map(|(mate_key, pair)| {
                let public_id = public_ids.get(*mate_key)?;
                source_strand_basis(
                    fabric,
                    pair,
                    public_id,
                    policy,
                    catalog,
                    unknown_length_cables.contains_key(*mate_key),
                )
                .map(|basis| (mate_key.to_string(), basis))
            })
            .collect(),
        _ => BTreeMap::new(),
    };

    let contract = MaterializedContract {
        devices,
        device_ports,
        device_heights,
        device_positions,
        device_parts,
        device_rack_placements: fabric.device_rack_placements.clone(),
        faceplate_labels: fabric.port_faceplate_labels.clone(),
        rack_elevation_absences: fabric.rack_elevation_absences.clone(),
        device_hardware_facts: fabric.device_hardware_facts.clone(),
        device_forwarding: fabric
            .internal_topology
            .iter()
            .flat_map(|t| &t.device_forwarding)
            .map(|f| (f.owner_path.clone(), f.clone()))
            .collect(),
        logical_physical_intents: fabric
            .internal_topology
            .iter()
            .flat_map(|t| &t.logical_links)
            .map(|link| (link.id.to_string(), link.physical_intent))
            .collect(),
        rack_rows: fabric
            .racks
            .iter()
            .map(|r| (r.id.clone(), r.row.clone()))
            .collect(),
        rack_positions: fabric
            .racks
            .iter()
            .map(|rack| {
                (
                    rack.id.clone(),
                    rack.position_3d.map(MaterializedPositionContract::from),
                )
            })
            .collect(),
        connectors,
        connector_contracts,
        panels,
        panel_contracts,
        transceivers,
        transceiver_contracts,
        rack_contracts,
        bundle_contracts,
        bom_contracts,
        duplicate_bundle_ids,
        duplicate_bom_ids,
        cables,
        strands,
        strand_bases,
    };
    SourceContract {
        contract,
        mate_groups,
        public_ids,
    }
}

/// Contract observed in the materialized view.
pub fn materialized_view_contract(view: &MaterializedView) -> MaterializedContract {
    let cable_mate_keys = view
        .cables
        .iter()
        .map(|cable| (cable.id.as_str(), cable.mate_key.as_str()))
        .collect::<FxHashMap<_, _>>();
    let mut strand_counts_by_mate_key = FxHashMap::<&str, usize>::default();
    for strand in &view.strands {
        if let Some(mate_key) = cable_mate_keys.get(strand.cable_id.as_str()) {
            *strand_counts_by_mate_key.entry(*mate_key).or_default() += 1;
        }
    }
    let mut strands = BTreeMap::<String, usize>::new();
    for (mate_key, count) in strand_counts_by_mate_key {
        *strands.entry(mate_key.to_string()).or_default() += count;
    }
    let (bundle_contracts, duplicate_bundle_ids) = observed_bundle_rows(view);
    let (bom_contracts, duplicate_bom_ids) = observed_bom_rows(view);
    MaterializedContract {
        devices: view
            .devices
            .iter()
            .map(|device| device.path.clone())
            .collect(),
        device_ports: view
            .devices
            .iter()
            .map(|device| {
                (
                    device.path.clone(),
                    MaterializedDevicePortsContract::new(&device.ports, &device.nvlink_ports),
                )
            })
            .collect(),
        device_parts: view
            .devices
            .iter()
            .map(|device| (device.path.clone(), part_contract(device.part.as_ref())))
            .collect(),
        device_rack_placements: view.device_rack_placements.clone(),
        faceplate_labels: view.faceplate_labels.clone(),
        rack_elevation_absences: view.rack_elevation_absences.clone(),
        device_positions: view
            .devices
            .iter()
            .map(|device| (device.path.clone(), position_contract(device.position)))
            .collect(),
        device_heights: view
            .devices
            .iter()
            .map(|device| (device.path.clone(), device.height_u))
            .collect(),
        device_forwarding: view
            .internal_topology
            .iter()
            .flat_map(|t| &t.device_forwarding)
            .map(|f| (f.owner_path.clone(), f.clone()))
            .collect(),
        logical_physical_intents: view
            .internal_topology
            .iter()
            .flat_map(|t| &t.logical_links)
            .map(|link| (link.id.to_string(), link.physical_intent))
            .collect(),
        device_hardware_facts: view
            .devices
            .iter()
            .filter_map(|device| {
                device
                    .hardware_facts
                    .as_ref()
                    .map(|facts| (device.path.clone(), facts.clone()))
            })
            .collect(),
        rack_rows: view
            .racks
            .iter()
            .map(|r| (r.id.clone(), r.row.clone()))
            .collect(),
        rack_positions: view
            .racks
            .iter()
            .map(|rack| {
                (
                    rack.id.clone(),
                    rack.position_3d.map(MaterializedPositionContract::from),
                )
            })
            .collect(),
        connectors: view
            .connectors
            .iter()
            .map(|connector| connector.id.to_string())
            .collect(),
        connector_contracts: view
            .connectors
            .iter()
            .map(|connector| {
                (
                    connector.id.to_string(),
                    observed_connector_contract(connector),
                )
            })
            .collect(),
        panels: view.panels.iter().map(|panel| panel.id.clone()).collect(),
        panel_contracts: view
            .panels
            .iter()
            .map(|panel| (panel.id.clone(), observed_panel_contract(panel)))
            .collect(),
        transceivers: view.transceivers.iter().map(|tx| tx.id.clone()).collect(),
        transceiver_contracts: view
            .transceivers
            .iter()
            .map(|tx| (tx.id.clone(), observed_transceiver_contract(tx)))
            .collect(),
        rack_contracts: view
            .racks
            .iter()
            .map(|rack| (rack.id.clone(), observed_rack_contract(rack)))
            .collect(),
        bundle_contracts,
        bom_contracts,
        duplicate_bundle_ids,
        duplicate_bom_ids,
        cables: view
            .cables
            .iter()
            .map(|cable| cable.mate_key.clone())
            .collect(),
        strands,
        strand_bases: BTreeMap::new(),
    }
}

/// Validate that a materialized view realizes the source FabricDef and is
/// internally consistent enough to be used as an egress artifact source.
///
/// Not a trust admission (RT-ARCH-361): this comparator mints nothing and does
/// not re-prove cable-assembly active pairs. To admit a view, hold a
/// `Validated` FabricDef root and call `validate_materialized_view`.
pub fn validate_materialized(
    fabric: &FabricDef,
    view: &MaterializedView,
) -> Vec<MaterializedUnmet> {
    validate_materialized_with_policy(fabric, view, MaterializeDefaults::default())
}

/// Validate a materialized view against the exact policy supplied to its
/// producer.
///
/// Unlike [`validate_materialized`], this entry point does not assume
/// Euclidean distance with zero slack. It evaluates the currently implemented
/// obligations under the supplied length and unit policy; the policy's
/// `skip_*` fields do not relax those obligations. Authoritative witness
/// minting rejects projection-eliding flags and binds the remaining production
/// policy separately so an otherwise identical view cannot silently change
/// its claimed production semantics. RT-ARCH-034 tracks the materialized fact
/// families whose complete source bijection remains open.
///
/// Not a trust admission (RT-ARCH-361): this comparator mints nothing and does
/// not re-prove cable-assembly active pairs. To admit a view, hold a
/// `Validated` FabricDef root and call `validate_materialized_view`.
pub fn validate_materialized_with_policy(
    fabric: &FabricDef,
    view: &MaterializedView,
    policy: MaterializeDefaults,
) -> Vec<MaterializedUnmet> {
    let catalog = match fabric.connector_profiles() {
        Ok(catalog) => catalog,
        Err(error) => {
            return vec![MaterializedUnmet::InvalidCableAssembly {
                reason: error.to_string(),
            }]
        }
    };
    validate_materialized_with_catalog(fabric, view, policy, &catalog)
}

/// The authoritative comparison admission runs: connector positions resolve
/// through `catalog`, the checked catalog the predecessor bound (RT-ARCH-361,
/// RT-ARCH-766), not the built-in one.
pub(crate) fn validate_materialized_with_catalog(
    fabric: &FabricDef,
    view: &MaterializedView,
    policy: MaterializeDefaults,
    catalog: &Catalog,
) -> Vec<MaterializedUnmet> {
    validate_materialized_with_strand_policy(
        fabric,
        view,
        policy,
        StrandPolicy::Complete,
        BomPolicy::Complete,
        catalog,
    )
}

/// Validate a deliberately strand-elided diagnostic projection.
///
/// This entry point is non-authoritative: it never mints a trust witness. It
/// permits only complete strand elision (`strands` is empty) and complete BOM
/// elision (`bom` is empty, as produced by `skip_bom`); a non-empty strand or
/// BOM table is held to the same exact contract as the authoritative path.
///
/// Not a trust admission (RT-ARCH-361): this comparator mints nothing and does
/// not re-prove cable-assembly active pairs. To admit a view, hold a
/// `Validated` FabricDef root and call `validate_materialized_view`.
pub fn validate_materialized_diagnostic_projection(
    fabric: &FabricDef,
    view: &MaterializedView,
) -> Vec<MaterializedUnmet> {
    let policy = if view.strands.is_empty() {
        StrandPolicy::CompletelyElided
    } else {
        StrandPolicy::Complete
    };
    let bom = if view.bom.is_empty() {
        BomPolicy::CompletelyElided
    } else {
        BomPolicy::Complete
    };
    let catalog = match fabric.connector_profiles() {
        Ok(catalog) => catalog,
        Err(error) => {
            return vec![MaterializedUnmet::InvalidCableAssembly {
                reason: error.to_string(),
            }]
        }
    };
    validate_materialized_with_strand_policy(
        fabric,
        view,
        MaterializeDefaults::default(),
        policy,
        bom,
        &catalog,
    )
}

/// RT-ARCH-034: whether the exact BOM family is required. Only the
/// non-authoritative diagnostic projection may elide the complete BOM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BomPolicy {
    Complete,
    CompletelyElided,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StrandPolicy {
    Complete,
    CompletelyElided,
}

fn validate_materialized_with_strand_policy(
    fabric: &FabricDef,
    view: &MaterializedView,
    materialization_policy: MaterializeDefaults,
    strand_policy: StrandPolicy,
    bom_policy: BomPolicy,
    catalog: &Catalog,
) -> Vec<MaterializedUnmet> {
    if let Err(reason) =
        fabric_model::cable_assembly::validate_fabric_cable_assemblies(fabric, None)
    {
        return vec![MaterializedUnmet::InvalidCableAssembly { reason }];
    }
    let SourceContract {
        contract: expected,
        mate_groups: source_groups,
        public_ids: source_public_ids,
    } = fabric_materialized_contract_with_strands(
        fabric,
        (strand_policy == StrandPolicy::Complete).then_some(materialization_policy),
        None,
        StrandBasisRetention::StreamedPerCable,
        catalog,
    );
    let observed = materialized_view_contract(view);
    let mut unmet = Vec::new();
    if let Err(error) = fabric_model::materialized::validate_materialized_rack_placements(view) {
        unmet.push(MaterializedUnmet::InvalidRackPlacement {
            reason: error.to_string(),
        });
    }
    // RT-ARCH-034: each whole-family comparison stays the cheap faithful-path
    // check; only a failing family is grouped by key to locate and report its
    // first conflicting expected and observed facts.
    if expected.device_forwarding != observed.device_forwarding {
        unmet.push(MaterializedUnmet::DeviceLogicalForwardingMismatch {
            conflict: Box::new(first_fact_conflict(
                fabric
                    .internal_topology
                    .iter()
                    .flat_map(|t| &t.device_forwarding)
                    .map(|f| (f.owner_path.as_str(), f.clone())),
                view.internal_topology
                    .iter()
                    .flat_map(|t| &t.device_forwarding)
                    .map(|f| (f.owner_path.as_str(), f.clone())),
            )),
        });
    }
    if expected.logical_physical_intents != observed.logical_physical_intents
        || expected.logical_physical_intents.len()
            != fabric
                .internal_topology
                .as_ref()
                .map_or(0, |v| v.logical_links.len())
        || observed.logical_physical_intents.len()
            != view
                .internal_topology
                .as_ref()
                .map_or(0, |v| v.logical_links.len())
    {
        unmet.push(MaterializedUnmet::LogicalLinkPhysicalIntentMismatch {
            conflict: Box::new(first_fact_conflict(
                fabric
                    .internal_topology
                    .iter()
                    .flat_map(|t| &t.logical_links)
                    .map(|link| (link.id, link.physical_intent)),
                view.internal_topology
                    .iter()
                    .flat_map(|t| &t.logical_links)
                    .map(|link| (link.id, link.physical_intent)),
            )),
        });
    }
    validate_internal_topology_rows(fabric, view, &mut unmet);
    if expected.device_rack_placements != observed.device_rack_placements {
        unmet.push(MaterializedUnmet::DeviceRackPlacementsMismatch {
            conflict: Box::new(first_fact_conflict(
                expected
                    .device_rack_placements
                    .iter()
                    .map(|(path, placement)| (path.as_str(), placement.clone())),
                observed
                    .device_rack_placements
                    .iter()
                    .map(|(path, placement)| (path.as_str(), placement.clone())),
            )),
        });
    }
    if expected.faceplate_labels != observed.faceplate_labels {
        unmet.push(MaterializedUnmet::FaceplateLabelsMismatch {
            conflict: Box::new(first_fact_conflict(
                expected
                    .faceplate_labels
                    .iter()
                    .map(|(path, label)| (path.as_str(), label.clone())),
                observed
                    .faceplate_labels
                    .iter()
                    .map(|(path, label)| (path.as_str(), label.clone())),
            )),
        });
    }
    if expected.rack_elevation_absences != observed.rack_elevation_absences {
        unmet.push(MaterializedUnmet::RackElevationAbsencesMismatch {
            conflict: Box::new(first_fact_conflict(
                expected
                    .rack_elevation_absences
                    .iter()
                    .map(|(path, absence)| (path.as_str(), absence.clone())),
                observed
                    .rack_elevation_absences
                    .iter()
                    .map(|(path, absence)| (path.as_str(), absence.clone())),
            )),
        });
    }
    if expected.device_parts != observed.device_parts
        || observed.device_parts.len() != view.devices.len()
    {
        unmet.push(MaterializedUnmet::DevicePartsMismatch {
            conflict: Box::new(first_fact_conflict(
                expected
                    .device_parts
                    .iter()
                    .map(|(path, part)| (path.as_str(), part.clone())),
                view.devices
                    .iter()
                    .map(|device| (device.path.as_str(), part_contract(device.part.as_ref()))),
            )),
        });
    }
    if expected.device_positions != observed.device_positions
        || observed.device_positions.len() != view.devices.len()
    {
        unmet.push(MaterializedUnmet::DevicePositionsMismatch {
            conflict: Box::new(first_fact_conflict(
                expected
                    .device_positions
                    .iter()
                    .map(|(path, position)| (path.as_str(), *position)),
                view.devices
                    .iter()
                    .map(|device| (device.path.as_str(), position_contract(device.position))),
            )),
        });
    }
    if expected.device_hardware_facts != observed.device_hardware_facts {
        unmet.push(MaterializedUnmet::DeviceHardwareFactsMismatch {
            conflict: Box::new(first_fact_conflict(
                expected
                    .device_hardware_facts
                    .iter()
                    .map(|(path, facts)| (path.as_str(), facts.clone())),
                view.devices.iter().filter_map(|device| {
                    device
                        .hardware_facts
                        .as_ref()
                        .map(|facts| (device.path.as_str(), facts.clone()))
                }),
            )),
        });
    }
    if expected.rack_rows != observed.rack_rows {
        unmet.push(MaterializedUnmet::RackRowsMismatch {
            conflict: Box::new(first_fact_conflict(
                fabric
                    .racks
                    .iter()
                    .map(|rack| (rack.id.as_str(), rack.row.clone())),
                view.racks
                    .iter()
                    .map(|rack| (rack.id.as_str(), rack.row.clone())),
            )),
        });
    }
    if expected.rack_positions != observed.rack_positions
        || expected.rack_positions.len() != fabric.racks.len()
        || observed.rack_positions.len() != view.racks.len()
    {
        unmet.push(MaterializedUnmet::RackPositionsMismatch {
            conflict: Box::new(first_fact_conflict(
                fabric.racks.iter().map(|rack| {
                    (
                        rack.id.as_str(),
                        rack.position_3d.map(MaterializedPositionContract::from),
                    )
                }),
                view.racks.iter().map(|rack| {
                    (
                        rack.id.as_str(),
                        rack.position_3d.map(MaterializedPositionContract::from),
                    )
                }),
            )),
        });
    }
    validate_rack_family(fabric, view, &mut unmet);
    if let Err(reason) = fabric_model::rack_equipment::validate(fabric) {
        unmet.push(MaterializedUnmet::RackEquipmentSourceInvalid { reason });
    }
    let rack_equipment_row =
        |row: &fabric_model::RackEquipmentDef| (row.path.clone(), canonical_row(row));
    if let Some(conflict) = first_row_conflict(
        "rack_equipment",
        fabric.rack_equipment.iter().map(rack_equipment_row),
        view.rack_equipment.iter().map(rack_equipment_row),
    ) {
        unmet.push(MaterializedUnmet::RackEquipmentMismatch {
            conflict: Box::new(conflict),
        });
    }
    if fabric.source_origins != view.source_origins {
        unmet.push(MaterializedUnmet::SourceOriginsMismatch {
            conflict: Box::new(first_source_origins_conflict(
                fabric.source_origins.as_ref(),
                view.source_origins.as_ref(),
            )),
        });
    }
    validate_physical_context(fabric, view, &mut unmet);
    if let Err(error) = fabric_model::materialized::validate_materialized_trunk_groups(fabric, view)
    {
        unmet.push(MaterializedUnmet::TrunkGroupProjectionInvalid {
            reason: error.to_string(),
        });
    }

    if view.units != materialization_policy.units {
        unmet.push(MaterializedUnmet::MaterializationUnitsMismatch {
            expected: materialization_policy.units.to_string(),
            actual: view.units.clone(),
        });
    }

    compare_sets(
        expected.devices(),
        observed.devices(),
        |path| MaterializedUnmet::MissingDevice { path },
        |path| MaterializedUnmet::PhantomDevice { path },
        &mut unmet,
    );
    // The materialized identity boundary is the exact serialized device path,
    // independent of source collection or device kind. Avoid a second source
    // index on the faithful path: scan for duplicates only when cardinality
    // proves that the expected identity set collapsed at least one source row.
    if source_device_count(fabric) != expected.devices().len() {
        let mut seen = FxHashSet::<&str>::default();
        let mut duplicates = BTreeSet::new();
        for path in source_device_paths(fabric) {
            if !seen.insert(path) {
                duplicates.insert(path.to_string());
            }
        }
        unmet.extend(
            duplicates
                .into_iter()
                .map(|path| MaterializedUnmet::DuplicateSourceDevice { path }),
        );
    }
    for path in expected.devices().intersection(observed.devices()) {
        let expected_height = expected.device_heights()[path];
        let actual_height = observed.device_heights()[path];
        if expected_height != actual_height {
            unmet.push(MaterializedUnmet::DeviceHeightMismatch {
                path: path.clone(),
                expected: expected_height,
                actual: actual_height,
            });
        }

        let expected_ports = expected
            .device_ports()
            .get(path)
            .expect("every expected device has a typed port contract");
        let actual_ports = observed
            .device_ports()
            .get(path)
            .expect("every observed device has a typed port contract");
        if expected_ports != actual_ports {
            unmet.push(MaterializedUnmet::DevicePortsMismatch {
                path: path.clone(),
                expected: expected_ports.clone(),
                actual: actual_ports.clone(),
            });
        }
    }
    compare_sets(
        expected.connectors(),
        observed.connectors(),
        |id| MaterializedUnmet::MissingConnector { id },
        |id| MaterializedUnmet::PhantomConnector { id },
        &mut unmet,
    );
    // The root witness binds FabricDef bytes but does not validate source
    // identity uniqueness. Avoid a second hyperscale connector index on the
    // faithful path: only locate exact duplicates after cardinality proves
    // that the expected identity set collapsed at least one source row.
    if fabric.connectors.len() != expected.connectors().len() {
        // Use the exact displayed identity serialized by MaterializedView and
        // used as the contract key. Typed variants are intentionally not the
        // equivalence relation here: an authored Opaque ID can spell the same
        // identity as a Direct or PanelFace ID.
        let mut seen = FxHashSet::<String>::default();
        let mut duplicates = BTreeSet::new();
        for connector in &fabric.connectors {
            let id = connector.id.to_string();
            if !seen.insert(id.clone()) {
                duplicates.insert(id);
            }
        }
        unmet.extend(
            duplicates
                .into_iter()
                .map(|id| MaterializedUnmet::DuplicateSourceConnector { id }),
        );
    }
    for id in expected.connectors().intersection(observed.connectors()) {
        let Some(expected_connector) = expected.connector_contracts().get(id) else {
            continue;
        };
        let actual_connector = observed
            .connector_contracts()
            .get(id)
            .expect("every observed connector has a typed physical contract");
        if expected_connector != actual_connector {
            unmet.push(MaterializedUnmet::ConnectorPhysicalMismatch {
                id: id.clone(),
                expected: expected_connector.clone(),
                actual: actual_connector.clone(),
            });
        }
    }
    for connector in &fabric.connectors {
        if let Err(reason) = source_connector_contract(connector, catalog) {
            unmet.push(MaterializedUnmet::ConnectorProjectionInvalid {
                id: connector.id.to_string(),
                reason,
            });
        }
    }
    compare_sets(
        expected.panels(),
        observed.panels(),
        |id| MaterializedUnmet::MissingPanel { id },
        |id| MaterializedUnmet::PhantomPanel { id },
        &mut unmet,
    );
    if fabric.panels.len() != expected.panels().len() {
        let mut seen = FxHashSet::<&str>::default();
        let mut duplicates = BTreeSet::new();
        for panel in &fabric.panels {
            if !seen.insert(panel.id.as_str()) {
                duplicates.insert(panel.id.clone());
            }
        }
        unmet.extend(
            duplicates
                .into_iter()
                .map(|id| MaterializedUnmet::DuplicateSourcePanel { id }),
        );
    }
    for id in expected.panels().intersection(observed.panels()) {
        let Some(expected_panel) = expected.panel_contracts().get(id) else {
            continue;
        };
        let actual_panel = observed
            .panel_contracts()
            .get(id)
            .expect("every observed panel has a typed physical contract");
        if expected_panel != actual_panel {
            unmet.push(MaterializedUnmet::PanelPhysicalMismatch {
                id: id.clone(),
                expected: expected_panel.clone(),
                actual: actual_panel.clone(),
            });
        }
    }
    for (index, panel) in fabric.panels.iter().enumerate() {
        if let Err(reason) = source_panel_contract(fabric, index) {
            unmet.push(MaterializedUnmet::PanelProjectionInvalid {
                id: panel.id.clone(),
                reason,
            });
        }
        // RT-ARCH-766: schema validation accepts a 1:1 segment that changes
        // profile, so catalog active-pair conservation (E4) is re-proven
        // here, against the catalog this comparison resolves through.
        if let Some(segments) = panel.wiring.as_ref().and_then(|w| w.schedule()) {
            if let Err(error) =
                fabric_model::schema::validate_panel_schedule_profiles(segments, catalog)
            {
                unmet.push(MaterializedUnmet::PanelProjectionInvalid {
                    id: panel.id.clone(),
                    reason: error.to_string(),
                });
            }
        }
    }
    compare_sets(
        expected.transceivers(),
        observed.transceivers(),
        |id| MaterializedUnmet::MissingTransceiver { id },
        |id| MaterializedUnmet::PhantomTransceiver { id },
        &mut unmet,
    );
    if fabric.transceivers.len() != expected.transceivers().len() {
        let mut seen = FxHashSet::<&str>::default();
        let mut duplicates = BTreeSet::new();
        for transceiver in &fabric.transceivers {
            if !seen.insert(transceiver.id.as_str()) {
                duplicates.insert(transceiver.id.clone());
            }
        }
        unmet.extend(
            duplicates
                .into_iter()
                .map(|id| MaterializedUnmet::DuplicateSourceTransceiver { id }),
        );
    }
    compare_sets(
        expected.cables(),
        observed.cables(),
        |mate_key| MaterializedUnmet::MissingCable { mate_key },
        |mate_key| MaterializedUnmet::PhantomCable { mate_key },
        &mut unmet,
    );
    if strand_policy == StrandPolicy::Complete {
        for (mate_key, expected_count) in expected.strands() {
            let actual_count = observed.strands().get(mate_key).copied().unwrap_or(0);
            if actual_count < *expected_count {
                unmet.push(MaterializedUnmet::MissingStrands {
                    mate_key: mate_key.clone(),
                    expected: *expected_count,
                    actual: actual_count,
                });
            }
        }
        for (mate_key, actual_count) in observed.strands() {
            let expected_count = expected.strands().get(mate_key).copied().unwrap_or(0);
            if *actual_count > expected_count {
                unmet.push(MaterializedUnmet::PhantomStrands {
                    mate_key: mate_key.clone(),
                    expected: expected_count,
                    actual: *actual_count,
                });
            }
        }
    }

    duplicate_keys(
        view.devices.iter().map(|device| device.path.as_str()),
        |path| MaterializedUnmet::DuplicateDevice { path },
        &mut unmet,
    );
    duplicate_keys(
        view.connectors.iter().map(|conn| conn.id.to_string()),
        |id| MaterializedUnmet::DuplicateConnector { id },
        &mut unmet,
    );
    duplicate_keys(
        view.panels.iter().map(|panel| panel.id.as_str()),
        |id| MaterializedUnmet::DuplicatePanel { id },
        &mut unmet,
    );
    duplicate_keys(
        view.transceivers.iter().map(|tx| tx.id.as_str()),
        |id| MaterializedUnmet::DuplicateTransceiver { id },
        &mut unmet,
    );

    let observed_transceivers = view
        .transceivers
        .iter()
        .map(|tx| (tx.id.as_str(), tx))
        .collect::<BTreeMap<_, _>>();
    for expected_tx in &fabric.transceivers {
        let Some(actual_tx) = observed_transceivers.get(expected_tx.id.as_str()) else {
            continue;
        };
        if expected_tx.capacity_bps != actual_tx.capacity_bps {
            unmet.push(MaterializedUnmet::TransceiverCapacityMismatch {
                id: expected_tx.id.clone(),
                expected_bps: expected_tx.capacity_bps,
                actual_bps: actual_tx.capacity_bps,
            });
        }
        if expected_tx.connector_ids != actual_tx.connectors {
            unmet.push(MaterializedUnmet::TransceiverConnectorsMismatch {
                id: expected_tx.id.clone(),
                expected: expected_tx.connector_ids.clone(),
                actual: actual_tx.connectors.clone(),
            });
        }
        if expected_tx.connector_types != actual_tx.connector_types {
            unmet.push(MaterializedUnmet::TransceiverConnectorTypesMismatch {
                id: expected_tx.id.clone(),
                expected: expected_tx.connector_types.clone(),
                actual: actual_tx.connector_types.clone(),
            });
        }
        // Every remaining fact behind the identity. Capacity and connector
        // lists are neutralized here because their own variants report them.
        let expected_contract = source_transceiver_contract(expected_tx);
        let actual_contract = observed_transceiver_contract(actual_tx);
        let mut residual = actual_contract.clone();
        residual.capacity_bps = expected_contract.capacity_bps;
        residual.connectors = expected_contract.connectors.clone();
        residual.connector_types = expected_contract.connector_types.clone();
        if residual != expected_contract {
            unmet.push(MaterializedUnmet::TransceiverFactsMismatch {
                id: expected_tx.id.clone(),
                expected: Box::new(expected_contract),
                actual: Box::new(actual_contract),
            });
        }
    }
    validate_identity_projected_families(fabric, view, &mut unmet);
    for tx in &view.transceivers {
        if let Err(error) = tx.validate_physical_model(catalog) {
            unmet.push(MaterializedUnmet::TransceiverPhysicalModelInvalid {
                id: tx.id.clone(),
                reason: error.to_string(),
            });
        }
    }
    duplicate_keys(
        view.cables.iter().map(|cable| cable.id.as_str()),
        |id| MaterializedUnmet::DuplicateCable { id },
        &mut unmet,
    );
    duplicate_keys(
        view.cables.iter().map(|cable| cable.mate_key.as_str()),
        |mate_key| MaterializedUnmet::DuplicateCableMateKey { mate_key },
        &mut unmet,
    );
    let connector_ids = view
        .connectors
        .iter()
        .map(|connector| &connector.id)
        .collect::<FxHashSet<&ConnectorId>>();
    let cable_ids = view
        .cables
        .iter()
        .map(|cable| cable.id.as_str())
        .collect::<FxHashSet<_>>();
    if fabric.binary_cable_position_maps != view.binary_cable_position_maps {
        unmet.push(MaterializedUnmet::CableNamingProjectionInvalid { reason: "materialized binary position maps differ from the exact source identity/revision/ownership/strands".into() });
    }
    let source_public_ids = match source_public_ids {
        Ok(ids) => ids,
        Err(reason) => {
            unmet.push(MaterializedUnmet::CableNamingProjectionInvalid { reason });
            BTreeMap::new()
        }
    };
    validate_bundle_family(&expected, &observed, view, &mut unmet);
    let mut expected_cable_bom = BTreeMap::<String, MaterializedBomRowContract>::new();
    let purchased_members = purchased_member_mate_keys(fabric);
    let mut strand_cursor = view.strands.iter().peekable();
    // Both materializers emit each cable's strands as one contiguous block,
    // but their faithful cable order differs: the in-memory path follows
    // source mate-key order while the streaming path follows public cable-ID
    // assignment order. Drive the cursor from the observed cable rows so both
    // canonical producer orders remain valid without retaining a strand index.
    let unknown_length_cables = fabric_model::unknown_length_cables(fabric);
    let polarities = fabric_model::polarity::cable_polarities(fabric);
    for cable in &view.cables {
        let mate_key = cable.mate_key.as_str();
        let Some(pair) = source_groups.get(mate_key) else {
            continue;
        };
        let Some(public_id) = source_public_ids.get(mate_key) else {
            continue;
        };
        let expected_cable = match expected_cable_contract(
            mate_key,
            pair,
            public_id,
            materialization_policy,
            catalog,
            unknown_length_cables.get(mate_key).copied(),
            polarities.get(mate_key).copied(),
        ) {
            Ok(contract) => contract,
            Err(reason) => {
                unmet.push(MaterializedUnmet::SourceCablePairInvalid {
                    mate_key: mate_key.to_string(),
                    reason,
                });
                continue;
            }
        };
        if !purchased_members.contains(mate_key) {
            if let Some((id, row)) = cable_bom_row(&expected_cable) {
                expected_cable_bom.entry(id).or_insert(row);
            }
        }
        let actual_cable = observed_cable_contract(cable);
        if strand_policy == StrandPolicy::Complete {
            // Derived from the same source pair and public identity as the
            // cable contract, checked, then dropped: one basis at a time.
            match source_strand_basis(
                fabric,
                pair,
                public_id,
                materialization_policy,
                catalog,
                unknown_length_cables.contains_key(mate_key),
            ) {
                Some(basis) => validate_exact_strand_block(
                    cable,
                    basis.strands(),
                    &mut strand_cursor,
                    &mut unmet,
                ),
                // The basis and the cable contract share every source input,
                // so this is unreachable while `expected_cable` exists.
                None => unmet.push(MaterializedUnmet::SourceCablePairInvalid {
                    mate_key: mate_key.to_string(),
                    reason: "source cable has no exact strand derivation".to_string(),
                }),
            }
        }
        if expected_cable != actual_cable {
            unmet.push(MaterializedUnmet::CablePhysicalMismatch {
                mate_key: mate_key.to_string(),
                expected: expected_cable,
                actual: actual_cable,
            });
        }
        if cable.id.is_empty() {
            unmet.push(MaterializedUnmet::CableProjectionInvalid {
                mate_key: mate_key.to_string(),
                reason: "materialized public cable identity is empty".to_string(),
            });
        }
        if let Err(error) = fabric_model::validate_materialized_cable_length_projection(
            cable,
            pair[0],
            pair[1],
            materialization_policy,
            unknown_length_cables.contains_key(mate_key),
        ) {
            unmet.push(MaterializedUnmet::CableProjectionInvalid {
                mate_key: mate_key.to_string(),
                reason: error.to_string(),
            });
        }
        if let Err(error) = fabric_model::validate_materialized_cable_class_weight_projection(
            fabric, cable, pair[0], pair[1],
        ) {
            unmet.push(MaterializedUnmet::CableProjectionInvalid {
                mate_key: mate_key.to_string(),
                reason: error.to_string(),
            });
        }
    }
    if strand_policy == StrandPolicy::Complete {
        if let Some(strand) = strand_cursor.peek() {
            unmet.push(MaterializedUnmet::StrandOrderMismatch {
                expected_cable_id: None,
                actual_cable_id: Some(strand.cable_id.clone()),
            });
        }
    }
    for cable in &view.cables {
        for connector_id in [&cable.connector_a, &cable.connector_b] {
            if !connector_ids.contains(&connector_id) {
                unmet.push(MaterializedUnmet::CableConnectorMissing {
                    cable_id: cable.id.clone(),
                    connector_id: connector_id.to_string(),
                });
            }
        }
        if cable.strand_count == 0 {
            unmet.push(MaterializedUnmet::CableHasZeroStrands {
                cable_id: cable.id.clone(),
            });
        }
        if cable.length_m.is_some_and(|length| length <= 0.0) {
            unmet.push(MaterializedUnmet::CableHasNonPositiveLength {
                cable_id: cable.id.clone(),
            });
        }
    }

    for strand in &view.strands {
        if !cable_ids.contains(strand.cable_id.as_str()) {
            unmet.push(MaterializedUnmet::StrandCableMissing {
                strand_id: strand.id.clone(),
                cable_id: strand.cable_id.clone(),
            });
        }
        for connector_id in [&strand.end_a.connector_id, &strand.end_b.connector_id] {
            if !connector_ids.contains(&connector_id) {
                unmet.push(MaterializedUnmet::StrandConnectorMissing {
                    strand_id: strand.id.clone(),
                    connector_id: connector_id.to_string(),
                });
            }
        }
        if strand.length_m.is_some_and(|length| length <= 0.0) {
            unmet.push(MaterializedUnmet::StrandHasNonPositiveLength {
                strand_id: strand.id.clone(),
            });
        }
    }

    if bom_policy == BomPolicy::Complete {
        validate_bom_family(&expected, &expected_cable_bom, &observed, &mut unmet);
    }
    for item in &view.bom {
        if item.part.qty == 0 {
            unmet.push(MaterializedUnmet::BomHasZeroQuantity {
                part_number: item.part.part_number.clone(),
            });
        }
    }

    unmet
}

fn observed_rack_contract(rack: &MvRack) -> MaterializedRackContract {
    MaterializedRackContract {
        hall_id: rack.hall_id.clone(),
        row: rack.row.clone(),
        position: rack.position,
        position_3d: position_contract(rack.position_3d),
        rack_type: rack.rack_type.clone(),
        template: rack.template.clone(),
    }
}

/// RT-ARCH-034: exact rack-family bijection. Every source rack must appear
/// exactly once with every projected fact; the Hall is the first typed Hall
/// ancestor of the exact rack hierarchy node, never a parsed path prefix.
/// Source rack rows in source order, each either its exact contract or the
/// reason its typed Hall could not be resolved. The outer error is a
/// hierarchy that cannot be indexed at all.
#[allow(clippy::type_complexity)]
fn source_rack_contracts(
    fabric: &FabricDef,
) -> Result<Vec<(&str, Result<MaterializedRackContract, String>)>, String> {
    let hierarchy = if fabric.graph_hierarchy.is_empty() {
        None
    } else {
        Some(GraphHierarchyIndex::build(&fabric.graph_hierarchy)?)
    };
    let rows = fabric
        .racks
        .iter()
        .map(|rack| {
            let hall_id = match &hierarchy {
                None => Ok(None),
                Some(index) => index
                    .ancestor(&rack.id, fabric_model::schema::NodeKind::Hall)
                    .map(|hall| hall.map(|hall| hall.path.clone())),
            };
            let contract = hall_id.map(|hall_id| MaterializedRackContract {
                hall_id,
                row: rack.row.clone(),
                position: rack.position,
                position_3d: position_contract(rack.position_3d),
                rack_type: rack.rack_type.clone(),
                template: rack.template.clone(),
            });
            (rack.id.as_str(), contract)
        })
        .collect();
    Ok(rows)
}

fn validate_rack_family(
    fabric: &FabricDef,
    view: &MaterializedView,
    unmet: &mut Vec<MaterializedUnmet>,
) {
    let rows = match source_rack_contracts(fabric) {
        Ok(rows) => rows,
        Err(reason) => {
            unmet.push(MaterializedUnmet::RackProjectionInvalid { reason });
            return;
        }
    };
    let mut expected = BTreeMap::<&str, MaterializedRackContract>::new();
    let mut source_duplicates = BTreeSet::new();
    for (id, contract) in rows {
        let contract = match contract {
            Ok(contract) => contract,
            Err(reason) => {
                unmet.push(MaterializedUnmet::RackProjectionInvalid { reason });
                continue;
            }
        };
        if expected.insert(id, contract).is_some() {
            source_duplicates.insert(id.to_string());
        }
    }
    unmet.extend(
        source_duplicates
            .into_iter()
            .map(|id| MaterializedUnmet::DuplicateSourceRack { id }),
    );
    let mut observed = BTreeMap::<&str, &MvRack>::new();
    let mut observed_duplicates = BTreeSet::new();
    for rack in &view.racks {
        if observed.insert(rack.id.as_str(), rack).is_some() {
            observed_duplicates.insert(rack.id.clone());
        }
    }
    unmet.extend(
        observed_duplicates
            .into_iter()
            .map(|id| MaterializedUnmet::DuplicateRack { id }),
    );
    for id in expected.keys().filter(|id| !observed.contains_key(*id)) {
        unmet.push(MaterializedUnmet::MissingRack {
            id: (*id).to_string(),
        });
    }
    for id in observed.keys().filter(|id| !expected.contains_key(*id)) {
        unmet.push(MaterializedUnmet::PhantomRack {
            id: (*id).to_string(),
        });
    }
    for (id, expected_rack) in &expected {
        let Some(observed_rack) = observed.get(id) else {
            continue;
        };
        let actual = observed_rack_contract(observed_rack);
        if *expected_rack != actual {
            unmet.push(MaterializedUnmet::RackPhysicalMismatch {
                id: (*id).to_string(),
                expected: expected_rack.clone(),
                actual,
            });
        }
    }
}

/// RT-ARCH-034: locate the first key whose rows differ between the source and
/// the view. Rows are grouped per key in source order; a key held more than
/// once on a side is a duplicate identity. Called only after a cheap
/// whole-family comparison has already failed.
fn first_fact_conflict<K: Ord + ToString, V: Clone + PartialEq>(
    expected: impl IntoIterator<Item = (K, V)>,
    observed: impl IntoIterator<Item = (K, V)>,
) -> MaterializedFactConflict<V> {
    let mut groups = BTreeMap::<K, (Vec<V>, Vec<V>)>::new();
    for (key, value) in expected {
        groups.entry(key).or_default().0.push(value);
    }
    for (key, value) in observed {
        groups.entry(key).or_default().1.push(value);
    }
    groups
        .into_iter()
        .find(|(_, (expected, observed))| expected != observed)
        .map(|(key, (expected, observed))| {
            let first_expected = expected.first().cloned();
            let first_observed = observed
                .iter()
                .find(|value| Some(*value) != expected.first())
                .or(observed.first())
                .cloned();
            MaterializedFactConflict {
                key: key.to_string(),
                expected: first_expected,
                observed: first_observed,
                expected_rows: expected.len(),
                observed_rows: observed.len(),
            }
        })
        // The whole-family comparison failed, so a differing key exists; an
        // empty key is reported rather than dropping the obligation.
        .unwrap_or(MaterializedFactConflict {
            key: String::new(),
            expected: None,
            observed: None,
            expected_rows: 0,
            observed_rows: 0,
        })
}

/// Group identity-keyed canonical rows; producer order within a key is not a
/// fact, so each key's rows are sorted before comparison.
fn keyed_row_groups(
    expected: impl IntoIterator<Item = (String, String)>,
    observed: impl IntoIterator<Item = (String, String)>,
) -> BTreeMap<String, (Vec<String>, Vec<String>)> {
    let mut groups = BTreeMap::<String, (Vec<String>, Vec<String>)>::new();
    for (key, row) in expected {
        groups.entry(key).or_default().0.push(row);
    }
    for (key, row) in observed {
        groups.entry(key).or_default().1.push(row);
    }
    for (expected, observed) in groups.values_mut() {
        expected.sort_unstable();
        observed.sort_unstable();
    }
    groups
}

/// First conflicting key of an identity-keyed physical family, if any.
fn first_row_conflict(
    family: &'static str,
    expected: impl IntoIterator<Item = (String, String)>,
    observed: impl IntoIterator<Item = (String, String)>,
) -> Option<MaterializedRowConflict> {
    keyed_row_groups(expected, observed)
        .into_iter()
        .find(|(_, (expected, observed))| expected != observed)
        .map(|(key, (expected, observed))| MaterializedRowConflict {
            family,
            key,
            expected,
            observed,
        })
}

/// RT-ARCH-034: every internal-topology row is bound to the authored row with
/// the same identity; forwarding and cable-length intent additionally report
/// typed facts above. Producer order is not a fact.
fn validate_internal_topology_rows(
    fabric: &FabricDef,
    view: &MaterializedView,
    unmet: &mut Vec<MaterializedUnmet>,
) {
    use fabric_model::internal_topology::InternalTopologyView;
    const FAMILIES: [&str; 7] = [
        "internal_topology",
        "internal_topology.logical_links",
        "internal_topology.instances",
        "internal_topology.fabric_links",
        "internal_topology.required_nvlink_ports",
        "internal_topology.fabric",
        "internal_topology.hierarchy",
    ];
    fn keyed<T: serde::Serialize>(
        rows: &[T],
        key: impl Fn(&T) -> &String,
    ) -> Vec<(String, String)> {
        rows.iter()
            .map(|row| (key(row).clone(), canonical_row(row)))
            .collect()
    }
    fn rows(topology: Option<&InternalTopologyView>) -> [Vec<(String, String)>; 7] {
        let Some(t) = topology else {
            return Default::default();
        };
        [
            // Presence of the view itself, so a deleted or phantom topology
            // with no rows is still a conflict.
            vec![(String::new(), String::new())],
            t.logical_links
                .iter()
                .map(|row| (row.id.to_string(), canonical_row(&row)))
                .collect(),
            keyed(&t.instances, |r| &r.owner_path),
            keyed(&t.fabric_links, |r| &r.id),
            t.required_nvlink_ports
                .iter()
                .map(|port| (port.clone(), canonical_row(port)))
                .collect(),
            vec![(String::new(), canonical_row(&t.fabric))],
            keyed(&t.hierarchy, |r| &r.path),
        ]
    }
    let expected = rows(fabric.internal_topology.as_ref());
    let observed = rows(view.internal_topology.as_ref());
    for ((family, expected), observed) in FAMILIES.into_iter().zip(expected).zip(observed) {
        if let Some(conflict) = first_row_conflict(family, expected, observed) {
            unmet.push(MaterializedUnmet::InternalTopologyMismatch {
                conflict: Box::new(conflict),
            });
        }
    }
}

/// Locate the first differing member of the source provenance record.
fn first_source_origins_conflict(
    expected: Option<&fabric_model::source_origins::SourceOrigins>,
    observed: Option<&fabric_model::source_origins::SourceOrigins>,
) -> MaterializedFactConflict<String> {
    let conflict = |key: String, expected: Option<String>, observed: Option<String>| {
        MaterializedFactConflict {
            key,
            expected_rows: usize::from(expected.is_some()),
            observed_rows: usize::from(observed.is_some()),
            expected,
            observed,
        }
    };
    let (expected, observed) = match (expected, observed) {
        (Some(expected), Some(observed)) => (expected, observed),
        (expected, observed) => {
            return conflict(
                "source_origins".into(),
                expected.map(canonical_row),
                observed.map(canonical_row),
            )
        }
    };
    if expected.attribution != observed.attribution {
        return conflict(
            "attribution".into(),
            Some(canonical_row(&expected.attribution)),
            Some(canonical_row(&observed.attribution)),
        );
    }
    fn indexed<T: serde::Serialize + PartialEq>(
        family: &str,
        expected: &[T],
        observed: &[T],
    ) -> Option<(String, Option<String>, Option<String>)> {
        (0..expected.len().max(observed.len()))
            .find(|&index| expected.get(index) != observed.get(index))
            .map(|index| {
                (
                    format!("{family}[{index}]"),
                    expected.get(index).map(canonical_row),
                    observed.get(index).map(canonical_row),
                )
            })
    }
    fn keyed<T: serde::Serialize + PartialEq>(
        family: &str,
        expected: &BTreeMap<String, T>,
        observed: &BTreeMap<String, T>,
    ) -> Option<(String, Option<String>, Option<String>)> {
        expected
            .keys()
            .chain(observed.keys())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .find(|key| expected.get(*key) != observed.get(*key))
            .map(|key| {
                (
                    format!("{family}[{key}]"),
                    expected.get(key).map(canonical_row),
                    observed.get(key).map(canonical_row),
                )
            })
    }
    indexed("documents", &expected.documents, &observed.documents)
        .or_else(|| indexed("locations", &expected.locations, &observed.locations))
        .or_else(|| keyed("devices", &expected.devices, &observed.devices))
        .or_else(|| keyed("cables", &expected.cables, &observed.cables))
        .or_else(|| keyed("components", &expected.components, &observed.components))
        .map(|(key, expected, observed)| conflict(key, expected, observed))
        .unwrap_or_else(|| conflict(String::new(), None, None))
}

/// RT-ARCH-034: authored facility geometry, pathways and route policies are
/// identity projections; fixed routes and constraint results are recomputed
/// from the source with the materializer's own assessor. Every family is
/// compared by identity, so producer order is never a fact, and each
/// conflict reports both sides.
fn validate_physical_context(
    fabric: &FabricDef,
    view: &MaterializedView,
    unmet: &mut Vec<MaterializedUnmet>,
) {
    let facility_key = |_: &fabric_model::FacilitySpec| String::from("facility");
    let pathway_key =
        |row: &fabric_model::Pathway| row.id.clone().unwrap_or_else(|| row.name.clone());
    let policy_key = |row: &fabric_model::RoutePolicySpec| row.id.clone();
    let families = [
        first_row_conflict(
            "facility",
            fabric
                .facility
                .iter()
                .map(|row| (facility_key(row), canonical_row(row))),
            view.facility
                .iter()
                .map(|row| (facility_key(row), canonical_row(row))),
        ),
        first_row_conflict(
            "pathways",
            fabric
                .pathways
                .iter()
                .map(|row| (pathway_key(row), canonical_row(row))),
            view.pathways
                .iter()
                .map(|row| (pathway_key(row), canonical_row(row))),
        ),
        first_row_conflict(
            "route_policies",
            fabric
                .route_policies
                .iter()
                .map(|row| (policy_key(row), canonical_row(row))),
            view.route_policies
                .iter()
                .map(|row| (policy_key(row), canonical_row(row))),
        ),
    ];
    let mut located = false;
    for conflict in families.into_iter().flatten() {
        located = true;
        unmet.push(MaterializedUnmet::PhysicalContextMismatch {
            conflict: Box::new(conflict),
        });
    }
    // Typed equality also rejects values that canonical JSON cannot carry.
    if !located
        && (fabric.facility != view.facility
            || fabric.pathways != view.pathways
            || fabric.route_policies != view.route_policies)
    {
        unmet.push(MaterializedUnmet::PhysicalContextMismatch {
            conflict: Box::new(MaterializedRowConflict {
                family: "physical_context",
                key: String::new(),
                expected: Vec::new(),
                observed: Vec::new(),
            }),
        });
    }
    match fabric_model::fixed_routes::assess(fabric) {
        Ok((routes, results)) => {
            let route_row = |row: &fabric_model::materialized::MvCableRoute| {
                (row.cable_id.clone(), canonical_row(row))
            };
            for (cable_id, (expected, observed)) in keyed_row_groups(
                routes.iter().map(route_row),
                view.cable_routes.iter().map(route_row),
            ) {
                if expected != observed {
                    unmet.push(MaterializedUnmet::CableRouteMismatch {
                        conflict: Box::new(MaterializedRowConflict {
                            family: "cable_routes",
                            key: cable_id,
                            expected,
                            observed,
                        }),
                    });
                }
            }
            let result_row = |row: &fabric_model::materialized::MvConstraintResult| {
                (row.id.clone(), canonical_row(row))
            };
            if let Some(conflict) = first_row_conflict(
                "constraint_results",
                results.iter().map(result_row),
                view.constraint_results.iter().map(result_row),
            ) {
                unmet.push(MaterializedUnmet::PhysicalContextMismatch {
                    conflict: Box::new(conflict),
                });
            }
        }
        Err(error) => unmet.push(MaterializedUnmet::PhysicalAssessmentInvalid {
            reason: error.to_string(),
        }),
    }
}

/// Canonical JSON of one identity-projected row. Exact finite floats
/// serialize round-trip exactly, so equal strings mean equal facts.
fn canonical_row<T: serde::Serialize>(row: &T) -> String {
    serde_json::to_string(row).unwrap_or_else(|error| format!("<unserializable row: {error}>"))
}

/// Compare two row multisets of one family; producer order is not a fact.
fn compare_row_multisets(
    family: &'static str,
    expected: Vec<String>,
    actual: Vec<String>,
    unmet: &mut Vec<MaterializedUnmet>,
) {
    let mut counts = BTreeMap::<String, i64>::new();
    for row in expected {
        *counts.entry(row).or_default() += 1;
    }
    for row in actual {
        *counts.entry(row).or_default() -= 1;
    }
    for (row, count) in counts {
        for _ in 0..count.max(0) {
            unmet.push(MaterializedUnmet::MissingPhysicalRow {
                family,
                row: row.clone(),
            });
        }
        for _ in 0..(-count).max(0) {
            unmet.push(MaterializedUnmet::PhantomPhysicalRow {
                family,
                row: row.clone(),
            });
        }
    }
}

/// RT-ARCH-034: facility, pathways, power domains and route policies are
/// identity projections of the source. Each family must match as an exact
/// row multiset. Power-domain assessment outputs (`used_kw`, `utilization`,
/// `violations`) are derived results, not authored facts, and the source-only
/// `source` provenance field is not projected; neither is compared.
fn validate_identity_projected_families(
    fabric: &FabricDef,
    view: &MaterializedView,
    unmet: &mut Vec<MaterializedUnmet>,
) {
    compare_row_multisets(
        "facility",
        fabric.facility.iter().map(canonical_row).collect(),
        view.facility.iter().map(canonical_row).collect(),
        unmet,
    );
    compare_row_multisets(
        "pathways",
        fabric.pathways.iter().map(canonical_row).collect(),
        view.pathways.iter().map(canonical_row).collect(),
        unmet,
    );
    let authored_domain = |id: &str,
                           name: &Option<String>,
                           max_kw: f64,
                           selector: &Option<String>,
                           members: &[String]| {
        canonical_row(&serde_json::json!({
            "id": id,
            "name": name,
            "max_kw_bits": max_kw.to_bits(),
            "selector": selector,
            "members": members,
        }))
    };
    compare_row_multisets(
        "power_domains",
        fabric
            .power_domains
            .iter()
            .map(|d| authored_domain(&d.id, &d.name, d.max_kw, &d.selector, &d.members))
            .collect(),
        view.power_domains
            .iter()
            .map(|d| authored_domain(&d.id, &d.name, d.max_kw, &d.selector, &d.members))
            .collect(),
        unmet,
    );
    compare_row_multisets(
        "route_policies",
        fabric.route_policies.iter().map(canonical_row).collect(),
        view.route_policies.iter().map(canonical_row).collect(),
        unmet,
    );
    // Cable media/weight catalogs, weight overrides, multi-ended assemblies
    // and device geometry are identity projections of the source.
    compare_row_multisets(
        "cable_classes",
        fabric
            .cable_classes
            .iter()
            .map(|row| canonical_row(&row))
            .collect(),
        view.cable_classes
            .iter()
            .map(|row| canonical_row(&row))
            .collect(),
        unmet,
    );
    compare_row_multisets(
        "cable_overrides",
        fabric.cable_overrides.iter().map(canonical_row).collect(),
        view.cable_overrides.iter().map(canonical_row).collect(),
        unmet,
    );
    compare_row_multisets(
        "trunk_overrides",
        fabric.trunk_overrides.iter().map(canonical_row).collect(),
        view.trunk_overrides.iter().map(canonical_row).collect(),
        unmet,
    );
    compare_row_multisets(
        "cable_assemblies",
        fabric.cable_assemblies.iter().map(canonical_row).collect(),
        view.cable_assemblies.iter().map(canonical_row).collect(),
        unmet,
    );
    compare_row_multisets(
        "device_geometry",
        fabric
            .device_geometry
            .iter()
            .map(|row| canonical_row(&row))
            .collect(),
        view.device_geometry
            .iter()
            .map(|row| canonical_row(&row))
            .collect(),
        unmet,
    );
}

fn combine_bundle_weight_source(left: MvWeightSource, right: MvWeightSource) -> MvWeightSource {
    // Strongest provenance wins: explicit cable override, then trunk
    // override, then the cable-class default.
    match (left, right) {
        (MvWeightSource::CableOverride, _) | (_, MvWeightSource::CableOverride) => {
            MvWeightSource::CableOverride
        }
        (MvWeightSource::TrunkOverride, _) | (_, MvWeightSource::TrunkOverride) => {
            MvWeightSource::TrunkOverride
        }
        (MvWeightSource::CableClass, MvWeightSource::CableClass) => MvWeightSource::CableClass,
    }
}

/// Exact aggregate of member cable weights, folded in `members` order. An
/// empty bundle or any member without a complete weight triple has no
/// aggregate.
fn bundle_weight_aggregate(
    members: &[&str],
    cables: &FxHashMap<&str, &MvCable>,
) -> (Option<u64>, Option<u64>, Option<MvWeightSource>) {
    if members.is_empty() {
        return (None, None, None);
    }
    let mut weight = 0.0_f64;
    let mut total = 0.0_f64;
    let mut source = None;
    for member in members {
        let Some(cable) = cables.get(member) else {
            return (None, None, None);
        };
        let (Some(cable_weight), Some(cable_total), Some(cable_source)) = (
            cable.weight_kg_per_m,
            cable.total_weight_kg,
            cable.weight_source,
        ) else {
            return (None, None, None);
        };
        weight += cable_weight;
        total += cable_total;
        source = Some(match source {
            Some(existing) => combine_bundle_weight_source(existing, cable_source),
            None => cable_source,
        });
    }
    (Some(weight.to_bits()), Some(total.to_bits()), source)
}

/// RT-ARCH-034: exact standalone bundle bijection over the public bundle
/// collections of the source and observed contracts.
///
/// Weight aggregates are recomputed bit-exactly from the observed member cable
/// rows, whose own weights are checked against the source by the cable family.
fn validate_bundle_family(
    expected: &MaterializedContract,
    observed: &MaterializedContract,
    view: &MaterializedView,
    unmet: &mut Vec<MaterializedUnmet>,
) {
    unmet.extend(
        expected
            .duplicate_bundle_ids
            .iter()
            .cloned()
            .map(|id| MaterializedUnmet::DuplicateSourceBundle { id }),
    );
    unmet.extend(
        observed
            .duplicate_bundle_ids
            .iter()
            .cloned()
            .map(|id| MaterializedUnmet::DuplicateBundle { id }),
    );
    for id in expected
        .bundle_contracts
        .keys()
        .filter(|id| !observed.bundle_contracts.contains_key(*id))
    {
        unmet.push(MaterializedUnmet::MissingBundle { id: id.clone() });
    }
    for id in observed
        .bundle_contracts
        .keys()
        .filter(|id| !expected.bundle_contracts.contains_key(*id))
    {
        unmet.push(MaterializedUnmet::PhantomBundle { id: id.clone() });
    }
    let cables = view
        .cables
        .iter()
        .map(|cable| (cable.id.as_str(), cable))
        .collect::<FxHashMap<_, _>>();
    // The first observed row behind each identity carries its producer member
    // order; duplicates are already reported above.
    let mut observed_rows = BTreeMap::<&str, &MvBundle>::new();
    for bundle in &view.bundles {
        observed_rows.entry(bundle.id.as_str()).or_insert(bundle);
    }
    for (id, expected_row) in &expected.bundle_contracts {
        let (Some(observed_row), Some(observed_bundle)) = (
            observed.bundle_contracts.get(id),
            observed_rows.get(id.as_str()),
        ) else {
            continue;
        };
        // Producers fold weights in their own member order. When membership
        // is exact, recompute in the observed order so the comparison is
        // bit-exact; otherwise the membership mismatch is already decisive.
        let observed_order = observed_bundle
            .cables
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        let expected_order = expected_row
            .cables
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        let fold_order: &[&str] = if observed_row.cables == expected_row.cables {
            &observed_order
        } else {
            &expected_order
        };
        let (weight, total, source) = bundle_weight_aggregate(fold_order, &cables);
        let expected_contract = MaterializedBundleContract {
            bundle_type: expected_row.bundle_type,
            description: expected_row.description.clone(),
            location: expected_row.location.clone(),
            cables: expected_row.cables.clone(),
            weight_kg_per_m_bits: weight,
            total_weight_kg_bits: total,
            weight_source: source,
        };
        let actual = MaterializedBundleContract {
            bundle_type: observed_row.bundle_type,
            description: observed_row.description.clone(),
            location: observed_row.location.clone(),
            cables: observed_row.cables.clone(),
            weight_kg_per_m_bits: observed_bundle.weight_kg_per_m.map(f64::to_bits),
            total_weight_kg_bits: observed_bundle.total_weight_kg.map(f64::to_bits),
            weight_source: observed_bundle.weight_source,
        };
        if expected_contract != actual {
            unmet.push(MaterializedUnmet::BundlePhysicalMismatch {
                id: id.clone(),
                expected: expected_contract,
                actual,
            });
        }
    }
}

/// RT-ARCH-034: exact bill-of-materials bijection. Every row is compared on
/// category, component, the complete part contract and exact length bits.
fn validate_bom_family(
    expected: &MaterializedContract,
    expected_cable_rows: &BTreeMap<String, MaterializedBomRowContract>,
    observed: &MaterializedContract,
    unmet: &mut Vec<MaterializedUnmet>,
) {
    unmet.extend(
        expected
            .duplicate_bom_ids
            .iter()
            .chain(
                expected_cable_rows
                    .keys()
                    .filter(|id| expected.bom_contracts.contains_key(*id)),
            )
            .cloned()
            .map(|id| MaterializedUnmet::DuplicateSourceBomRow { id }),
    );
    unmet.extend(
        observed
            .duplicate_bom_ids
            .iter()
            .cloned()
            .map(|id| MaterializedUnmet::DuplicateBomRow { id }),
    );
    for (id, expected_row) in expected.bom_contracts.iter().chain(expected_cable_rows) {
        match observed.bom_contracts.get(id) {
            None => unmet.push(MaterializedUnmet::MissingBomRow { id: id.clone() }),
            Some(actual) if actual != expected_row => {
                unmet.push(MaterializedUnmet::BomRowMismatch {
                    id: id.clone(),
                    expected: Box::new(expected_row.clone()),
                    actual: Box::new(actual.clone()),
                })
            }
            Some(_) => {}
        }
    }
    for id in observed.bom_contracts.keys().filter(|id| {
        !expected.bom_contracts.contains_key(*id) && !expected_cable_rows.contains_key(*id)
    }) {
        unmet.push(MaterializedUnmet::PhantomBomRow { id: id.clone() });
    }
}

pub(crate) fn materialized_view_hash(
    view: &MaterializedView,
    policy: MaterializeDefaults,
) -> Result<TrustHash, crate::DigestError> {
    // Views carry exact transceiver `capacity_bps` (RT-ARCH-766).
    const DOMAIN: &[u8] = b"computwin.materialized-view-policy-binding.v1";

    fn push_bytes(target: &mut Vec<u8>, value: &[u8]) {
        let length = u64::try_from(value.len()).expect("slice length fits the u64 digest schema");
        target.extend_from_slice(&length.to_be_bytes());
        target.extend_from_slice(value);
    }

    let view_digest = crate::materialized_view_digest(view)?;
    // Exhaustive destructuring is intentional: a newly added producer policy
    // field must fail compilation until the receipt commitment owns it.
    let MaterializeDefaults {
        length_method,
        slack_pct,
        units,
        skip_strands,
        skip_bom,
        skip_connectors,
    } = policy;
    let mut commitment = Vec::with_capacity(DOMAIN.len() + view_digest.len() + units.len() + 32);
    push_bytes(&mut commitment, DOMAIN);
    push_bytes(&mut commitment, view_digest.as_bytes());
    commitment.push(match length_method {
        LengthMethod::Euclidean => 0,
        LengthMethod::Manhattan => 1,
    });
    commitment.extend_from_slice(&slack_pct.to_bits().to_be_bytes());
    push_bytes(&mut commitment, units.as_bytes());
    commitment.push(u8::from(skip_strands));
    commitment.push(u8::from(skip_bom));
    commitment.push(u8::from(skip_connectors));
    Ok(TrustHash::new(crate::digest::sha256_bytes(&commitment)))
}

fn compare_sets(
    expected: &BTreeSet<String>,
    observed: &BTreeSet<String>,
    missing: impl Fn(String) -> MaterializedUnmet,
    phantom: impl Fn(String) -> MaterializedUnmet,
    unmet: &mut Vec<MaterializedUnmet>,
) {
    for item in expected.difference(observed) {
        unmet.push(missing(item.clone()));
    }
    for item in observed.difference(expected) {
        unmet.push(phantom(item.clone()));
    }
}

fn duplicate_keys<I, S>(
    keys: I,
    mk_unmet: impl Fn(String) -> MaterializedUnmet,
    unmet: &mut Vec<MaterializedUnmet>,
) where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut counts = BTreeMap::<String, usize>::new();
    for key in keys {
        *counts.entry(key.as_ref().to_string()).or_default() += 1;
    }
    for (key, count) in counts {
        if count > 1 {
            unmet.push(mk_unmet(key));
        }
    }
}
