//! The devices and ports a design declares, read without building an
//! observation.
//!
//! The NetBox identity map (`computwin.netbox-map/v1`) and the map proposal
//! both resolve against this catalog. Device class and tier come only from the
//! desired model, never from a name or a NetBox role. The catalog does not go
//! through [`crate::fabric_to_observed`], which also validates connections and
//! connector facts and so rejects designs the map does not care about.

use std::collections::BTreeMap;

use anyhow::{bail, Result};
use fabric_model::schema::NodeKind;
use fabric_model::{FabricDef, SwitchDef};

use crate::ObservedDeviceType;

/// The class of a switch-like device: the design's typed auxiliary switch
/// kind decides, and every other switch is a fabric `Switch`. The tier string
/// is a label and never sets the class. Shared by the catalog and
/// [`crate::fabric_to_observed`].
pub(crate) fn switch_device_type(fabric: &FabricDef, sw: &SwitchDef) -> ObservedDeviceType {
    match fabric.auxiliary_switch_kinds.get(&sw.path) {
        Some(NodeKind::NvSwitch) => ObservedDeviceType::NvSwitch,
        Some(NodeKind::Gpu) => ObservedDeviceType::Gpu,
        _ => ObservedDeviceType::Switch,
    }
}

/// One device of the design with the ports it owns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesiredDevice {
    pub path: String,
    pub device_type: ObservedDeviceType,
    pub tier: Option<String>,
    /// Exact port paths the design declares on this device, in design order.
    pub ports: Vec<String>,
}

/// What the NetBox identity map and its proposal ask of a design: lookups by path, and the design
/// devices worth ranking against a NetBox device name. A flat catalog lists them all; the catalog
/// of a term model finds them down the cell chain and never lists the placements of a term
/// (RT-ARCH-1036).
pub trait DesignCatalog {
    /// The device at `path`, with the ports it owns.
    fn device(&self, path: &str) -> Option<DesiredDevice>;
    /// The design device that owns `port_path`.
    fn port_owner(&self, port_path: &str) -> Option<String>;
    /// The design devices to rank against the NetBox device `name`, by path.
    fn candidates(&self, name: &str) -> Vec<String>;
}

impl DesignCatalog for DesiredCatalog {
    fn device(&self, path: &str) -> Option<DesiredDevice> {
        self.devices.get(path).cloned()
    }
    fn port_owner(&self, port_path: &str) -> Option<String> {
        self.port_owners.get(port_path).cloned()
    }
    fn candidates(&self, _name: &str) -> Vec<String> {
        self.devices.keys().cloned().collect()
    }
}

/// Every device and port path of a design.
#[derive(Debug, Clone, Default)]
pub struct DesiredCatalog {
    devices: BTreeMap<String, DesiredDevice>,
    port_owners: BTreeMap<String, String>,
}

impl DesiredCatalog {
    /// Read the devices and ports of `fabric`. An empty or duplicated device
    /// or port path is an error: the catalog is an identity table.
    pub fn from_fabric(fabric: &FabricDef) -> Result<Self> {
        let mut catalog = Self::default();
        for sw in fabric
            .switches
            .iter()
            .chain(fabric.groups.iter().flat_map(|group| &group.switches))
        {
            catalog.add(
                &sw.path,
                switch_device_type(fabric, sw),
                Some(sw.tier.clone()),
                sw.ports.iter().map(|port| port.path.as_str()),
            )?;
        }
        for comp in fabric
            .computes
            .iter()
            .chain(fabric.groups.iter().flat_map(|group| &group.computes))
        {
            catalog.add(
                &comp.path,
                ObservedDeviceType::Compute,
                Some("compute".to_string()),
                comp.ports
                    .iter()
                    .chain(&comp.nvlink_ports)
                    .map(|port| port.path.as_str()),
            )?;
        }
        for panel in &fabric.panels {
            catalog.add(
                &panel.id,
                ObservedDeviceType::PatchPanel,
                None,
                panel
                    .front_ports
                    .iter()
                    .flatten()
                    .chain(panel.back_ports.iter().flatten())
                    .map(String::as_str),
            )?;
        }
        Ok(catalog)
    }

    fn add<'a>(
        &mut self,
        path: &str,
        device_type: ObservedDeviceType,
        tier: Option<String>,
        ports: impl Iterator<Item = &'a str>,
    ) -> Result<()> {
        if path.is_empty() {
            bail!("device identity must not be empty");
        }
        if self.devices.contains_key(path) {
            bail!("duplicate exact device identity '{path}'");
        }
        let mut owned = Vec::new();
        for port in ports {
            if port.is_empty() {
                bail!("device '{path}' has an empty port identity");
            }
            if let Some(previous) = self.port_owners.insert(port.to_string(), path.to_string()) {
                bail!("port identity '{port}' is owned by both '{previous}' and '{path}'");
            }
            owned.push(port.to_string());
        }
        self.devices.insert(
            path.to_string(),
            DesiredDevice {
                path: path.to_string(),
                device_type,
                tier,
                ports: owned,
            },
        );
        Ok(())
    }

    /// Devices in path order.
    pub fn devices(&self) -> impl Iterator<Item = &DesiredDevice> {
        self.devices.values()
    }

    pub fn device(&self, path: &str) -> Option<&DesiredDevice> {
        self.devices.get(path)
    }

    /// The design device that owns `port_path`.
    pub fn port_owner(&self, port_path: &str) -> Option<&str> {
        self.port_owners.get(port_path).map(String::as_str)
    }
}
