//! RT-ARCH-033: source-classed semantic obligations for `root.fabricdef`.
//!
//! A canonical digest is the receipt's byte identity, not a validator. Every
//! caller that mints a `FabricDef` root names the typed source class that
//! produced the value; the class selects a closed obligation set, and every
//! obligation must pass before the receipt exists. The receipt's validator
//! field records the obligation-set semantics version and the source class.
//!
//! The intrinsic obligations below check only facts the `FabricDef` itself
//! carries. They never infer missing semantics from names, paths, defaults or
//! downstream output shape.

use fabric_model::check_words::{
    connection_endpoints, device_geometry, explicit_port_banks, mated_connector_pairs,
    physical_row_topology_scope,
};
use fabric_model::FabricDef;

/// Version of the root obligation set recorded in every `root.fabricdef`
/// receipt link.
pub const FABRICDEF_ROOT_SEMANTICS_VERSION: &str =
    fabric_model::binary_cable_map::FABRICDEF_ROOT_SEMANTICS;

/// Version of the [`FabricDefRootObligation::PhysicalRowTopologyScope`]
/// obligation (RT-ARCH-099). A receipt names it only when its source class
/// discharged that obligation.
pub const FABRICDEF_ROW_SCOPE_SEMANTICS_VERSION: &str =
    "computwin.fabricdef-row-scope-semantics.v1";

/// Typed producer class of a `FabricDef` presented for a root witness.
///
/// The enum is closed: a source without a sound obligation set cannot be
/// named, so it cannot mint a root.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FabricDefRootSource {
    /// A FabricDef presented without a carried predecessor witness: native
    /// builds and graph re-validation use it. Relabelling those callers with
    /// a native class is tracked by RT-ARCH-759.
    StructureBuild,
    /// Workspace desired snapshot used for construction artifacts.
    WorkspaceSnapshot,
    /// Native HDL compilation output.
    NativeCompilation,
    /// Intentionally rootless generated value (programmatic generators and
    /// test fixtures). It carries no authored predecessor, so it must pass the
    /// complete intrinsic obligation set and nothing weaker.
    Generated,
    /// Explicitly non-authoritative subject of diagnostic review: a value
    /// whose semantic defects are the findings the diagnostic pipeline must
    /// report. Only lowering-representability obligations are discharged; the
    /// defect-class obligations stay with the diagnostic oracles. The receipt
    /// records `source=diagnostic-subject`, and no production source may name
    /// this class (`tests/root_semantic_obligations.rs` enforces that).
    DiagnosticSubject,
}

impl FabricDefRootSource {
    /// Stable class token recorded in the receipt.
    pub fn token(self) -> &'static str {
        match self {
            Self::StructureBuild => "structure-build",
            Self::WorkspaceSnapshot => "workspace-snapshot",
            Self::NativeCompilation => "native-compilation",
            Self::Generated => "generated",
            Self::DiagnosticSubject => "diagnostic-subject",
        }
    }

    /// Complete hard obligation set for this source class.
    ///
    /// Every authoritative class shares the intrinsic set: none of them
    /// supplies a predecessor witness that would discharge an intrinsic
    /// obligation on its behalf, so none may skip one. Only the
    /// non-authoritative [`Self::DiagnosticSubject`] class omits the
    /// defect-class obligations its diagnostics exist to report.
    pub fn obligations(self) -> &'static [FabricDefRootObligation] {
        use FabricDefRootObligation as O;
        const INTRINSIC: &[FabricDefRootObligation] = &[
            O::ReachabilityDomains,
            O::BinaryCablePositionMaps,
            O::NvlinkOwnership,
            O::SourceOrigins,
            O::UniqueIdentities,
            O::ExplicitPortBanks,
            O::ConnectionEndpoints,
            O::MatedConnectorPairs,
            O::DeviceGeometry,
            O::PhysicalRowTopologyScope,
            O::CableLengths,
        ];
        const DIAGNOSTIC_REPRESENTABILITY: &[FabricDefRootObligation] = &[
            O::ReachabilityDomains,
            O::BinaryCablePositionMaps,
            O::NvlinkOwnership,
            O::SourceOrigins,
            O::ExplicitPortBanks,
            O::ConnectionEndpoints,
        ];
        match self {
            Self::DiagnosticSubject => DIAGNOSTIC_REPRESENTABILITY,
            Self::StructureBuild
            | Self::WorkspaceSnapshot
            | Self::NativeCompilation
            | Self::Generated => INTRINSIC,
        }
    }

    /// Receipt validator text: tool version, semantics version, source class.
    pub(crate) fn receipt_validator(self, tool_version: &str) -> String {
        let semantics = FABRICDEF_ROOT_SEMANTICS_VERSION;
        if self
            .obligations()
            .contains(&FabricDefRootObligation::PhysicalRowTopologyScope)
        {
            format!(
                "{tool_version}; {semantics}; {FABRICDEF_ROW_SCOPE_SEMANTICS_VERSION}; source={}",
                self.token()
            )
        } else {
            format!("{tool_version}; {semantics}; source={}", self.token())
        }
    }
}

