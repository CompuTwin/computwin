//! Canonical formal invariant descriptors and violation records shared across
//! structural and flat design report producers.

use crate::{CheckDescriptor, PipelineStage};

/// Canonical identities for formal invariant checks.
pub mod check {
    use super::{CheckDescriptor, PipelineStage};

    pub const M5_DIFF_PARTITION: CheckDescriptor =
        CheckDescriptor::new("M5:DiffPartition", PipelineStage::Structure);
    pub const M6_LENS_CONSISTENCY: CheckDescriptor =
        CheckDescriptor::new("M6:LensConsistency", PipelineStage::Structure);

    pub const E1_PORT_ALLOCATION_UNIQUE: CheckDescriptor =
        CheckDescriptor::new("E1:PortAllocationUnique", PipelineStage::Structure);
    pub const E2_NIC_COVERAGE: CheckDescriptor =
        CheckDescriptor::new("E2:NicCoverage", PipelineStage::Structure);
    pub const E3_CONNECTOR_ID_UNIQUE: CheckDescriptor =
        CheckDescriptor::new("E3:ConnectorIdUnique", PipelineStage::Structure);
    pub const E4_PANEL_PORT_CONSERVATION: CheckDescriptor =
        CheckDescriptor::new("E4:PanelPortConservation", PipelineStage::Structure);
    pub const E6_MEDIUM_PRESERVATION: CheckDescriptor =
        CheckDescriptor::new("E6:MediumPreservation", PipelineStage::Structure);
    pub const E7_NON_EMPTY_OUTPUT: CheckDescriptor =
        CheckDescriptor::new("E7:NonEmptyOutput", PipelineStage::Structure);
    pub const E8_CABLE_LENGTH_POSITIVE: CheckDescriptor =
        CheckDescriptor::new("E8:CableLengthPositive", PipelineStage::Structure);

    pub const MK0_NO_SENTINEL_CABLES: CheckDescriptor =
        CheckDescriptor::new("MK0:NoSentinelCables", PipelineStage::Structure);
    pub const MK1_MATE_KEY_PAIRING: CheckDescriptor =
        CheckDescriptor::new("MK1:MateKeyPairing", PipelineStage::Structure);
    pub const MK2_CONNECTOR_CAPACITY: CheckDescriptor =
        CheckDescriptor::new("MK2:ConnectorCapacity", PipelineStage::Structure);
    pub const MK3_CONNECTOR_CAPACITY_MATCH: CheckDescriptor =
        CheckDescriptor::new("MK3:ConnectorCapacityMatch", PipelineStage::Structure);
    pub const MK4_CONNECTOR_MEDIUM_MATCH: CheckDescriptor =
        CheckDescriptor::new("MK4:ConnectorMediumMatch", PipelineStage::Structure);
    pub const MK5_CABLE_COUNT: CheckDescriptor =
        CheckDescriptor::new("MK5:CableCount", PipelineStage::Structure);
    pub const MK6_CONNECTION_STRANDS_MATCH: CheckDescriptor =
        CheckDescriptor::new("MK6:ConnectionStrandsMatch", PipelineStage::Structure);

    pub const R1_THROUGH_PANEL_LENGTH: CheckDescriptor =
        CheckDescriptor::new("R1:ThroughPanelLength", PipelineStage::Structure);
    pub const R2_DIRECT_LENGTH: CheckDescriptor =
        CheckDescriptor::new("R2:DirectLength", PipelineStage::Structure);
    pub const R3_PANEL_CAPACITY: CheckDescriptor =
        CheckDescriptor::new("R3:PanelCapacity", PipelineStage::Structure);
    pub const R4_PANEL_BALANCE: CheckDescriptor =
        CheckDescriptor::new("R4:PanelBalance", PipelineStage::Structure);
    pub const R5_ROUTE_COMPLETENESS: CheckDescriptor =
        CheckDescriptor::new("R5:RouteCompleteness", PipelineStage::Structure);

    pub const C1_VERTEX_COUNT: CheckDescriptor =
        CheckDescriptor::new("C1:VertexCount", PipelineStage::Graph);
    pub const C2_EDGE_COUNT: CheckDescriptor =
        CheckDescriptor::new("C2:EdgeCount", PipelineStage::Graph);
    pub const C7_NIC_COVERAGE_GRAPH: CheckDescriptor =
        CheckDescriptor::new("C7:NicCoverageGraph", PipelineStage::Graph);
}

/// Every formal invariant identity exposed by this module, including
/// opt-in reconciliation/composition checks that the CLI does not execute.
pub const ALL_INVARIANT_CHECK_DESCRIPTORS: &[CheckDescriptor] = &[
    check::M5_DIFF_PARTITION,
    check::M6_LENS_CONSISTENCY,
    check::E1_PORT_ALLOCATION_UNIQUE,
    check::E2_NIC_COVERAGE,
    check::E3_CONNECTOR_ID_UNIQUE,
    check::E4_PANEL_PORT_CONSERVATION,
    check::E6_MEDIUM_PRESERVATION,
    check::E7_NON_EMPTY_OUTPUT,
    check::E8_CABLE_LENGTH_POSITIVE,
    check::MK0_NO_SENTINEL_CABLES,
    check::MK1_MATE_KEY_PAIRING,
    check::MK2_CONNECTOR_CAPACITY,
    check::MK3_CONNECTOR_CAPACITY_MATCH,
    check::MK4_CONNECTOR_MEDIUM_MATCH,
    check::MK5_CABLE_COUNT,
    check::MK6_CONNECTION_STRANDS_MATCH,
    check::R1_THROUGH_PANEL_LENGTH,
    check::R2_DIRECT_LENGTH,
    check::R3_PANEL_CAPACITY,
    check::R4_PANEL_BALANCE,
    check::R5_ROUTE_COMPLETENESS,
    check::C1_VERTEX_COUNT,
    check::C2_EDGE_COUNT,
    check::C7_NIC_COVERAGE_GRAPH,
];

/// Details about which invariant failed and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvariantViolation {
    pub invariant: &'static str,
    pub message: String,
}

impl InvariantViolation {
    /// Canonical descriptor that produced this violation.
    pub fn descriptor(&self) -> CheckDescriptor {
        ALL_INVARIANT_CHECK_DESCRIPTORS
            .iter()
            .copied()
            .find(|descriptor| descriptor.name() == self.invariant)
            .expect("formal invariant violations use an owner-registered descriptor")
    }
}

impl std::fmt::Display for InvariantViolation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}", self.invariant, self.message)
    }
}

impl std::error::Error for InvariantViolation {}
