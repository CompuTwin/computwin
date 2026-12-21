//! Exact entity records and identity helpers over native models.

use crate::{
    contract_semantics::canonical,
    generated::{RtCommonPanelPortBank, RtEntityRef, RtEntityRefBank, RtEntityRefScope},
};
use fabric_model::{
    internal_topology::{InternalTopologyInstance, ServiceResource, TopologyComponent},
    materialized::{MvCable, MvPatchPanel},
    MvDevice, PortDef,
};

/// Borrowed canonical facts. Optional native properties stay optional; this
/// layer neither infers capacity nor creates contract evidence/source spans.
#[derive(Debug)]
pub enum EntityRecord<'a> {
    /// An exact native materialized device.
    Device(&'a MvDevice),
    /// An exact passive panel, distinct from an active device.
    Panel(&'a MvPatchPanel),
    /// Passive cooling/power inventory, with no network terminals.
    RackEquipment(&'a fabric_model::RackEquipmentDef),
    /// A rack, identified by its rack ID.
    Rack(&'a fabric_model::materialized::MvRack),
    /// Actual declared front/back membership; the terminal spelling is opaque.
    PanelPort {
        /// Owning retained panel record.
        panel: &'a MvPatchPanel,
        /// Actual face from the panel's ordered terminal lists.
        bank: RtCommonPanelPortBank,
        /// Exact declared terminal identity.
        path: &'a str,
    },
    /// Port membership includes its actual owner and explicitly selected bank.
    FabricPort {
        /// Owning device, independent of the port's display spelling.
        device: &'a MvDevice,
        /// Native membership bank.
        bank: RtEntityRefBank,
        /// Exact declared port record.
        port: &'a PortDef,
    },
    /// Component scoped by its native topology instance.
    InternalComponent {
        /// Exact authored/resolved owner instance.
        instance: &'a InternalTopologyInstance,
        /// Native component facts.
        component: &'a TopologyComponent,
    },
    /// Explicitly declared internal port; no component pass-through is inferred.
    InternalPort {
        /// Exact owner instance.
        instance: &'a InternalTopologyInstance,
        /// Exact component within that instance.
        component: &'a TopologyComponent,
        /// The declared local port identity.
        port: &'a str,
    },
    /// Physical cable, without inferred logical forwarding.
    Cable(&'a MvCable),
    /// Jointly routed multi-terminal assembly (a breakout or trunk), addressed
    /// as a cable by its id, the public segment of every leg.
    CableAssembly(&'a fabric_model::cable_assembly::CableAssemblyDef),
    /// Native service resource and its explicit scope.
    ServiceResource {
        /// Some for an internal owner; None for fabric scope.
        instance: Option<&'a InternalTopologyInstance>,
        /// Native capacity remains Some/None exactly as modeled.
        resource: &'a ServiceResource,
    },
    /// A declared reachability domain: its name and the terminals it names.
    ReachabilityDomain {
        /// The declared domain name.
        name: &'a str,
        /// The member terminal paths, as declared.
        members: &'a [String],
    },
}

/// Canonical v1 key for a typed, closed input identity; no display-label parsing.
pub fn entity_key(reference: &RtEntityRef) -> String {
    canonical(&serde_json::to_value(reference).expect("typed identity is serializable"))
}

/// Exact owner used by the v1 entity-list filter. Devices and panels select their
/// own paths; their ports use the declared owner, and internal entities their scope.
/// Cables and fabric-scoped resources have no owner path. Neither hierarchy nor
/// dotted labels expand this identity into a subtree.
pub fn entity_owner_path(reference: &RtEntityRef) -> Option<&str> {
    match reference {
        RtEntityRef::Device { path }
        | RtEntityRef::Panel { path }
        | RtEntityRef::RackEquipment { path }
        | RtEntityRef::Rack { path } => Some(path.as_ref()),
        RtEntityRef::PanelPort { panel_path, .. } => Some(panel_path.as_ref()),
        RtEntityRef::FabricPort { device_path, .. } => Some(device_path.as_ref()),
        RtEntityRef::InternalComponent { owner_path, .. }
        | RtEntityRef::InternalPort { owner_path, .. } => Some(owner_path.as_ref()),
        RtEntityRef::ServiceResource {
            scope: RtEntityRefScope::Internal(owner_path),
            ..
        } => Some(owner_path.as_ref()),
        RtEntityRef::Cable { .. }
        | RtEntityRef::ReachabilityDomain { .. }
        | RtEntityRef::ServiceResource {
            scope: RtEntityRefScope::Fabric,
            ..
        } => None,
    }
}

/// The label an entity summary carries: the last identifying field of its
/// identity (the path, id, component or port a command takes). Pure, so a list
/// page needs no native record for it.
pub fn entity_label(reference: &RtEntityRef) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow::{Borrowed, Owned};
    match reference {
        RtEntityRef::Device { path }
        | RtEntityRef::Panel { path }
        | RtEntityRef::RackEquipment { path }
        | RtEntityRef::Rack { path } => Borrowed(path.as_ref()),
        RtEntityRef::PanelPort { path, .. } | RtEntityRef::FabricPort { path, .. } => {
            Borrowed(path.as_ref())
        }
        // A component's id is relative to its owner; the path every command takes
        // is the owner's path and the id (RT-ARCH-808).
        RtEntityRef::InternalComponent {
            owner_path,
            component_id,
        } => Owned(format!("{}/{}", owner_path.as_str(), component_id.as_str())),
        RtEntityRef::InternalPort { port, .. } => Borrowed(port.as_ref()),
        RtEntityRef::Cable { id } | RtEntityRef::ServiceResource { id, .. } => {
            Borrowed(id.as_ref())
        }
        RtEntityRef::ReachabilityDomain { name } => Borrowed(name.as_ref()),
    }
}
