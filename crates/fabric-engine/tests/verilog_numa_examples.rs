#![cfg(feature = "verilog")]
//! Configured NUMA groups are not fabricated packages, DIMMs or socket inventory.
use fabric_model::internal_topology::ComponentKind;
use fabric_verilog::specification::SpecificationRegistry;
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn schema(sockets: Value) -> Value {
    json!({"format":"computwin.specifications.v1", "components":[{
        "id":"configured.test.v1", "revision":"1", "kind":"computer",
        "source":{"title":"Configured membership fixture", "reference":"test", "revision":"1"},
        "numa":{"sockets":sockets,"domains":[{"id":"domain_a","socket_id":"socket_a"}]}
    }]})
}
#[test]
fn configured_socket_labels_do_not_require_physical_socket_inventory() {
    let document = schema(json!([{"id":"socket_a"},{"id":"socket_b"}]));
    SpecificationRegistry::from_json(&document.to_string())
        .expect("configured socket labels must not fabricate physical socket paths");
}
#[test]
fn generic_component_kinds_are_distinct_from_physical_packages() {
    for kind in ["cpu", "memory", "nic"] {
        let mut document = schema(json!([{"id":"socket_a","path":["socket"]}]));
        document["components"][0]["kind"] = json!(kind);
        document["components"][0]
            .as_object_mut()
            .unwrap()
            .remove("numa");
        SpecificationRegistry::from_json(&document.to_string())
            .unwrap_or_else(|error| panic!("logical {kind} requires its own native kind: {error}"));
    }
}
#[test]
fn asserted_socket_paths_must_be_nonempty_and_unique() {
    for sockets in [
        json!([{"id":"socket_a","path":[]}]),
        json!([{"id":"socket_a","path":["socket"]},{"id":"socket_b","path":["socket"]}]),
    ] {
        let error = SpecificationRegistry::from_json(&schema(sockets).to_string()).unwrap_err();
        assert!(error.to_string().contains("path"), "{error}");
    }
}

#[test]
fn native_numa_examples_preserve_exact_logical_inventory_and_membership() {
    for (project, sockets) in [
        (
            "numa",
            [
                "socket_a", "socket_a", "socket_a", "socket_a", "socket_b", "socket_b", "socket_b",
                "socket_b",
            ],
        ),
        (
            "numa-interleaved",
            [
                "socket_a", "socket_b", "socket_a", "socket_b", "socket_a", "socket_b", "socket_a",
                "socket_b",
            ],
        ),
    ] {
        let model =
            crate::phys::build(&root().join(format!("examples/designs/{project}/design.v")))
                .unwrap_or_else(|error| panic!("{project}: {error:#}"));
        let fabric = &model.fabric;
        assert_eq!(fabric.computes.len(), 1);
        assert_eq!(fabric.computes[0].path, "host");
        assert_eq!(fabric.computes[0].num_nics, 1);
        assert_eq!(fabric.computes[0].ports[0].path, "host/nic0");
        assert!(fabric.racks.is_empty());
        assert!(fabric.switches.is_empty());
        assert!(fabric.connections.is_empty());
        assert!(fabric.connectors.is_empty());
        assert!(fabric.device_rack_placements.is_empty());
        let internal = fabric.internal_topology.as_ref().unwrap();
        internal.validate_fabric(fabric).unwrap();
        assert_eq!(internal.instances.len(), 1);
        let instance = &internal.instances[0];
        assert_eq!(instance.owner_path, "host");
        let actual: BTreeMap<_, _> = instance
            .topology
            .components
            .iter()
            .map(|component| (component.id.clone(), component.kind.clone()))
            .collect();
        let mut expected = BTreeMap::new();
        for letter in 'a'..='h' {
            expected.insert(format!("hardware/cpu_{letter}"), ComponentKind::Cpu);
            expected.insert(format!("hardware/memory_{letter}"), ComponentKind::Memory);
        }
        expected.insert("hardware/nic".into(), ComponentKind::Nic);
        assert_eq!(
            actual, expected,
            "{project}: exact logical groups, no physical socket/core/DIMM invention"
        );
        for component in &instance.topology.components {
            assert_eq!(component.capacity_bytes, None);
            assert_eq!(component.pcie, None);
            assert_eq!(component.parent_component, None);
            assert!(component.port_modes.values().all(Vec::is_empty));
        }
        assert!(instance.topology.links.is_empty());
        assert!(instance.topology.resources.is_empty());
        assert_eq!(instance.bindings.len(), 1);
        assert_eq!(instance.bindings[0].endpoint.component, "hardware/nic");
        assert_eq!(
            instance.bindings[0].endpoint.port.as_deref(),
            Some("fabric")
        );
        assert_eq!(instance.bindings[0].fabric_port_path, "host/nic0");
        let numa = instance.topology.configured_numa.as_ref().unwrap();
        assert_eq!(numa.sockets, ["socket_a", "socket_b"]);
        let domains: BTreeMap<_, _> = numa.domains.iter().map(|d| (d.id.as_str(), d)).collect();
        assert_eq!(domains.len(), 8);
        for (letter, socket) in ('a'..='h').zip(sockets) {
            let domain = domains[format!("domain_{letter}").as_str()];
            assert_eq!(domain.socket_id, socket);
            assert_eq!(domain.cpu_components, [format!("hardware/cpu_{letter}")]);
            assert_eq!(
                domain.memory_components,
                [format!("hardware/memory_{letter}")]
            );
            assert!(domain.device_components.is_empty());
            assert_eq!(domain.socket_component, None);
        }
        let facts = &fabric.device_hardware_facts["host"];
        assert_eq!(facts.configured_gpu_count, None);
        assert_eq!(facts.capacity_bytes, None);
        assert!(!facts.inventory_complete);
        assert_eq!(fabric.computes[0].height_u, None);
        // The producer's persisted native representation supports these unknowns.
        // This is not a materialized-client qualification claim.
        model.assert_round_trip();
        let materialized = fabric_engine::materialization::materialize_base_only(fabric)
            .expect("unknown chassis height must remain representable for clients");
        let device = serde_json::to_value(&materialized.devices[0]).unwrap();
        assert!(device.get("height_u").is_none_or(Value::is_null));
        assert!(materialized.racks.is_empty());
        assert!(materialized.devices[0].rack_id.is_none());
        assert!(materialized.devices[0].position.is_none());
        assert!(materialized.device_geometry.is_empty());
    }
}

