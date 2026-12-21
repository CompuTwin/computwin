//! Exact cut-sheet panel-face source contract (RT-ARCH-115).
//!
//! A cut-sheet row names a panel endpoint only as an opaque `(device, port)`
//! pair plus a `front_port`/`rear_port` role. That is observational evidence,
//! not a typed physical-face commitment. This contract, `computwin.cutsheet-panels/v1`,
//! supplies the missing authored facts for each panel:
//!
//! - its front and back capacities and connector profiles;
//! - its internal wiring;
//! - an explicit, injective binding from each referenced source port on each face to a model
//!   position.
//!
//! Exact import with this contract emits typed `ConnectorId::PanelFace`
//! connectors and a `PatchPanelDef` built from the authored declaration. Exact
//! import never parses or sorts the opaque source spelling into a position.
//! Only `computwin.cutsheet-panels/v1` is accepted; any other format is rejected.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::connector_id::{ConnectorId, PanelSide};
use crate::cutsheet::{CableRow, PortType};
use crate::schema::WiringPattern;
use crate::tier_error::{Result, TierError};
use crate::PatchPanelDef;

/// The cut-sheet panel contract format; any other token is rejected.
pub const CUTSHEET_PANEL_CONTRACT_FORMAT: &str = "computwin.cutsheet-panels/v1";

/// Authored panel facts that refine opaque cut-sheet panel endpoints.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CutSheetPanelContract {
    pub format: String,
    pub panels: Vec<CutSheetPanelDecl>,
}

/// One authored panel declaration, keyed by the exact cut-sheet device name.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CutSheetPanelDecl {
    /// Exact cut-sheet device name of the panel. It becomes the panel id.
    pub device: String,
    pub front: CutSheetPanelFace,
    pub back: CutSheetPanelFace,
    /// Authored internal front-to-back wiring.
    pub wiring: WiringPattern,
    /// Explicit source-port to front-position bindings.
    pub front_bindings: Vec<CutSheetPositionBinding>,
    /// Explicit source-port to back-position bindings.
    pub back_bindings: Vec<CutSheetPositionBinding>,
}

/// Declared capacity and connector profile of one panel face.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CutSheetPanelFace {
    pub positions: u32,
    pub connector: String,
}

/// One explicit binding from an opaque source port to a model position.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CutSheetPositionBinding {
    /// Exact cut-sheet port spelling, compared byte-for-byte.
    pub source_port: String,
    /// Zero-based model position on this face.
    pub position: u32,
}

/// Inspectable record of one source-to-model panel-face binding used by an
/// import.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CutSheetPanelBinding {
    pub panel: String,
    pub side: PanelSide,
    pub source_port: String,
    pub position: u32,
    /// Typed connector emitted for this binding.
    pub connector: ConnectorId,
}

impl CutSheetPanelContract {
    /// Read and validate a contract file.
    pub fn from_json_file(path: &std::path::Path) -> Result<Self> {
        let json = std::fs::read_to_string(path).map_err(|error| {
            TierError::CutSheet(format!(
                "cannot read cut-sheet panel contract {}: {error}",
                path.display()
            ))
        })?;
        Self::from_json(&json)
    }

    /// Parse a contract document, failing closed on unknown fields or format.
    pub fn from_json(json: &str) -> Result<Self> {
        let contract: Self = serde_json::from_str(json).map_err(|error| {
            TierError::CutSheet(format!("invalid cut-sheet panel contract: {error}"))
        })?;
        contract.validate()?;
        Ok(contract)
    }

    /// Validate the declarations independently of any cut-sheet rows.
    pub fn validate(&self) -> Result<()> {
        crate::format_id::admit_format(
            "cut-sheet panel contract",
            &self.format,
            CUTSHEET_PANEL_CONTRACT_FORMAT,
        )
        .map_err(TierError::CutSheet)?;
        let mut devices = BTreeSet::new();
        for panel in &self.panels {
            if panel.device.is_empty() {
                return Err(contract_error("panel device must be non-empty".into()));
            }
            if !devices.insert(panel.device.as_str()) {
                return Err(contract_error(format!(
                    "panel '{}' is declared more than once",
                    panel.device
                )));
            }
            for (side, face) in [("front", &panel.front), ("back", &panel.back)] {
                if face.positions == 0 {
                    return Err(contract_error(format!(
                        "panel '{}' {side} capacity must be positive",
                        panel.device
                    )));
                }
                // Profile existence is checked against the root-selected
                // connector catalog when the imported fabric is validated
                // (RT-ARCH-104); this contract only requires a named profile.
                if face.connector.is_empty() {
                    return Err(contract_error(format!(
                        "panel '{}' {side} connector must be named",
                        panel.device
                    )));
                }
            }
            panel
                .wiring
                .validate(panel.front.positions, panel.back.positions)
                .map_err(|error| {
                    contract_error(format!("panel '{}' wiring: {error}", panel.device))
                })?;
            for side in [PanelSide::Front, PanelSide::Back] {
                let (bindings, capacity) = panel.side(side);
                let mut sources = BTreeSet::new();
                let mut positions = BTreeSet::new();
                for binding in bindings {
                    if binding.position >= capacity {
                        return Err(contract_error(format!(
                            "panel '{}' {} binding '{}' position {} is outside {capacity} positions",
                            panel.device,
                            side_name(side),
                            binding.source_port,
                            binding.position
                        )));
                    }
                    if !sources.insert(binding.source_port.as_str()) {
                        return Err(contract_error(format!(
                            "panel '{}' {} source port '{}' is bound more than once",
                            panel.device,
                            side_name(side),
                            binding.source_port
                        )));
                    }
                    if !positions.insert(binding.position) {
                        return Err(contract_error(format!(
                            "panel '{}' {} position {} is bound to more than one source port",
                            panel.device,
                            side_name(side),
                            binding.position
                        )));
                    }
                }
            }
            let probe = ConnectorId::panel_face_at(&panel.device, 0, PanelSide::Front);
            if ConnectorId::parse(&probe.to_string()) != probe {
                return Err(contract_error(format!(
                    "panel device '{}' cannot carry a canonical typed panel-face identity",
                    panel.device
                )));
            }
        }
        Ok(())
    }

