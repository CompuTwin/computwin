//! Shared builders for the NetBox unit tests.

use fabric_model::{FabricDef, PortDef, PortDirection, SwitchDef};
use serde_json::json;

use crate::desired_catalog::DesiredCatalog;
use crate::netbox::NetBoxSnapshot;

// A two-switch design with one host. Port paths are `<device>/<port>`.
pub(crate) fn design() -> DesiredCatalog {
    let switch = |path: &str, tier: &str, ports: &[&str]| SwitchDef {
        name: path.into(),
        path: path.into(),
        tier: tier.into(),
        num_ports: ports.len() as u32,
        ports: ports
            .iter()
            .enumerate()
            .map(|(index, port)| PortDef {
                index: index as u32,
                path: format!("{path}/{port}"),
                direction: PortDirection::Down,
            })
            .collect(),
        ..Default::default()
    };
    let mut fabric = FabricDef::new("test");
    fabric.add_switch(switch("dc/leaf0", "leaf", &["p0", "p1"]));
    fabric.add_switch(switch("dc/spine0", "spine", &["p0", "p1"]));
    DesiredCatalog::from_fabric(&fabric).unwrap()
}

pub(crate) fn termination(
    object_type: &str,
    id: u64,
    name: &str,
    device: u64,
) -> serde_json::Value {
    json!({"object_type": object_type, "object_id": id,
           "object": {"id": id, "name": name, "device": {"id": device, "name": format!("nb-{device}")}}})
}

pub(crate) fn cable(
    id: u64,
    status: &str,
    a: serde_json::Value,
    b: serde_json::Value,
) -> serde_json::Value {
    json!({"id": id, "label": format!("CAB-{id}"), "status": {"value": status, "label": status},
           "type": {"value": "mmf-om4", "label": "MMF OM4"},
           "length": 300.0, "length_unit": {"value": "cm", "label": "Centimeters"},
           "a_terminations": [a], "b_terminations": [b]})
}

pub(crate) fn snapshot(cables: Vec<serde_json::Value>) -> NetBoxSnapshot {
    let devices = json!({"count": 3, "next": null, "results": [
        {"id": 5, "name": "nb-5"}, {"id": 6, "name": "nb-6"}, {"id": 7, "name": "nb-7"}]});
    let cables = json!({"count": cables.len(), "next": null, "results": cables});
    NetBoxSnapshot::from_pages(&devices.to_string(), &cables.to_string()).unwrap()
}
