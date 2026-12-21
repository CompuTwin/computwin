#![cfg(feature = "verilog")]
#[path = "support/riscv_datacenter.rs"]
mod riscv_datacenter_support;
use fabric_verilog::specification::ComponentKind;
use riscv_datacenter_support::{check_host_paths, check_meshes, root};
use serde_json::Value;
use std::collections::BTreeMap;

#[test]
fn default_datacenter_contains_all_sixteen_complete_meshes() {
    use fabric_engine::model_store::physical;
    let path = root().join("examples/designs/riscv-datacenter/design.v");
    assert!(path.is_file(), "missing runnable RISC-V datacenter design");
    let archive = tempfile::tempdir().unwrap();
    let built = physical::build_archive(&path, archive.path(), Default::default(), false)
        .unwrap_or_else(|e| panic!("{e:#}"));
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let tables = stored.component_tables().unwrap();
    let fabric = stored.fabric().unwrap();
    let kind_of = |binding_id: &str| -> ComponentKind {
        let spec_id = tables.component_bindings[binding_id]["specification_id"]
            .as_str()
            .unwrap();
        serde_json::from_value(tables.component_specifications[spec_id]["kind"].clone()).unwrap()
    };
    for (kind, expected) in [
        (ComponentKind::Core, 2048),
        (ComponentKind::MemoryChip, 2048),
        (ComponentKind::CpuPackage, 16),
        (ComponentKind::Board, 8),
        (ComponentKind::Computer, 8),
        (ComponentKind::Tray, 4),
        (ComponentKind::Rack, 2),
    ] {
        assert_eq!(
            tables
                .components
                .values()
                .filter(|id| kind_of(id) == kind)
                .count(),
            expected,
            "{kind:?}"
        );
    }
    let internal = fabric.internal_topology.as_ref().unwrap();
    internal.validate_fabric(&fabric).unwrap();
    check_meshes(&serde_json::to_value(internal).unwrap(), 16).unwrap();
    check_host_paths(&serde_json::to_value(internal).unwrap()).unwrap();
    assert_eq!(fabric.connections.len(), 10);
    let hierarchy = serde_json::to_value(&internal.hierarchy).unwrap();
    let nodes: BTreeMap<&str, &Value> = hierarchy
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (n["path"].as_str().unwrap(), n))
        .collect();
    for instance in &internal.instances {
        let owner = nodes[instance.owner_path.as_str()];
        if owner["kind"] != "compute" {
            continue;
        }
        let tray = nodes[owner["parent_path"].as_str().unwrap()];
        let rack = nodes[tray["parent_path"].as_str().unwrap()];
        let dc = nodes[rack["parent_path"].as_str().unwrap()];
        assert_eq!(tray["kind"], "tray");
        assert_eq!(rack["kind"], "rack");
        assert_eq!(dc["kind"], "datacenter");
    }
    let mut port_racks = BTreeMap::new();
    for switch in &fabric.switches {
        let rack = nodes[switch.path.as_str()]["parent_path"].as_str().unwrap();
        for port in &switch.ports {
            port_racks.insert(port.path.as_str(), rack);
        }
    }
    assert_eq!(
        fabric
            .connections
            .iter()
            .filter(|c| {
                matches!(
                    (
                        port_racks.get(c.src_path.as_str()),
                        port_racks.get(c.dst_path.as_str())
                    ),
                    (Some(a), Some(b)) if a != b
                )
            })
            .count(),
        2,
        "two exact external cross-rack cables"
    );

    assert!(fabric
        .computes
        .iter()
        .all(|c| fabric.device_rack_placements.contains_key(&c.path)));
    for binding in tables.component_bindings.values() {
        assert!(binding["modes"]
            .as_object()
            .unwrap()
            .values()
            .all(|m| m.get("rate_bps").is_none_or(Value::is_null)));
    }
    // Rebuilding and reopening revalidate the same source-bound sealed archive.
    physical::replay_authored_clauses(&db).unwrap();
    let replay = tempfile::tempdir().unwrap();
    let rebuilt =
        physical::rebuild_matching(&path, replay.path(), Default::default(), &built.seal).unwrap();
    assert_eq!(rebuilt, built.seal);
    let (_, reopened_db) = physical::open_archive(replay.path()).unwrap();
    let reopened_fabric = physical::load_primary(&reopened_db)
        .unwrap()
        .fabric()
        .unwrap();
    check_meshes(
        &serde_json::to_value(reopened_fabric.internal_topology.as_ref().unwrap()).unwrap(),
        16,
    )
    .unwrap();
}