/// One hard semantic obligation of a `root.fabricdef` witness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FabricDefRootObligation {
    /// Exact binary map shape, active profile and exclusive cable ownership.
    BinaryCablePositionMaps,
    /// Required reachability domains are well formed.
    ReachabilityDomains,
    /// NVLink owner projection is exact.
    NvlinkOwnership,
    /// Native source origins, when carried, bind exactly to the fabric.
    SourceOrigins,
    /// Device, port and connector semantic identities are unique.
    UniqueIdentities,
    /// Every endpoint bank is complete, explicit and has exactly one owner.
    ExplicitPortBanks,
    /// Every connection names two distinct declared ports.
    ConnectionEndpoints,
    /// Mate keys pair exactly two connectors with one exact shared medium.
    MatedConnectorPairs,
    /// Authored device geometry is internally valid.
    DeviceGeometry,
    /// Physical Row placement and logical topology-scope ownership are exact,
    /// independent typed facts: the scope relation is closed in both
    /// directions and every rack's `row` is its unique typed physical Row
    /// ancestor (RT-ARCH-099).
    PhysicalRowTopologyScope,
    /// Every connection has exactly one of a positive length or an authored
    /// unknown-length reason, and the FabricDef format is the one its lengths
    /// require (RT-ARCH-794).
    CableLengths,
}

impl FabricDefRootObligation {
    pub fn token(self) -> &'static str {
        match self {
            Self::ReachabilityDomains => "reachability-domains",
            Self::BinaryCablePositionMaps => "binary-cable-position-maps",
            Self::NvlinkOwnership => "nvlink-ownership",
            Self::SourceOrigins => "source-origins",
            Self::UniqueIdentities => "unique-identities",
            Self::ExplicitPortBanks => "explicit-port-banks",
            Self::ConnectionEndpoints => "connection-endpoints",
            Self::MatedConnectorPairs => "mated-connector-pairs",
            Self::DeviceGeometry => "device-geometry",
            Self::PhysicalRowTopologyScope => "physical-row-topology-scope",
            Self::CableLengths => "cable-lengths",
        }
    }
}

/// Discharge one obligation against `fabric`.
pub(crate) fn check(obligation: FabricDefRootObligation, fabric: &FabricDef) -> Result<(), String> {
    use FabricDefRootObligation as O;
    match obligation {
        O::ReachabilityDomains => fabric.validate_required_reachability_domains(),
        O::BinaryCablePositionMaps => {
            fabric_model::binary_cable_map::validate_binary_cable_position_maps(fabric).map(|_| ())
        }
        O::NvlinkOwnership => fabric.nvlink_projection().map(|_| ()),
        O::SourceOrigins => match &fabric.source_origins {
            Some(origins) => origins.validate_fabric(fabric),
            None => Ok(()),
        },
        O::UniqueIdentities => fabric_model::codec::validate_runtime_fabric_identities(
            fabric,
            fabric_model::codec::DocumentContext::new("root FabricDef", "1"),
        )
        .map_err(|error| error.to_string()),
        O::ExplicitPortBanks => explicit_port_banks(fabric).map(|_| ()),
        O::ConnectionEndpoints => connection_endpoints(fabric),
        O::MatedConnectorPairs => mated_connector_pairs(fabric),
        O::DeviceGeometry => device_geometry(fabric),
        O::PhysicalRowTopologyScope => physical_row_topology_scope(fabric),
        O::CableLengths => fabric.validate_cable_lengths(),
    }
}

/// RT-ARCH-799: a connection ends on a device port or on a terminal the model lists as a fabric
/// terminal, and on nothing else.
#[cfg(test)]
mod connection_end_tests {
    use super::connection_endpoints;
    use fabric_model::internal_topology::{
        ComponentKind, InternalTopologyInstance, InternalTopologyView, TopologyComponent,
        TopologyEndpoint, TopologyTemplate,
    };
    use fabric_model::{CableMedium, ComputeDef, ConnectionDef, FabricDef, PortDef};
    use std::collections::BTreeMap;

    fn model(to: &str) -> FabricDef {
        let mut fabric = FabricDef::new("t");
        fabric.computes.push(ComputeDef {
            name: "host".into(),
            path: "host".into(),
            num_nics: 1,
            ports: vec![PortDef {
                index: 0,
                path: "host/nic".into(),
                direction: Default::default(),
            }],
            ..Default::default()
        });
        let ups = TopologyComponent {
            forwarding: None,
            id: "ups".into(),
            kind: ComponentKind::Component,
            ports: vec!["out".into()],
            pcie: None,
            parent_component: None,
            capacity_bytes: None,
            core_count: None,
            configured_cuda_ordinal: None,
            placement: None,
            no_connect: Vec::new(),
            length_nm: None,
            length_unknown: None,
            specification_id: None,
            port_modes: BTreeMap::new(),
        };
        fabric.internal_topology = Some(InternalTopologyView {
            instances: vec![InternalTopologyInstance {
                owner_path: "site".into(),
                template: "t".into(),
                topology: TopologyTemplate {
                    components: vec![ups],
                    resources: Vec::new(),
                    links: Vec::new(),
                    configured_numa: None,
                }
                .into(),
                bindings: Vec::new(),
                fabric_terminals: vec![TopologyEndpoint {
                    component: "ups".into(),
                    port: Some("out".into()),
                }],
            }],
            ..Default::default()
        });
        fabric.connections.push(ConnectionDef {
            src_path: "host/nic".into(),
            dst_path: to.into(),
            positions: 1,
            length_nm: Some(fabric_model::Length::from_cm(1).unwrap()),
            length_unknown: None,
            cable_name: None,
            segment_cable_ids: Vec::new(),
            bundle_name: None,
            medium: CableMedium::Copper,
            mate_key: None,
            polarity: None,
        });
        fabric
    }

    #[test]
    fn a_connection_may_end_on_a_listed_fabric_terminal() {
        connection_endpoints(&model("site/ups/out")).unwrap();
    }

    #[test]
    fn a_connection_may_not_end_on_a_terminal_the_model_does_not_list() {
        let error = connection_endpoints(&model("site/ups/in")).unwrap_err();
        assert!(
            error.contains("references undeclared port 'site/ups/in'"),
            "{error}"
        );
    }
}
