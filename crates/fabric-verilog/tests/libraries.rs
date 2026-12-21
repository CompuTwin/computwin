use fabric_verilog::{
    elaborate::{Bit, ElaboratedDesign, Elaborator},
    project::Project,
    specification::*,
};
use std::{collections::BTreeMap, fs, path::PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn load(name: &str) -> (ElaboratedDesign, SpecificationRegistry) {
    let path = root().join(format!("examples/designs/{name}/design.v"));
    assert!(
        path.is_file(),
        "shipped authoring project {name} must exist"
    );
    let project = Project::load(path).unwrap();
    let design = Elaborator::default()
        .elaborate(&project, &BTreeMap::new())
        .unwrap();
    let mut specs = SpecificationRegistry::default();
    for file in &project.manifest.specifications {
        specs
            .merge(
                SpecificationRegistry::from_json(
                    &fs::read_to_string(project.root.join(file)).unwrap(),
                )
                .unwrap(),
            )
            .unwrap();
    }
    for instance in &design.instances {
        if let Some(id) = &instance.specification {
            let module = &design.modules[&instance.module_type];
            let ports = module
                .ports
                .iter()
                .map(|(name, p)| {
                    (
                        name.clone(),
                        HdlPort {
                            width: p.bits.len(),
                            direction: match p.direction.as_str() {
                                "input" => PortDirection::Input,
                                "output" => PortDirection::Output,
                                "inout" => PortDirection::Inout,
                                _ => panic!("unsupported direction"),
                            },
                        },
                    )
                })
                .collect();
            specs
                .bind(id, &ports, &module.typed_parameters)
                .unwrap_or_else(|e| panic!("{}: {e}", instance.path.canonical()));
        }
    }
    (design, specs)
}
#[test]
fn minimal_leaf_spine_is_a_real_shipped_authoring_project() {
    let (design, specs) = load("minimal-leaf-spine");
    let mut counts = BTreeMap::new();
    for instance in &design.instances {
        if let Some(id) = &instance.specification {
            *counts.entry(specs.components[id].kind).or_insert(0) += 1;
        }
    }
    assert_eq!(counts[&ComponentKind::Computer], 8);
    assert_eq!(counts[&ComponentKind::Switch], 3);
    assert_eq!(counts[&ComponentKind::Cable], 16);
}

// Independent connectivity oracle: union only real HDL instance port boundaries.
// It does not consume the production physical-lowering implementation or its output.
struct Nets {
    parent: BTreeMap<String, String>,
    ports: BTreeMap<(String, String, usize), String>,
}
impl Nets {
    fn from(design: &ElaboratedDesign) -> Self {
        let mut result = Self {
            parent: BTreeMap::new(),
            ports: BTreeMap::new(),
        };
        let mut modules = BTreeMap::from([(String::new(), design.top.clone())]);
        for instance in &design.instances {
            modules.insert(instance.path.canonical(), instance.module_type.clone());
        }
        let key = |scope: &str, bit: &Bit| match bit {
            Bit::Wire(n) => format!("{scope}#{n}"),
            _ => panic!("physical attachment constant"),
        };
        for (scope, module) in &modules {
            for (port, p) in &design.modules[module].ports {
                for (i, bit) in p.bits.iter().enumerate() {
                    let node = key(scope, &bit);
                    result.parent.entry(node.clone()).or_insert(node.clone());
                    result.ports.insert((scope.clone(), port.clone(), i), node);
                }
            }
        }
        for instance in &design.instances {
            let scope = instance.path.canonical();
            let parent = instance.parent.canonical();
            let cell = &design.modules[&modules[&parent]].cells[&instance.local_name];
            for (port, bits) in &cell.connections {
                for (i, bit) in bits.iter().enumerate() {
                    let a = key(&parent, &bit);
                    let b = result.ports[&(scope.clone(), port.clone(), i)].clone();
                    result.parent.entry(a.clone()).or_insert(a.clone());
                    let a = result.find(&a);
                    let b = result.find(&b);
                    if a != b {
                        result.parent.insert(a.clone().max(b.clone()), a.min(b));
                    }
                }
            }
        }
        result
    }
    fn find(&self, key: &str) -> String {
        let mut at = key;
        while self.parent[at] != at {
            at = &self.parent[at];
        }
        at.to_owned()
    }
    fn port(&self, path: &str, port: &str, bit: usize) -> String {
        self.find(&self.ports[&(path.into(), port.into(), bit)])
    }
    fn connected(&self, a: (&str, &str, usize), b: (&str, &str, usize)) {
        assert_eq!(
            self.port(a.0, a.1, a.2),
            self.port(b.0, b.1, b.2),
            "wrong endpoints {a:?} -> {b:?}"
        );
    }
}

#[test]
fn minimal_fabric_matches_every_endpoint_and_stock_length() {
    let (design, specs) = load("minimal-leaf-spine");
    let nets = Nets::from(&design);
    for i in 0..8 {
        let server = format!("hosts[{i}]/server");
        let cable = format!(
            "hosts[{i}]/{}/cable",
            if i < 4 { "first_leaf" } else { "second_leaf" }
        );
        nets.connected((&server, "uplink", 0), (&cable, "a", 0));
        nets.connected(
            (&cable, "b", 0),
            (if i < 4 { "leaf_a" } else { "leaf_b" }, "p", i % 4),
        );
    }
    for leaf in 0..2 {
        for link in 0..4 {
            let cable = format!("fabric/valid/leaves[{leaf}]/spines[0]/links[{link}]/cable");
            nets.connected(
                (&cable, "a", 0),
                (if leaf == 0 { "leaf_a" } else { "leaf_b" }, "p", 8 + link),
            );
            nets.connected((&cable, "b", 0), ("spine", "p", leaf * 4 + link));
        }
    }
    for i in &design.instances {
        if i.specification.as_deref() == Some("illustrative.fiber.v1") {
            let module = &design.modules[&i.module_type];
            let ports = module
                .ports
                .iter()
                .map(|(n, p)| {
                    (
                        n.clone(),
                        HdlPort {
                            direction: PortDirection::Inout,
                            width: p.bits.len(),
                        },
                    )
                })
                .collect();
            let bound = specs
                .bind(
                    i.specification.as_ref().unwrap(),
                    &ports,
                    &module.typed_parameters,
                )
                .unwrap();
            assert_eq!(
                bound.facts["length"].value,
                Some(if i.path.canonical().starts_with("fabric/") {
                    8000
                } else {
                    2000
                })
            );
        }
    }
}

#[test]
fn rack_inventory_and_each_chip_owner_match_independent_baseline() {
    let (design, specs) = load("rack-to-chip");
    let nets = Nets::from(&design);
    let mut counts = BTreeMap::new();
    let mut paths = BTreeMap::new();
    for instance in &design.instances {
        if let Some(id) = &instance.specification {
            let kind = specs.components[id].kind;
            *counts.entry(kind).or_insert(0) += 1;
            paths.insert(instance.path.canonical(), kind);
        }
    }
    for (kind, count) in [
        (ComponentKind::Rack, 1),
        (ComponentKind::Computer, 8),
        (ComponentKind::CpuPackage, 16),
        (ComponentKind::Die, 16),
        (ComponentKind::Core, 128),
        (ComponentKind::MemoryModule, 64),
        (ComponentKind::MemoryChip, 512),
        (ComponentKind::GpuPackage, 8),
        (ComponentKind::PcieSwitch, 16),
        (ComponentKind::NicController, 16),
        (ComponentKind::StorageDevice, 16),
        (ComponentKind::StorageController, 16),
        (ComponentKind::NetworkAsic, 4),
        (ComponentKind::Cable, 24),
        (ComponentKind::InternalLink, 192),
    ] {
        assert_eq!(counts[&kind], count, "wrong {kind:?} inventory");
    }
    let mut dimm_capacity = 0;
    for server in 0..8 {
        let host = format!("rack/servers[{server}]/host");
        let mut socket_paths = Vec::new();
        for socket in 0..2 {
            let base = format!("{host}/hardware/sockets[{socket}]/socket");
            socket_paths.push(base.clone());
            assert_eq!(paths[&format!("{base}/cpu")], ComponentKind::CpuPackage);
            for core in 0..8 {
                assert_eq!(
                    paths[&format!("{base}/cpu/die/cores[{core}]/core")],
                    ComponentKind::Core
                );
            }
            for dimm in 0..4 {
                let d = format!("{base}/dimms[{dimm}]/dimm");
                let channel = format!("{base}/dimms[{dimm}]/channel");
                assert_eq!(paths[&d], ComponentKind::MemoryModule);
                dimm_capacity += 8_u64 * 1024 * 1024 * 1024;
                nets.connected((&format!("{base}/cpu"), "memory", dimm), (&channel, "a", 0));
                nets.connected((&d, "channel", 0), (&channel, "b", 0));
                for dram in 0..8 {
                    let chip = format!("{d}/packages[{dram}]/dram");
                    assert_eq!(paths[&chip], ComponentKind::MemoryChip);
                    nets.connected((&chip, "memory", 0), (&format!("{d}/bus"), "chips", dram));
                }
            }
            for (link, from, from_port, to, to_port) in [
                ("upstream", "cpu", "pcie", "pcie_switch", "upstream"),
                ("nic_link", "pcie_switch", "nic", "nic", "pcie"),
                (
                    "nvme_link",
                    "pcie_switch",
                    "nvme",
                    "nvme/controller",
                    "pcie",
                ),
            ] {
                nets.connected(
                    (&format!("{base}/{link}"), "a", 0),
                    (&format!("{base}/{from}"), from_port, 0),
                );
                nets.connected(
                    (&format!("{base}/{link}"), "b", 0),
                    (&format!("{base}/{to}"), to_port, 0),
                );
            }
            let gpu = format!("{base}/with_gpu/gpu");
            assert_eq!(paths.contains_key(&gpu), server >= 4);
            if server >= 4 {
                let cable = format!("{base}/with_gpu/gpu_link");
                nets.connected((&cable, "a", 0), (&format!("{base}/pcie_switch"), "gpu", 0));
                nets.connected((&cable, "b", 0), (&gpu, "pcie", 0));
            }
            let fiber = format!("rack/servers[{server}]/nic{socket}_cable");
            nets.connected((&fiber, "a", 0), (&format!("{base}/nic"), "uplink", 0));
            nets.connected(
                (&fiber, "b", 0),
                (
                    if socket == 0 {
                        "rack/tor_a_switch/asic"
                    } else {
                        "rack/tor_b_switch/asic"
                    },
                    "p",
                    server,
                ),
            );
        }
        let peer = format!("{host}/hardware/peer_link");
        nets.connected(
            (&peer, "a", 0),
            (&format!("{}/cpu", socket_paths[0]), "peer", 0),
        );
        nets.connected(
            (&peer, "b", 0),
            (&format!("{}/cpu", socket_paths[1]), "peer", 0),
        );
    }
    assert_eq!(dimm_capacity, 512 * 1024_u64 * 1024 * 1024);
    for leaf in 0..2 {
        for spine in 0..2 {
            for link in 0..2 {
                let cable =
                    format!("fabric/valid/leaves[{leaf}]/spines[{spine}]/links[{link}]/cable");
                nets.connected(
                    (&cable, "a", 0),
                    (
                        if leaf == 0 {
                            "rack/tor_a_switch/asic"
                        } else {
                            "rack/tor_b_switch/asic"
                        },
                        "p",
                        8 + spine * 2 + link,
                    ),
                );
                nets.connected(
                    (&cable, "b", 0),
                    (
                        if spine == 0 {
                            "spine_a/asic"
                        } else {
                            "spine_b/asic"
                        },
                        "p",
                        leaf * 2 + link,
                    ),
                );
            }
        }
    }
}
