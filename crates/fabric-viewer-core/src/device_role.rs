//! Typed viewer device roles (RT-ARCH-059).
//!
//! Native reconstruction, packed/viewer-core projection, and the portable Wasm
//! detail pipeline all partition materialized devices with this one exhaustive
//! match on the exact persisted `MvDevice.node_kind`. `device_type` and `tier`
//! strings are display metadata only and never decide a role.

use fabric_model::schema::NodeKind;
use fabric_model::MvDevice;

/// The role a materialized device plays in viewer projections.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ViewerDeviceRole {
    /// A network switch: switch detail, logical topology node.
    Switch,
    /// A compute host: compute detail, logical topology node.
    Compute,
    /// A GPU inside a scale-up domain: internal, excluded from switch/compute
    /// detail and from the logical (scale-out) topology.
    Gpu,
    /// An NVSwitch inside a scale-up domain: internal, as for `Gpu`.
    NvSwitch,
}

impl ViewerDeviceRole {
    /// GPU and NVSwitch devices are internal to a scale-up domain.
    pub fn is_internal(self) -> bool {
        matches!(self, Self::Gpu | Self::NvSwitch)
    }

    /// Whether the device is reconstructed as a `SwitchDef` (switches and the
    /// typed auxiliary GPU/NVSwitch devices) rather than a `ComputeDef`.
    pub fn is_switch_shaped(self) -> bool {
        !matches!(self, Self::Compute)
    }
}

/// A materialized device carries a structural kind that is not a device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImpossibleDeviceKind {
    pub path: String,
    pub node_kind: NodeKind,
}

impl std::fmt::Display for ImpossibleDeviceKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "materialized device '{}' has impossible viewer device node_kind {:?}; \
             only switch, compute, gpu, and nv_switch are device roles",
            self.path, self.node_kind
        )
    }
}

impl std::error::Error for ImpossibleDeviceKind {}

/// Classify a device solely by its exact typed `node_kind`.
pub fn viewer_device_role(device: &MvDevice) -> Result<ViewerDeviceRole, ImpossibleDeviceKind> {
    match device.node_kind {
        NodeKind::Switch => Ok(ViewerDeviceRole::Switch),
        NodeKind::Compute => Ok(ViewerDeviceRole::Compute),
        NodeKind::Gpu => Ok(ViewerDeviceRole::Gpu),
        NodeKind::NvSwitch => Ok(ViewerDeviceRole::NvSwitch),
        NodeKind::Region
        | NodeKind::Campus
        | NodeKind::Datacenter
        | NodeKind::Floor
        | NodeKind::Hall
        | NodeKind::Plane
        | NodeKind::Row
        | NodeKind::TopologyScope
        | NodeKind::Rack
        | NodeKind::Tray
        | NodeKind::PatchPanel
        | NodeKind::PanelFrame
        | NodeKind::Nic
        | NodeKind::Transceiver
        | NodeKind::Connector
        | NodeKind::RackEquipment => Err(ImpossibleDeviceKind {
            path: device.path.clone(),
            node_kind: device.node_kind.clone(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(node_kind: NodeKind, device_type: &str, tier: Option<&str>) -> MvDevice {
        MvDevice {
            hardware_facts: None,
            path: "opaque".into(),
            name: "opaque".into(),
            device_type: device_type.into(),
            node_kind,
            tier: tier.map(str::to_string),
            rack_id: None,
            num_ports: 0,
            ports: Vec::new(),
            nvlink_ports: Vec::new(),
            position: None,
            height_u: None,
            part: None,
        }
    }

    #[test]
    fn roles_ignore_display_strings() {
        for (kind, expected) in [
            (NodeKind::Switch, ViewerDeviceRole::Switch),
            (NodeKind::Compute, ViewerDeviceRole::Compute),
            (NodeKind::Gpu, ViewerDeviceRole::Gpu),
            (NodeKind::NvSwitch, ViewerDeviceRole::NvSwitch),
        ] {
            for (device_type, tier) in [
                ("switch", Some("gpu")),
                ("compute", None),
                ("opaque", Some("nvswitch")),
                ("switch", Some("leaf")),
            ] {
                assert_eq!(
                    viewer_device_role(&device(kind.clone(), device_type, tier)),
                    Ok(expected)
                );
            }
        }
    }

    /// RT-ARCH-059 parity: the shared role helper (used by native logical
    /// membership and Wasm detail) and packed internal-port filtering agree on
    /// which devices are internal, independent of display labels.
    #[test]
    fn internal_membership_matches_packed_internal_bind_ports() {
        let kinds = [
            NodeKind::Switch,
            NodeKind::Compute,
            NodeKind::Gpu,
            NodeKind::NvSwitch,
        ];
        let mut view: fabric_model::MaterializedView = serde_json::from_str(
            r#"{"units":"m","racks":[],"panels":[],"devices":[],"connectors":[],"cables":[],"strands":[],"bundles":[],"bom":[]}"#,
        )
        .expect("empty materialized view");
        for (index, kind) in kinds.iter().enumerate() {
            for (variant, (device_type, tier)) in
                [("gpu", Some("nvswitch")), ("switch", Some("leaf"))]
                    .into_iter()
                    .enumerate()
            {
                let mut entry = device(kind.clone(), device_type, tier);
                entry.path = format!("d{index}-{variant}");
                entry.ports = vec![fabric_model::PortDef {
                    index: 0,
                    path: format!("d{index}-{variant}-port"),
                    direction: fabric_model::PortDirection::Fabric,
                }];
                view.devices.push(entry);
            }
        }
        let internal_ports = crate::packed::internal_bind_ports(&view);
        for entry in &view.devices {
            let role = viewer_device_role(entry).expect("device role");
            assert_eq!(
                role.is_internal(),
                internal_ports.contains(entry.ports[0].path.as_str()),
                "{:?} labelled {:?}/{:?}",
                entry.node_kind,
                entry.device_type,
                entry.tier
            );
        }
        assert_eq!(internal_ports.len(), 4, "Gpu and NvSwitch, both labels");
    }

    #[test]
    fn non_device_kinds_are_rejected() {
        let error = viewer_device_role(&device(NodeKind::Rack, "switch", Some("leaf")))
            .expect_err("rack is not a device role");
        assert!(error
            .to_string()
            .contains("impossible viewer device node_kind"));
    }
}
