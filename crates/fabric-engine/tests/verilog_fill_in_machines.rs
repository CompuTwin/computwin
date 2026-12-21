#![cfg(feature = "verilog")]
//! Fill-in templates are logical inventory, not known chassis geometry. Their structure is stated
//! from the HDL parameters and the configured specification (RT-ARCH-809), not from a saved expansion.
use fabric_model::internal_topology::ComponentKind;
use std::collections::BTreeMap;

use crate::machines_analysis::{manifest_specs, numa_spec_violations, root};

fn common(name: &str, owners: &[&str]) -> crate::phys::PhysicalTestBuild {
    let design =
        crate::phys::build(&root().join(format!("examples/designs/fill-in-{name}-node/design.v")))
            .unwrap_or_else(|e| {
                panic!("native fill-in {name} project must exist and compile: {e:#}")
            });
    let fabric = &design.fabric;
    // Each machine of the HDL (`FillIn/machine/host`, or `node0`/`node1` accelerators) has one nic.
    assert_eq!(
        fabric
            .computes
            .iter()
            .map(|c| (c.path.as_str(), c.num_nics))
            .collect::<BTreeMap<_, _>>(),
        owners.iter().map(|o| (*o, 1)).collect::<BTreeMap<_, _>>()
    );
    assert!(!fabric.declares_external_network());
    assert!(fabric.racks.is_empty());
    assert!(fabric.switches.is_empty() && fabric.panels.is_empty());
    assert!(fabric.connections.is_empty() && fabric.connectors.is_empty());
    assert!(fabric.device_rack_placements.is_empty());
    assert!(fabric.device_geometry.is_empty());
    for device in &fabric.computes {
        assert_eq!(device.height_u, None);
        assert!(device.position_3d.is_none() && device.location.is_none());
        assert_eq!(device.num_nvlink_ports, 0);
        assert_eq!(device.ports.len(), 1);
        assert_eq!(device.ports[0].path, format!("{}/nic0", device.path));
        let facts = &fabric.device_hardware_facts[&device.path];
        assert_eq!(facts.capacity_bytes, None);
        assert_eq!(facts.configured_gpu_count, None);
        assert!(!facts.inventory_complete);
    }
    assert!(fabric
        .graph_hierarchy
        .iter()
        .all(|n| n.kind == fabric_model::schema::NodeKind::Compute));
    if let Some(internal) = &fabric.internal_topology {
        assert!(internal.logical_links.is_empty());
        internal.validate_fabric(fabric).unwrap();
    }
    let mv = fabric_engine::materialization::materialize_base_only(fabric).unwrap();
    assert!(mv.racks.is_empty() && mv.device_geometry.is_empty());
    assert!(mv
        .devices
        .iter()
        .all(|d| d.height_u.is_none() && d.position.is_none() && d.rack_id.is_none()));
    assert!(fabric_trust::validate_materialized(fabric, &mv).is_empty());
    design.assert_round_trip();
    design
}
#[test]
fn fill_in_cpu_retains_its_logical_numa_without_display_geometry() {
    let owner = "Lab/FillIn/machine/host";
    let design = common("cpu", &[owner]);
    let internal = design.fabric.internal_topology.as_ref().unwrap();
    assert_eq!(internal.instances.len(), 1);
    let actual = &internal.instances[0];
    assert_eq!(actual.owner_path, owner);
    // Eight domains: one cpu group and one memory group each, plus the nic.
    let count = |k: ComponentKind| {
        actual
            .topology
            .components
            .iter()
            .filter(|c| c.kind == k)
            .count()
    };
    assert_eq!(actual.topology.components.len(), 17);
    assert_eq!(count(ComponentKind::Cpu), 8);
    assert_eq!(count(ComponentKind::Memory), 8);
    assert_eq!(count(ComponentKind::Nic), 1);
    for (k, letter) in "abcdefgh".chars().enumerate() {
        for kind in ["cpu", "memory"] {
            let id = format!("{kind}_{letter}");
            assert!(
                actual.topology.components.iter().any(|c| c.id == id),
                "domain {k} lacks {id}"
            );
        }
    }
    for component in &actual.topology.components {
        assert_eq!(component.capacity_bytes, None);
        assert_eq!(component.core_count, None);
        assert_eq!(component.pcie, None);
        assert_eq!(component.parent_component, None);
        assert_eq!(component.forwarding, None);
        assert!(component.port_modes.values().all(Vec::is_empty));
    }
    // The NUMA domains are the `numa` section of the configured specification.
    let specs = manifest_specs(&root().join("examples/designs/fill-in-cpu-node/design.json"));
    assert_eq!(
        numa_spec_violations(&design.fabric, &specs, ""),
        Vec::<String>::new()
    );
    assert!(actual.topology.links.is_empty() && actual.topology.resources.is_empty());
    assert_eq!(actual.bindings.len(), 1);
    assert_eq!(actual.bindings[0].endpoint.component, "nic");
    assert_eq!(actual.bindings[0].endpoint.port.as_deref(), Some("fabric"));
    assert_eq!(actual.bindings[0].fabric_port_path, format!("{owner}/nic0"));
}
#[test]
fn fill_in_gpu_name_does_not_invent_chip_inventory_or_nvlink() {
    let design = common(
        "gpu",
        &[
            "Lab/FillIn/node0/accelerator",
            "Lab/FillIn/node1/accelerator",
        ],
    );
    assert_eq!(design.fabric.computes.len(), 2);
    assert!(design
        .fabric
        .internal_topology
        .as_ref()
        .is_none_or(|i| i.instances.is_empty()));
}
