#![cfg(feature = "verilog")]
//! The OPG256 backend designs (dedicated and shared-NIC) are verified by analysis (RT-ARCH-809):
//! the wiring is written as formulas of the authored dimensions (`support/opg256_analysis.rs`),
//! the hash-pinned OCP connectivity map is an independent oracle for the 768 backend pairs, the
//! product's graph distances are compared with an independent formula graph, and every check is
//! shown to reject deliberately wrong designs.
use std::{collections::BTreeSet, path::PathBuf};
include!("support/topology_analysis.rs");
include!("support/opg256_analysis.rs");
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn spec(shared: bool) -> opg::Spec {
    opg::Spec {
        style: opg::Style::Netlist,
        racks: 8,
        nics: if shared { 18 } else { 16 },
        frontend: false,
    }
}

fn port_roles(
    fabric: &fabric_model::FabricDef,
) -> std::collections::BTreeMap<String, fabric_model::PortDirection> {
    let mut roles = std::collections::BTreeMap::new();
    for port in fabric
        .computes
        .iter()
        .flat_map(|device| &device.ports)
        .chain(fabric.switches.iter().flat_map(|device| &device.ports))
    {
        assert!(roles
            .insert(port.path.clone(), port.direction.clone())
            .is_none());
    }
    roles
}

#[test]
fn opg_port_roles_are_rail_up_and_fabric_and_reject_persisted_forgery() {
    use fabric_model::PortDirection;
    for shared in [false, true] {
        let variant = if shared { "shared-nics" } else { "backend" };
        let compiled =
            crate::phys::build(&root().join(format!("examples/designs/opg256-{variant}/design.v")))
                .unwrap();
        assert_eq!(
            compiled
                .fabric
                .computes
                .iter()
                .map(|c| c.ports.len())
                .sum::<usize>(),
            if shared { 576 } else { 512 }
        );
        // Every computer port faces up and every switch port is a fabric port.
        let expected = port_roles(&compiled.fabric);
        for (path, role) in &expected {
            let computer = path.contains("/nic");
            assert_eq!(
                *role,
                if computer {
                    PortDirection::Up
                } else {
                    PortDirection::Fabric
                },
                "{variant} port role at {path}"
            );
        }
        let (_stored, restored) = compiled.reopen().unwrap();
        assert_eq!(port_roles(&restored.fabric), expected);
        compiled.assert_round_trip();

        let mut mutated_fabric = compiled.fabric.clone();
        mutated_fabric.computes[0].ports[0].direction = PortDirection::Fabric;
        assert_ne!(
            port_roles(&mutated_fabric),
            expected,
            "count-preserving role mutation must change the role map"
        );
        let copy = compiled.clone_archive();
        {
            let db = rusqlite::Connection::open(
                copy.path().join(fabric_engine::model_store::MODEL_FILE),
            )
            .unwrap();
            let changed = db
                .execute(
                    "UPDATE component_specification SET value = replace(value, '\"up\"', '\"fabric\"') WHERE value LIKE '%\"topology_direction\":\"up\"%' OR value LIKE '%\"topology_direction\": \"up\"%'",
                    [],
                )
                .unwrap();
            assert!(changed > 0);
        }
        assert!(fabric_engine::model_store::physical::open_archive(copy.path()).is_err());
        crate::phys::reseal(copy.path());
        let (_seal, db) = fabric_engine::model_store::physical::open_archive(copy.path()).unwrap();
        assert!(fabric_engine::model_store::physical::load_primary(&db).is_err());
    }
}

fn pairs(view: &fabric_model::MaterializedView) -> BTreeSet<(String, String, u16, u64)> {
    let endpoint = |id: &fabric_model::connector_id::ConnectorId| {
        view.connectors
            .iter()
            .find(|c| c.id == *id)
            .unwrap()
            .bind_port
            .clone()
            .unwrap()
    };
    view.cables
        .iter()
        .map(|c| {
            let mut ends = [endpoint(&c.connector_a), endpoint(&c.connector_b)];
            ends.sort();
            (
                ends[0].clone(),
                ends[1].clone(),
                c.strand_count,
                (c.length_m.unwrap() * 1000.0).round() as u64,
            )
        })
        .collect()
}

