#![cfg(feature = "verilog")]
//! Native product fixtures verified by analysis (RT-ARCH-809). The physical inventory of each
//! switch (ports, height, part, cages, optics, connectors) is the specification that supplies it
//! (`specifications/configured/hardware-reference.json`, an input); the wiring is the formula of
//! `libraries/topologies/product_reference.v` (face `i` of the host to leaf port `i` by a 2 m
//! cable, leaf port `i + 2` to spine port `i` by an 8 m cable, 12-position MPO fibre); placement
//! uses the top of each 42U rack and the reference hall coordinates. Mutated models and views are rejected by the same
//! check function.
use fabric_model::{FabricDef, MaterializedView, PortDirection};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

use crate::fabric_analysis::{placement_violations, port_use_violations};
use crate::machines_analysis::{manifest_specs, root, spec_rack_units};

const HOST: &str = "DC/HALL/ROW_0/RACK_0/node0";
const LEAF: &str = "DC/HALL/ROW_0/LEAF_RACK_0/leaf";
const SPINE: &str = "DC/HALL/SPINE_ROW/SPINE_RACK_0/spine";
/// Faces of the host; each is cabled to the leaf, and the leaf's next two to the spine.
const FACES: usize = 2;
const HOST_LINK_MM: u64 = 2000;
const SPINE_LINK_MM: u64 = 8000;

struct Hw {
    name: &'static str,
    host_spec: &'static str,
    cable_spec: &'static str,
}

const PRODUCTS: [Hw; 4] = [
    Hw {
        name: "nvidia-sn5600",
        host_spec: "computer.sn5600",
        cable_spec: "fiber.ethernet",
    },
    Hw {
        name: "nvidia-qm9700",
        host_spec: "computer.infiniband",
        cable_spec: "fiber.infiniband",
    },
    Hw {
        name: "arista-7060x6-64pe",
        host_spec: "computer.ethernet",
        cable_spec: "fiber.ethernet",
    },
    Hw {
        name: "cisco-n9364e-sg2-o",
        host_spec: "computer.ethernet",
        cable_spec: "fiber.ethernet",
    },
];

fn terminals(spec: &Value) -> Vec<&Value> {
    spec["terminals"].as_array().unwrap().iter().collect()
}