#[test]
fn optional_physical_socket_reference_still_requires_a_real_typed_socket() {
    let dir = tempfile::tempdir().unwrap();
    let source = root().join("examples/designs/numa");
    for name in [
        "design.v",
        "design.json",
        "components.v",
        "specifications.json",
    ] {
        std::fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    let path = dir.path().join("specifications.json");
    let mut document: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let host = document["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["id"] == "configured.numa.contiguous.v1")
        .unwrap();
    host["numa"]["sockets"][0]["path"] = json!(["hardware", "cpu_a"]);
    std::fs::write(path, serde_json::to_vec(&document).unwrap()).unwrap();
    let error = match crate::phys::build(&dir.path().join("design.v")) {
        Ok(_) => panic!("non-socket physical reference must reject"),
        Err(error) => error,
    };
    assert!(
        format!("{error:#}").contains("missing typed physical socket"),
        "{error:#}"
    );
}

#[test]
fn interleaved_variant_changes_membership_without_changing_logical_inventory() {
    let standard = crate::phys::build(&root().join("examples/designs/numa/design.v")).unwrap();
    let interleaved =
        crate::phys::build(&root().join("examples/designs/numa-interleaved/design.v")).unwrap();
    let mut a = serde_json::to_value(standard.fabric.internal_topology).unwrap();
    let mut b = serde_json::to_value(interleaved.fabric.internal_topology).unwrap();
    assert_ne!(
        a["instances"][0]["topology"]["configured_numa"],
        b["instances"][0]["topology"]["configured_numa"]
    );
    a["instances"][0]["topology"]
        .as_object_mut()
        .unwrap()
        .remove("configured_numa");
    b["instances"][0]["topology"]
        .as_object_mut()
        .unwrap()
        .remove("configured_numa");
    assert_eq!(
        a["instances"][0]["template"],
        "configured.numa.contiguous.v1"
    );
    assert_eq!(
        b["instances"][0]["template"],
        "configured.numa.interleaved.v1"
    );
    a["instances"][0]
        .as_object_mut()
        .unwrap()
        .remove("template");
    b["instances"][0]
        .as_object_mut()
        .unwrap()
        .remove("template");
    assert_eq!(
        a, b,
        "only configured membership and its specification identity change"
    );
}