#[test]
fn opg256_native_pairs_satisfy_their_parameter_derived_structure_and_the_pinned_map() {
    for shared in [false, true] {
        let variant = if shared { "shared-nics" } else { "backend" };
        let sp = spec(shared);
        let compiled =
            crate::phys::build(&root().join(format!("examples/designs/opg256-{variant}/design.v")))
                .unwrap_or_else(|e| panic!("native OPG {variant} must compile: {e:#}"));
        let f = &compiled.fabric;
        let view = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
        assert_eq!(view.devices.len(), f.computes.len() + f.switches.len());
        assert_eq!(view.cables.len(), 768);
        assert_eq!(
            opg::structure_violations(f, &sp, None),
            Vec::<String>::new(),
            "{variant}"
        );
        assert_eq!(
            opg::distance_violations(f, &sp),
            Vec::<String>::new(),
            "{variant}"
        );
        assert_inventory(f, &view);
        assert_pinned_csv(&view);
        let link_configurations = compiled.link_configurations();
        assert_eq!(link_configurations.len(), 768);
        assert_eq!(
            link_configurations
                .values()
                .filter(|c| c.rate_bps == Some(400_000_000_000))
                .count(),
            512
        );
        assert_eq!(
            link_configurations
                .values()
                .filter(|c| c.rate_bps == Some(800_000_000_000))
                .count(),
            256
        );
        assert!(link_configurations
            .values()
            .all(|c| c.length_nm == Some(30_000_000_000)));
        assert!(fabric_trust::validate_materialized(f, &view).is_empty());
        opg::mutations_are_rejected(f, &sp);
        compiled.assert_round_trip();
    }
}

/// Inventory facts that do not depend on a saved expansion: no generated display coordinates,
/// each device's authored port-capacity partitions cover every cabled port of the device exactly
/// once, split their capacity evenly over their faces and keep the lane mapping unknown, the two
/// connectors of every cable agree, and the shared-NIC variant leaves its extra NICs uncabled.
fn assert_inventory(native: &fabric_model::FabricDef, view: &fabric_model::MaterializedView) {
    let cabled: BTreeSet<&str> = native
        .connections
        .iter()
        .flat_map(|c| [c.src_path.as_str(), c.dst_path.as_str()])
        .collect();
    for device in &view.devices {
        assert!(
            device.position.is_none(),
            "generated display offsets are not authored coordinates"
        );
        let partitions = device
            .hardware_facts
            .as_ref()
            .map_or(&[][..], |h| &h.port_capacity_partitions[..]);
        let mut covered = BTreeSet::new();
        for parent in partitions {
            assert!(!parent.lane_mapping_unknown.is_empty());
            for face in &parent.slices {
                assert!(
                    covered.insert(face.terminal.as_str()),
                    "{} covered twice",
                    face.terminal
                );
                assert_eq!(
                    face.capacity_bps,
                    parent.capacity_bps / parent.slices.len() as u64
                );
            }
        }
        for port in device
            .ports
            .iter()
            .filter(|p| cabled.contains(p.path.as_str()))
        {
            assert!(
                covered.contains(port.path.as_str()),
                "{} has no partition",
                port.path
            );
        }
    }
    let by_id: std::collections::BTreeMap<_, _> = view
        .connectors
        .iter()
        .map(|c| (c.id.to_string(), c))
        .collect();
    for cable in &view.cables {
        let (a, b) = (
            by_id[&cable.connector_a.to_string()],
            by_id[&cable.connector_b.to_string()],
        );
        assert_eq!(
            (&a.connector_type, &a.capacity),
            (&b.connector_type, &b.capacity)
        );
    }
    // Uncabled NICs (the shared-NIC variant's frontend pair) have a domain of their own.
    let cabled: BTreeSet<&str> = native
        .connections
        .iter()
        .flat_map(|c| [c.src_path.as_str(), c.dst_path.as_str()])
        .collect();
    let uncabled: Vec<&str> = native
        .computes
        .iter()
        .flat_map(|c| c.ports.iter().map(|p| p.path.as_str()))
        .filter(|p| !cabled.contains(p))
        .collect();
    for terminal in uncabled {
        assert_eq!(
            native
                .required_reachability_domains
                .values()
                .filter(|d| d.len() == 1 && d[0] == terminal)
                .count(),
            1
        );
    }
}

