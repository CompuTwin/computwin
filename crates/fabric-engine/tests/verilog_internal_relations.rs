#![cfg(feature = "verilog")]
//! RT-ARCH-122: CPU/memory/PCIe/NIC internal links stay internal topology, fabric
//! ports keep their exact NIC bindings, and NUMA membership stays membership.
//! Oracles: the bound specification inventory (which instances are cables or
//! internal links) and the authored `numa` declaration read directly from
//! `specifications/illustrative.json`, independent of the native lowering.
use fabric_model::internal_topology::ComponentKind as K;
use fabric_verilog::specification::{ComponentKind, InternalLinkScope};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

struct RelationsModel {
    fabric: fabric_model::FabricDef,
    components: BTreeMap<String, fabric_verilog::specification::BoundSpecification>,
}

fn compiled() -> RelationsModel {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;

    let archive = tempfile::tempdir().unwrap();
    physical::build_archive(
        &root().join("examples/designs/rack-to-chip/design.v"),
        archive.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap_or_else(|e| panic!("rack-to-chip: {e:#}"));
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let tables = stored.component_tables().unwrap();
    let mut components = BTreeMap::new();
    for (path, binding_id) in tables.components {
        let bound = fabric_engine::verilog_persistence::bound_from_tables(
            &tables.component_specifications,
            &tables.component_bindings,
            &binding_id,
        )
        .unwrap();
        components.insert(path, bound);
    }
    RelationsModel {
        fabric: stored.fabric().unwrap(),
        components,
    }
}

#[test]
fn internal_links_stay_internal_and_only_authored_cables_are_external() {
    let model = compiled();
    let internal = model.fabric.internal_topology.as_ref().unwrap();
    // Specification oracle: which instances are purchased cables and which are
    // device-scoped internal links.
    let mut cables = BTreeSet::new();
    let mut links = BTreeSet::new();
    for (path, bound) in &model.components {
        match bound.specification.kind {
            ComponentKind::Cable => {
                cables.insert(path.clone());
            }
            ComponentKind::InternalLink
                if bound
                    .specification
                    .internal_link
                    .as_ref()
                    .is_none_or(|l| l.scope != InternalLinkScope::Rack) =>
            {
                links.insert(path.clone());
            }
            _ => {}
        }
    }
    assert_eq!(cables.len(), 24);
    assert!(!links.is_empty());
    // Every internal link instance is one internal topology component, and the
    // topology holds no link component the specification does not declare.
    let lowered: BTreeSet<String> = internal
        .instances
        .iter()
        .flat_map(|instance| {
            instance
                .topology
                .components
                .iter()
                .filter(|c| matches!(c.kind, K::InternalLink | K::SharedBus))
                .map(move |c| format!("{}/{}", instance.owner_path, c.id))
        })
        .collect();
    assert_eq!(
        lowered, links,
        "internal links lower to internal topology exactly"
    );
    // External physical inventory is exactly the authored cables.
    let named: BTreeSet<String> = model
        .fabric
        .connections
        .iter()
        .map(|c| c.cable_name.clone().expect("authored cable identity"))
        .collect();
    assert_eq!(named, cables);
    let view =
        fabric_engine::materialization::materialize(&model.fabric, Default::default()).unwrap();
    let materialized: BTreeSet<String> = view.cables.iter().map(|c| c.id.clone()).collect();
    assert_eq!(materialized, cables);
    assert_eq!(model.fabric.connectors.len(), 2 * cables.len());
    // Every external endpoint is a declared computer/switch fabric port, never an
    // internal component, internal link or wrapper terminal.
    let fabric_ports: BTreeSet<&str> = model
        .fabric
        .computes
        .iter()
        .flat_map(|d| &d.ports)
        .chain(model.fabric.switches.iter().flat_map(|d| &d.ports))
        .map(|p| p.path.as_str())
        .collect();
    for connection in &model.fabric.connections {
        for end in [&connection.src_path, &connection.dst_path] {
            assert!(
                fabric_ports.contains(end.as_str()),
                "{end} is not a fabric port"
            );
            assert!(!links.iter().any(|l| end.starts_with(l.as_str())));
        }
    }
    for connector in &model.fabric.connectors {
        let bind = connector.bind_port.as_deref().unwrap();
        assert!(fabric_ports.contains(bind), "{bind}");
    }
    // Each computer NIC fabric port binds to exactly one internal NIC endpoint.
    for compute in &model.fabric.computes {
        let instance = internal
            .instances
            .iter()
            .find(|i| i.owner_path == compute.path)
            .unwrap();
        let components: BTreeMap<_, _> = instance
            .topology
            .components
            .iter()
            .map(|c| (c.id.as_str(), &c.kind))
            .collect();
        for port in &compute.ports {
            let bindings: Vec<_> = instance
                .bindings
                .iter()
                .filter(|b| b.fabric_port_path == port.path)
                .collect();
            assert_eq!(bindings.len(), 1, "{}", port.path);
            assert!(matches!(
                components[bindings[0].endpoint.component.as_str()],
                K::Nic | K::NicController
            ));
        }
    }
}

type Rows = Vec<(String, Option<u64>)>;

/// Authored membership straight from the specification file: member path and its
/// optional `when: {parameter: GPU_COUNT, equals: n}` condition.
fn authored_numa() -> BTreeMap<String, (String, [Rows; 3])> {
    let text = std::fs::read_to_string(root().join("specifications/illustrative.json")).unwrap();
    let specs: Value = serde_json::from_str(&text).unwrap();
    let computer = specs["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "illustrative.computer.v1")
        .unwrap();
    let list = |d: &Value, key: &str| -> Rows {
        d[key]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .map(|m| {
                        let path = m["path"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|s| s.as_str().unwrap())
                            .collect::<Vec<_>>()
                            .join("/");
                        if let Some(when) = m.get("when") {
                            assert_eq!(when["parameter"], "GPU_COUNT");
                        }
                        (path, m.get("when").map(|w| w["equals"].as_u64().unwrap()))
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    computer["numa"]["domains"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            (
                d["id"].as_str().unwrap().to_owned(),
                (
                    d["socket_id"].as_str().unwrap().to_owned(),
                    [list(d, "cpu"), list(d, "memory"), list(d, "devices")],
                ),
            )
        })
        .collect()
}

fn select(rows: &Rows, gpus: u64) -> Vec<String> {
    rows.iter()
        .filter(|(_, when)| when.is_none_or(|n| n == gpus))
        .map(|(p, _)| p.clone())
        .collect()
}

#[test]
fn numa_membership_is_exact_membership_not_connectivity() {
    let model = compiled();
    let internal = model.fabric.internal_topology.as_ref().unwrap();
    let authored = authored_numa();
    assert_eq!(authored.len(), 2);
    let mut seen = 0;
    for instance in &internal.instances {
        let Some(numa) = &instance.topology.configured_numa else {
            continue;
        };
        seen += 1;
        // GPU_COUNT is the authored parameter: GPU servers are servers[4..8].
        let index: usize = instance
            .owner_path
            .trim_start_matches("rack/servers[")
            .split(']')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let gpus = if index >= 4 { 2 } else { 0 };
        assert_eq!(numa.domains.len(), authored.len());
        let ids: BTreeSet<&str> = instance
            .topology
            .components
            .iter()
            .map(|c| c.id.as_str())
            .collect();
        let mut members = BTreeSet::new();
        for domain in &numa.domains {
            let (socket, [cpu, memory, devices]) = &authored[&domain.id];
            let (cpu, memory, expected) = (
                select(cpu, gpus),
                select(memory, gpus),
                select(devices, gpus),
            );
            assert_eq!(&domain.socket_id, socket);
            assert_eq!(
                domain.cpu_components, cpu,
                "{} {}",
                instance.owner_path, domain.id
            );
            assert_eq!(domain.memory_components, memory);
            assert_eq!(
                domain.device_components, expected,
                "{} {}",
                instance.owner_path, domain.id
            );
            for member in cpu.iter().chain(&memory).chain(&expected) {
                assert!(
                    ids.contains(member.as_str()),
                    "member {member} is a real component"
                );
                assert!(members.insert(member.clone()), "{member} is in two domains");
            }
            // A domain is membership only: never a component, link endpoint,
            // hierarchy node, connection or cable.
            assert!(!ids.contains(domain.id.as_str()));
            assert!(instance
                .topology
                .links
                .iter()
                .all(|l| { l.from.component != domain.id && l.to.component != domain.id }));
            let domain_path = format!("{}/{}", instance.owner_path, domain.id);
            assert!(model
                .fabric
                .graph_hierarchy
                .iter()
                .all(|n| n.path != domain_path));
            assert!(model
                .fabric
                .connections
                .iter()
                .all(|c| { !c.src_path.contains(&domain.id) && !c.dst_path.contains(&domain.id) }));
        }
    }
    assert_eq!(
        seen, 8,
        "every computer carries its configured NUMA membership"
    );
}