    fn panel(&self, device: &str) -> Option<&CutSheetPanelDecl> {
        self.panels.iter().find(|panel| panel.device == device)
    }
}

impl CutSheetPanelDecl {
    fn side(&self, side: PanelSide) -> (&[CutSheetPositionBinding], u32) {
        match side {
            PanelSide::Front => (&self.front_bindings, self.front.positions),
            PanelSide::Back => (&self.back_bindings, self.back.positions),
        }
    }

    fn face(&self, side: PanelSide) -> &CutSheetPanelFace {
        match side {
            PanelSide::Front => &self.front,
            PanelSide::Back => &self.back,
        }
    }

    fn position(&self, side: PanelSide, source_port: &str) -> Option<u32> {
        self.side(side)
            .0
            .iter()
            .find(|binding| binding.source_port == source_port)
            .map(|binding| binding.position)
    }
}

/// Contract bound to one cut-sheet: every panel endpoint resolves to exactly
/// one authored typed face.
pub(crate) struct BoundPanelContract<'c> {
    contract: &'c CutSheetPanelContract,
    bindings: Vec<CutSheetPanelBinding>,
}

impl<'c> BoundPanelContract<'c> {
    /// Check the contract against the classified panel devices and the rows.
    pub(crate) fn bind(
        contract: &'c CutSheetPanelContract,
        panel_devices: &BTreeSet<&str>,
        rows: &[CableRow],
    ) -> Result<Self> {
        contract.validate()?;
        for device in panel_devices {
            if contract.panel(device).is_none() {
                return Err(contract_error(format!(
                    "cut-sheet panel '{device}' has no authored panel declaration"
                )));
            }
        }
        for panel in &contract.panels {
            if !panel_devices.contains(panel.device.as_str()) {
                return Err(contract_error(format!(
                    "declared panel '{}' is not a cut-sheet patch-panel device",
                    panel.device
                )));
            }
        }
        let mut used: BTreeSet<(&str, bool, &str)> = BTreeSet::new();
        // Source ports referenced from both faces, joined by the tracer.
        let mut crossings: BTreeMap<(&str, &str), [Option<u32>; 2]> = BTreeMap::new();
        for row in rows {
            for end in [&row.a_end, &row.b_end] {
                let side = match end.port_type {
                    PortType::Interface => continue,
                    PortType::FrontPort => PanelSide::Front,
                    PortType::RearPort => PanelSide::Back,
                };
                let panel = contract.panel(&end.device).ok_or_else(|| {
                    contract_error(format!(
                        "row {} references panel '{}' with no authored panel declaration",
                        row.row_number, end.device
                    ))
                })?;
                let position = panel.position(side, &end.port).ok_or_else(|| {
                    contract_error(format!(
                        "row {} panel '{}' {} port '{}' has no authored position binding",
                        row.row_number,
                        end.device,
                        side_name(side),
                        end.port
                    ))
                })?;
                let face = panel.face(side);
                if row.connector_type != face.connector {
                    return Err(contract_error(format!(
                        "row {} connector_type '{}' contradicts panel '{}' {} connector '{}'",
                        row.row_number,
                        row.connector_type,
                        end.device,
                        side_name(side),
                        face.connector
                    )));
                }
                used.insert((
                    panel.device.as_str(),
                    side == PanelSide::Back,
                    end.port.as_str(),
                ));
                let slot = &mut crossings
                    .entry((panel.device.as_str(), end.port.as_str()))
                    .or_default()[usize::from(side == PanelSide::Back)];
                *slot = Some(position);
            }
        }
        for ((device, port), [front, back]) in &crossings {
            let (Some(front), Some(back)) = (front, back) else {
                continue;
            };
            let panel = contract.panel(device).expect("bound panel");
            let partners = panel
                .wiring
                .map_front_to_back(*front, panel.front.positions, panel.back.positions)
                .map_err(|error| contract_error(format!("panel '{device}' wiring: {error}")))?;
            if !partners.contains(back) {
                return Err(contract_error(format!(
                    "panel '{device}' source port '{port}' crosses front position {front} to back \
                     position {back}, but the authored wiring maps front {front} to {partners:?}"
                )));
            }
        }
        let mut bindings = Vec::new();
        for panel in &contract.panels {
            for side in [PanelSide::Front, PanelSide::Back] {
                for binding in panel.side(side).0 {
                    if !used.contains(&(
                        panel.device.as_str(),
                        side == PanelSide::Back,
                        binding.source_port.as_str(),
                    )) {
                        return Err(contract_error(format!(
                            "panel '{}' {} binding for source port '{}' is not referenced by any row",
                            panel.device,
                            side_name(side),
                            binding.source_port
                        )));
                    }
                    bindings.push(CutSheetPanelBinding {
                        panel: panel.device.clone(),
                        side,
                        source_port: binding.source_port.clone(),
                        position: binding.position,
                        connector: ConnectorId::panel_face_at(
                            &panel.device,
                            binding.position,
                            side,
                        ),
                    });
                }
            }
        }
        Ok(Self { contract, bindings })
    }