fn assert_pinned_csv(view: &fabric_model::MaterializedView) {
    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(root().join("examples/reference/ocp/connectivity-map.csv")).unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(&bytes)),
        "00217166a05ea1ce3ff9de4a7ecab7cf0e8c6724bfdfe40f274bc1540ea30b87"
    );
    let mut expected = BTreeSet::new();
    let number = |s: &str| s.parse::<usize>().unwrap();
    for row in std::str::from_utf8(&bytes).unwrap().lines().skip(1) {
        let f = row.trim_end_matches('\r').split(',').collect::<Vec<_>>();
        assert_eq!(f.len(), 11);
        let (a, b, strands) = if f[7] == "server" && f[6].starts_with("be-gpu") {
            let server = number(f[5].strip_prefix("compute-").unwrap()) - 1;
            let (gpu, face) = f[6]
                .strip_prefix("be-gpu")
                .unwrap()
                .split_once("-port")
                .unwrap();
            let nic = [0, 2, 4, 6, 1, 3, 5, 7]
                .iter()
                .position(|g| *g == number(gpu))
                .unwrap();
            let (plane, leaf) = f[8]
                .strip_prefix("be-plane-")
                .unwrap()
                .split_once("-leaf-")
                .unwrap();
            let plane = match plane {
                "a" => 0,
                "b" => 1,
                _ => panic!(),
            };
            assert_eq!(number(face), plane);
            let p = f[9].split('/').collect::<Vec<_>>();
            (
                format!(
                    "DC/HALL/ROW_0/RACK_{}/node{}/nic{}",
                    server / 4,
                    server % 4,
                    nic * 2 + number(face)
                ),
                format!(
                    "DC/HALL/ROW_0/LEAF_RACK_{}/leaf/p{}",
                    (number(leaf) - 1) * 2 + plane,
                    (number(p[1]) - 1) * 2 + number(p[2]) - 1
                ),
                12,
            )
        } else if f[7] == "leaf" && f[10] == "spine" && f[5].starts_with("be-") {
            let (plane, leaf) = f[5]
                .strip_prefix("be-plane-")
                .unwrap()
                .split_once("-leaf-")
                .unwrap();
            let (sp, spine) = f[8]
                .strip_prefix("be-plane-")
                .unwrap()
                .split_once("-spine-")
                .unwrap();
            assert_eq!(sp, plane);
            let plane = match plane {
                "a" => 0,
                "b" => 1,
                _ => panic!(),
            };
            (
                format!(
                    "DC/HALL/ROW_0/LEAF_RACK_{}/leaf/p{}",
                    (number(leaf) - 1) * 2 + plane,
                    number(f[6].strip_prefix("E1/").unwrap()) + 31
                ),
                format!(
                    "DC/HALL/PLANE_{plane}/SPINE_ROW/SPINE_RACK_{}/spine/p{}",
                    number(spine) - 1,
                    number(f[9].strip_prefix("E1/").unwrap()) - 1
                ),
                16,
            )
        } else {
            continue;
        };
        let mut ends = [a, b];
        ends.sort();
        assert!(expected.insert((ends[0].clone(), ends[1].clone(), strands, 30000)));
    }
    assert_eq!(expected.len(), 768);
    assert_eq!(pairs(view), expected);
}