/// Everything the specification and formulas require of the model and its materialized view.
fn violations(
    hw: &Hw,
    f: &FabricDef,
    view: &MaterializedView,
    specs: &BTreeMap<String, Value>,
) -> Vec<String> {
    let mut bad = placement_violations(f);
    bad.extend(port_use_violations(f));
    let spec = |name: &str| &specs[&format!("configured.hardware.{name}.v1")];
    let leaf_spec = spec(&format!("{}.leaf", hw.name));
    let spine_spec = spec(&format!("{}.spine", hw.name));
    let devices = [
        (HOST, spec(hw.host_spec), false),
        (LEAF, leaf_spec, true),
        (SPINE, spine_spec, true),
    ];
    if (
        f.computes.len(),
        f.switches.len(),
        f.racks.len(),
        f.panels.len(),
    ) != (1, 2, 3, 0)
    {
        bad.push("expected one computer, two switches, three racks and no panels".into());
    }
    // Ports: the terminals of the specification, in order, with its topology hint.
    for (path, s, is_switch) in devices {
        let (ports, part, height) = if is_switch {
            match f.switches.iter().find(|d| d.path == path) {
                Some(d) => (Some(&d.ports), d.part.as_ref(), d.height_u),
                None => (None, None, None),
            }
        } else {
            match f.computes.iter().find(|d| d.path == path) {
                Some(d) => (Some(&d.ports), d.part.as_ref(), d.height_u),
                None => (None, None, None),
            }
        };
        let Some(ports) = ports else {
            bad.push(format!("{path} is missing"));
            continue;
        };
        let t = terminals(s);
        if ports.len() != t.len() {
            bad.push(format!(
                "{path} has {} ports, the specification {}",
                ports.len(),
                t.len()
            ));
        }
        for (p, t) in ports.iter().zip(&t) {
            let want = match t["topology_direction"].as_str() {
                Some("up") => PortDirection::Up,
                Some("down") => PortDirection::Down,
                _ => PortDirection::Fabric,
            };
            if p.path != format!("{path}/{}", t["id"].as_str().unwrap()) || p.direction != want {
                bad.push(format!("{} differs from terminal {}", p.path, t["id"]));
            }
        }
        if height != spec_rack_units(s) {
            bad.push(format!(
                "{path} height {height:?} differs from its specification"
            ));
        }
        let want_part = s["part_number"].as_str();
        if part.map(|p| p.part_number.as_str()) != want_part {
            bad.push(format!(
                "{path} part differs from the specification part number"
            ));
        }
        if f.device_hardware_facts
            .get(path)
            .map(|h| h.specification_id.as_str())
            != s["id"].as_str()
        {
            bad.push(format!("{path} is not built from its specification"));
        }
    }
    // Wiring: faces of the host to leaf ports 0..FACES, leaf ports FACES.. to the spine.
    let mut want: BTreeSet<(String, String, u64)> = BTreeSet::new();
    for i in 0..FACES {
        want.insert((
            format!("{HOST}/nic{i}"),
            format!("{LEAF}/p{i}"),
            HOST_LINK_MM,
        ));
        want.insert((
            format!("{LEAF}/p{}", i + FACES),
            format!("{SPINE}/p{i}"),
            SPINE_LINK_MM,
        ));
    }
    let strands = specs[&format!("configured.hardware.{}.v1", hw.cable_spec)]["cable"]["positions"]
        ["literal"]
        .as_u64()
        .unwrap();
    let mut got = BTreeSet::new();
    for c in &f.connections {
        let mm = c
            .length_nm
            .and_then(|l| l.whole(fabric_model::LengthUnit::Millimeters));
        let mut e = [c.src_path.clone(), c.dst_path.clone()];
        e.sort();
        got.insert((e[0].clone(), e[1].clone(), mm.unwrap_or(0)));
        if u64::from(c.positions) != strands || format!("{:?}", c.medium).to_lowercase() != "fiber"
        {
            bad.push(format!("{} is not a {strands}-position fibre", c.src_path));
        }
    }
    let want_sorted: BTreeSet<_> = want
        .iter()
        .map(|(a, b, mm)| {
            let mut e = [a.clone(), b.clone()];
            e.sort();
            (e[0].clone(), e[1].clone(), *mm)
        })
        .collect();
    if got != want_sorted || f.connections.len() != want.len() {
        bad.push("cables differ from the face/uplink formula".into());
    }
    // The three devices are top-aligned in 42U racks in the two-row reference hall.
    let origins = BTreeMap::from([
        ("DC/HALL/ROW_0/RACK_0", [0.0, 0.0, 0.0]),
        ("DC/HALL/ROW_0/LEAF_RACK_0", [600.0, 0.0, 0.0]),
        ("DC/HALL/SPINE_ROW/SPINE_RACK_0", [0.0, 0.0, 2400.0]),
    ]);
    for (path, s, _) in devices {
        let rack = path.rsplit_once('/').unwrap().0;
        match f.device_rack_placements.get(path) {
            Some(p)
                if p.start_u.checked_add(p.height_u) == Some(43)
                    && Some(p.height_u) == spec_rack_units(s)
                    && p.rack_path == rack => {}
            other => bad.push(format!(
                "{path} placement {other:?} differs from its top-aligned rack placement"
            )),
        }
    }
    if f.device_rack_placements.len() != devices.len() {
        bad.push("the placed device count differs from the reference layout".into());
    }
    for r in &f.racks {
        let units = specs.get(&r.rack_type).and_then(spec_rack_units);
        match (origins.get(r.id.as_str()), &r.position_3d) {
            (Some(mm), Some(p)) if [p.x * 1000.0, p.y * 1000.0, p.z * 1000.0] == *mm => {}
            _ => bad.push(format!("rack {} is not at its authored origin", r.id)),
        }
        for (d, p) in &f.device_rack_placements {
            if p.rack_path == r.id && units.is_none_or(|u| p.start_u + p.height_u - 1 > u) {
                bad.push(format!("{d} does not fit rack {}", r.id));
            }
        }
    }
    if origins.len() != f.racks.len() {
        bad.push("rack count differs from the reference hall layout".into());
    }
    // Optics: the specification's transceivers per device, bound to the partition's faces.
    let mut want_optics = BTreeMap::new();
    for (path, s, _) in devices {
        let parts = s["port_capacity_partitions"].as_array().unwrap();
        for x in s["transceivers"].as_array().unwrap() {
            let part = parts.iter().find(|p| p["id"] == x["partition"]).unwrap();
            let faces: Vec<String> = part["slices"]
                .as_array()
                .unwrap()
                .iter()
                .map(|sl| format!("{path}/{}", sl["terminal"].as_str().unwrap()))
                .collect();
            want_optics.insert(
                format!("{path}/{}", x["id"].as_str().unwrap()),
                (
                    x["catalog_ref"].as_str().map(str::to_owned),
                    x["port_index"].as_u64(),
                    part["form_factor"].as_str().unwrap().to_owned(),
                    part["capacity_bps"].as_u64().unwrap(),
                    faces,
                ),
            );
        }
    }
    let got_optics: BTreeMap<_, _> = f
        .transceivers
        .iter()
        .map(|t| {
            (
                t.id.clone(),
                (
                    t.catalog_ref.clone(),
                    t.port_index.map(u64::from),
                    t.form_factor.clone().unwrap_or_default(),
                    t.capacity_bps,
                    t.connector_ids.clone(),
                ),
            )
        })
        .collect();
    if got_optics != want_optics {
        bad.push("installed optics differ from the specification transceivers".into());
    }
    if f.transceivers
        .iter()
        .any(|t| t.bind_port != t.connector_ids[0])
    {
        bad.push("an optic is not bound to its first face".into());
    }
    // Every cabled port sits on a cage that carries an installed optic.
    let faces: BTreeSet<&String> = f
        .transceivers
        .iter()
        .flat_map(|t| &t.connector_ids)
        .collect();
    for c in &f.connections {
        for end in [&c.src_path, &c.dst_path] {
            if !faces.contains(end) {
                bad.push(format!("cabled port {end} has no optic"));
            }
        }
    }
    // The materialized view: partitions of each device, connectors and cables of the specification.
    for (path, s, _) in devices {
        let Some(d) = view.devices.iter().find(|d| d.path == path) else {
            bad.push(format!("view lacks {path}"));
            continue;
        };
        let Some(facts) = d.hardware_facts.as_ref() else {
            bad.push(format!("{path} has no hardware facts"));
            continue;
        };
        if facts.inventory_complete || facts.capacity_bytes.is_some() || d.position.is_some() {
            bad.push(format!("{path} claims an unknown hardware fact"));
        }
        let want: Vec<_> = s["port_capacity_partitions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                (
                    format!("{path}/{}", p["id"].as_str().unwrap()),
                    p["form_factor"].as_str().unwrap().to_owned(),
                    p["capacity_bps"].as_u64().unwrap(),
                    p["slices"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|sl| {
                            (
                                format!("{path}/{}", sl["terminal"].as_str().unwrap()),
                                sl["capacity_bps"].as_u64().unwrap(),
                            )
                        })
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        let got: Vec<_> = facts
            .port_capacity_partitions
            .iter()
            .map(|p| {
                (
                    p.id.clone(),
                    p.form_factor.clone(),
                    p.capacity_bps,
                    p.slices
                        .iter()
                        .map(|s| (s.terminal.clone(), s.capacity_bps))
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        if got != want
            || facts
                .port_capacity_partitions
                .iter()
                .any(|p| p.lane_mapping_unknown.is_empty())
        {
            bad.push(format!("{path} partitions differ from the specification"));
        }
        if d.part.as_ref().map(|p| p.part_number.as_str()) != s["part_number"].as_str() {
            bad.push(format!("{path} view part differs from the specification"));
        }
    }
    let cabled: BTreeSet<&String> = f
        .connections
        .iter()
        .flat_map(|c| [&c.src_path, &c.dst_path])
        .collect();
    let connector_ports: BTreeSet<&String> = view
        .connectors
        .iter()
        .filter_map(|c| c.bind_port.as_ref())
        .collect();
    if connector_ports != cabled || view.connectors.len() != 2 * f.connections.len() {
        bad.push("connectors are not exactly the cabled ports".into());
    }
    let connector_type = spec(&format!("{}.leaf", hw.name))["terminals"][0]["connector"]
        .as_str()
        .unwrap();
    if view
        .connectors
        .iter()
        .any(|c| c.connector_type != connector_type || u64::from(c.capacity) != strands)
    {
        bad.push("a connector differs from the terminal connector type".into());
    }
    let mut cable_lengths: Vec<u64> = view
        .cables
        .iter()
        .map(|c| (c.length_m.unwrap_or(0.0) * 1000.0).round() as u64)
        .collect();
    cable_lengths.sort();
    let mut want_lengths: Vec<u64> = want.iter().map(|w| w.2).collect();
    want_lengths.sort();
    if cable_lengths != want_lengths
        || view
            .cables
            .iter()
            .any(|c| u64::from(c.strand_count) != strands)
    {
        bad.push("view cables differ from the formula".into());
    }
    let ends: BTreeSet<(String, String)> = view
        .cables
        .iter()
        .map(|c| {
            let port = |id: &fabric_model::connector_id::ConnectorId| {
                view.connectors
                    .iter()
                    .find(|k| k.id == *id)
                    .and_then(|k| k.bind_port.clone())
                    .unwrap_or_default()
            };
            let mut e = [port(&c.connector_a), port(&c.connector_b)];
            e.sort();
            (e[0].clone(), e[1].clone())
        })
        .collect();
    let want_ends: BTreeSet<_> = want_sorted
        .iter()
        .map(|(a, b, _)| (a.clone(), b.clone()))
        .collect();
    if ends != want_ends {
        bad.push("view cable endpoints differ from the formula".into());
    }
    bad
}

type Mutation = (
    &'static str,
    Box<dyn Fn(&mut FabricDef, &mut MaterializedView)>,
);

fn mutations() -> Vec<Mutation> {
    vec![
        (
            "cable removed",
            Box::new(|f, _| {
                f.connections.pop();
            }),
        ),
        (
            "cable endpoints swapped",
            Box::new(|f, _| {
                let a = f.connections[0].dst_path.clone();
                f.connections[0].dst_path = f.connections[1].dst_path.clone();
                f.connections[1].dst_path = a;
            }),
        ),
        (
            "view cable endpoints permuted",
            Box::new(|_, v| {
                let first = v.cables[0].connector_a.clone();
                v.cables[0].connector_a = v.cables[1].connector_a.clone();
                v.cables[1].connector_a = first;
            }),
        ),
        (
            "wrong cable length",
            Box::new(|f, _| {
                f.connections[0].length_nm = f.connections[0]
                    .length_nm
                    .map(|l| l.checked_add(l).unwrap())
            }),
        ),
        (
            "wrong strands",
            Box::new(|f, _| f.connections[0].positions = 8),
        ),
        (
            "switch port dropped",
            Box::new(|f, _| {
                f.switches[0].ports.pop();
            }),
        ),
        (
            "wrong switch height",
            Box::new(|f, _| f.switches[0].height_u = Some(3)),
        ),
        (
            "wrong part number",
            Box::new(|f, _| {
                f.switches[0].part.as_mut().unwrap().part_number = "OTHER-EXACT-PART".into()
            }),
        ),
        (
            "wrong part number in the view",
            Box::new(|_, v| {
                v.devices
                    .iter_mut()
                    .find(|d| d.part.is_some())
                    .unwrap()
                    .part
                    .as_mut()
                    .unwrap()
                    .part_number = "OTHER-EXACT-PART".into()
            }),
        ),
        (
            "port direction",
            Box::new(|f, _| f.computes[0].ports[0].direction = PortDirection::Fabric),
        ),
        (
            "slot moved",
            Box::new(|f, _| {
                f.device_rack_placements
                    .values_mut()
                    .next()
                    .unwrap()
                    .start_u += 1
            }),
        ),
        (
            "rack moved",
            Box::new(|f, _| f.racks[0].position_3d.as_mut().unwrap().x += 0.1),
        ),
        (
            "optic removed",
            Box::new(|f, _| {
                f.transceivers.pop();
            }),
        ),
        (
            "optic catalog",
            Box::new(|f, _| f.transceivers[0].catalog_ref = Some("OTHER-CATALOG".into())),
        ),
        (
            "optic cage",
            Box::new(|f, _| f.transceivers[0].port_index = Some(99)),
        ),
        (
            "optic faces swapped",
            Box::new(|f, _| f.transceivers[0].connector_ids.reverse()),
        ),
        (
            "partition capacity",
            Box::new(|_, v| {
                let d = v.devices.iter_mut().find(|d| d.part.is_some()).unwrap();
                d.hardware_facts.as_mut().unwrap().port_capacity_partitions[0].capacity_bps /= 2;
            }),
        ),
        (
            "connector type",
            Box::new(|_, v| v.connectors[0].connector_type = "LcDuplex".into()),
        ),
        (
            "claimed complete inventory",
            Box::new(|_, v| {
                v.devices[0]
                    .hardware_facts
                    .as_mut()
                    .unwrap()
                    .inventory_complete = true
            }),
        ),
    ]
}

#[test]
fn native_product_fixtures_follow_their_specifications_and_wiring_formula() {
    for hw in &PRODUCTS {
        let dir = root().join(format!("examples/designs/hardware-{}", hw.name));
        let compiled = crate::phys::build(&dir.join("design.v"))
            .unwrap_or_else(|e| panic!("native hardware project {} must compile: {e:#}", hw.name));
        let view =
            fabric_engine::materialization::materialize(&compiled.fabric, Default::default())
                .unwrap();
        let specs = manifest_specs(&dir.join("design.json"));
        let clean = violations(hw, &compiled.fabric, &view, &specs);
        assert!(clean.is_empty(), "{}: {clean:?}", hw.name);
        for (name, mutate) in mutations() {
            let (mut f, mut v) = (compiled.fabric.clone(), view.clone());
            mutate(&mut f, &mut v);
            assert!(
                !violations(hw, &f, &v, &specs).is_empty(),
                "{}: mutation `{name}` was not rejected",
                hw.name
            );
        }
        assert_eq!(view.transceivers.len(), FACES * 2);
        assert!(fabric_trust::validate_materialized(&compiled.fabric, &view).is_empty());

        for mutation in ["catalog", "part", "face", "cage", "missing", "label"] {
            let copy = compiled.clone_archive();
            {
                let db = rusqlite::Connection::open(
                    copy.path().join(fabric_engine::model_store::MODEL_FILE),
                )
                .unwrap();
                let (spec_id, raw): (String, String) = db
                    .query_row(
                        "SELECT id, value FROM component_specification WHERE value LIKE '%\"transceivers\"%' ORDER BY id LIMIT 1",
                        [],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .unwrap();
                let mut spec: Value = serde_json::from_str(&raw).unwrap();
                match mutation {
                    "catalog" => {
                        spec["transceivers"][0]["catalog_ref"] = serde_json::json!("OTHER-CATALOG")
                    }
                    "part" => spec["part_number"] = serde_json::json!("OTHER-PART"),
                    "face" => {
                        let slices = spec["port_capacity_partitions"][0]["slices"]
                            .as_array_mut()
                            .unwrap();
                        slices.reverse();
                    }
                    "cage" => spec["transceivers"][0]["port_index"] = serde_json::json!(99),
                    "missing" => {
                        spec["transceivers"].as_array_mut().unwrap().pop();
                    }
                    "label" => {
                        spec["transceivers"][0]["port_label"] =
                            serde_json::json!("changed persisted label")
                    }
                    _ => unreachable!(),
                }
                db.execute(
                    "UPDATE component_specification SET value = ?1 WHERE id = ?2",
                    rusqlite::params![serde_json::to_string(&spec).unwrap(), spec_id],
                )
                .unwrap();
            }
            assert!(
                fabric_engine::model_store::physical::open_archive(copy.path()).is_err(),
                "unresealed {mutation} accepted"
            );
            crate::phys::reseal(copy.path());
            let (_seal, db) =
                fabric_engine::model_store::physical::open_archive(copy.path()).unwrap();
            assert!(
                fabric_engine::model_store::physical::load_primary(&db).is_err(),
                "resealed {mutation} accepted"
            );
        }

        compiled.assert_round_trip();
    }
}