    /// Typed connector for one panel endpoint, if the endpoint is a panel face.
    pub(crate) fn connector(
        &self,
        device: &str,
        port: &str,
        port_type: PortType,
    ) -> Option<ConnectorId> {
        let side = match port_type {
            PortType::Interface => return None,
            PortType::FrontPort => PanelSide::Front,
            PortType::RearPort => PanelSide::Back,
        };
        self.bindings
            .iter()
            .find(|binding| {
                binding.panel == device && binding.side == side && binding.source_port == port
            })
            .map(|binding| binding.connector.clone())
    }

    /// Exact panel declaration for an imported panel device.
    pub(crate) fn panel_def(&self, device: &str, height_u: Option<u32>) -> Result<PatchPanelDef> {
        let panel = self.contract.panel(device).ok_or_else(|| {
            contract_error(format!(
                "cut-sheet panel '{device}' has no authored panel declaration"
            ))
        })?;
        Ok(PatchPanelDef {
            front_ports: None,
            back_ports: None,
            geometry: None,
            row_layout: None,
            id: panel.device.clone(),
            rack_id: String::new(),
            positions: panel.front.positions,
            connector_type: panel.front.connector.clone(),
            panel_type: String::new(),
            label: None,
            position_3d: None,
            height_u,
            tray: None,
            part: None,
            modules: Vec::new(),
            accessories: Vec::new(),
            template: None,
            wiring: Some(panel.wiring.clone()),
            front_connector: Some(panel.front.connector.clone()),
            back_connector: Some(panel.back.connector.clone()),
            back_positions: Some(panel.back.positions),
        })
    }

    pub(crate) fn into_bindings(self) -> Vec<CutSheetPanelBinding> {
        self.bindings
    }
}

fn side_name(side: PanelSide) -> &'static str {
    match side {
        PanelSide::Front => "front",
        PanelSide::Back => "back",
    }
}

fn contract_error(detail: String) -> TierError {
    TierError::CutSheet(format!("{CUTSHEET_PANEL_CONTRACT_FORMAT}: {detail}"))
}

#[cfg(test)]
mod json_contract_tests {
    use super::*;

    #[test]
    fn json_panel_contract_reads_v1_and_rejects_other_formats_yaml_and_unknown_fields() {
        assert_eq!(
            CUTSHEET_PANEL_CONTRACT_FORMAT,
            "computwin.cutsheet-panels/v1"
        );
        let current = CutSheetPanelContract::from_json(
            r#"{"format":"computwin.cutsheet-panels/v1","panels":[]}"#,
        )
        .expect("v1 contract");
        assert_eq!(current.format, CUTSHEET_PANEL_CONTRACT_FORMAT);
        for other in [
            "computwin.cutsheet-panels/v2",
            "computwin.cutsheet-panels/v0",
            "racktwin.cutsheet-panels/v1",
            "",
        ] {
            let error =
                CutSheetPanelContract::from_json(&format!(r#"{{"format":"{other}","panels":[]}}"#))
                    .expect_err("another format must be rejected");
            assert_eq!(
                error.to_string(),
                format!(
                    "cut-sheet error: unsupported cut-sheet panel contract format: found \
                     {other}, accepted computwin.cutsheet-panels/v1"
                )
            );
        }
        for input in [
            "format: computwin.cutsheet-panels/v1\npanels: []\n",
            r#"{"format":"computwin.cutsheet-panels/v1","panels":[],"future":true}"#,
        ] {
            assert!(CutSheetPanelContract::from_json(input).is_err(), "{input}");
        }
    }
}
