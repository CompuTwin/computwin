use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::PathBuf,
};

pub(crate) fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}
// Independent rectangular-grid oracle: coordinates come only from the unique
// ingress and directional edges, never instance spelling or component ordering.
pub(crate) fn check_meshes(topology: &Value, expected: usize) -> Result<(), String> {
    let mut chips = 0;
    for instance in topology["instances"].as_array().unwrap() {
        let parts: BTreeMap<&str, &Value> = instance["topology"]["components"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| (c["id"].as_str().unwrap(), c))
            .collect();
        let links = instance["topology"]["links"].as_array().unwrap();
        for chip in parts.values().filter(|c| c["kind"] == "cpu_package") {
            chips += 1;
            let id = chip["id"].as_str().unwrap();
            let cores: BTreeSet<&str> = parts
                .values()
                .filter(|c| c["kind"] == "core" && c["parent_component"] == id)
                .map(|c| c["id"].as_str().unwrap())
                .collect();
            let banks: BTreeSet<&str> = parts
                .values()
                .filter(|c| c["kind"] == "memory_chip" && c["parent_component"] == id)
                .map(|c| c["id"].as_str().unwrap())
                .collect();
            if cores.len() != 128 || banks.len() != 128 {
                return Err("chip population".into());
            }
            if chip["parent_component"]
                .as_str()
                .and_then(|p| parts.get(p))
                .is_none_or(|p| p["kind"] != "board")
            {
                return Err("chip board parent".into());
            }
            let mut adjacent = BTreeMap::new();
            let mut mapped_banks = BTreeSet::new();
            let mut ingress = BTreeSet::new();
            for link in links {
                for end in ["from", "to"] {
                    let e = &link[end];
                    if e["port"] == "ingress" && cores.contains(e["component"].as_str().unwrap()) {
                        ingress.insert(e["component"].as_str().unwrap());
                    }
                }
            }
            for edge in parts
                .values()
                .filter(|c| c["parent_component"] == id && c["kind"] == "internal_link")
            {
                let eid = edge["id"].as_str().unwrap();
                let ends: Vec<&Value> = links
                    .iter()
                    .filter_map(|l| {
                        if l["from"]["component"] == eid && l["to"]["component"] != eid {
                            Some(&l["to"])
                        } else if l["to"]["component"] == eid && l["from"]["component"] != eid {
                            Some(&l["from"])
                        } else {
                            None
                        }
                    })
                    .collect();
                if ends.len() != 2 {
                    return Err("edge attachment".into());
                }
                let a = (
                    ends[0]["component"].as_str().unwrap(),
                    ends[0]["port"].as_str().unwrap(),
                );
                let b = (
                    ends[1]["component"].as_str().unwrap(),
                    ends[1]["port"].as_str().unwrap(),
                );
                if edge["specification_id"] == "riscv.mesh128.bank-link.v1" {
                    let (core, bank) = if cores.contains(a.0) { (a, b) } else { (b, a) };
                    if !cores.contains(core.0)
                        || !banks.contains(bank.0)
                        || core.1 != "memory"
                        || bank.1 != "memory"
                        || !mapped_banks.insert(bank.0)
                        || parts[bank.0]["capacity_bytes"] != 32768
                    {
                        return Err("local bank mapping".into());
                    }
                    if adjacent.insert((core.0, "memory"), bank.0).is_some() {
                        return Err("duplicate core bank".into());
                    }
                } else {
                    if !cores.contains(a.0)
                        || !cores.contains(b.0)
                        || !matches!(
                            (a.1, b.1),
                            ("east", "west")
                                | ("west", "east")
                                | ("north", "south")
                                | ("south", "north")
                        )
                    {
                        return Err("mesh direction".into());
                    }
                    if adjacent.insert(a, b.0).is_some() || adjacent.insert(b, a.0).is_some() {
                        return Err("duplicate mesh port".into());
                    }
                }
            }
            if ingress.len() != 1 || mapped_banks.len() != 128 {
                return Err("ingress or bank coverage".into());
            }
            let entry = *ingress.first().unwrap();
            let mut coords = BTreeMap::from([(entry, (0i32, 0i32))]);
            let mut queue = VecDeque::from([entry]);
            while let Some(core) = queue.pop_front() {
                let (x, y) = coords[core];
                for (port, dx, dy) in [
                    ("east", 1, 0),
                    ("west", -1, 0),
                    ("north", 0, 1),
                    ("south", 0, -1),
                ] {
                    let next = (x + dx, y + dy);
                    let inside = (0..16).contains(&next.0) && (0..8).contains(&next.1);
                    match adjacent.get(&(core, port)) {
                        Some(peer) if inside => {
                            if let Some(old) = coords.get(peer) {
                                if *old != next {
                                    return Err("inconsistent mesh coordinates".into());
                                }
                            } else {
                                coords.insert(peer, next);
                                queue.push_back(peer);
                            }
                        }
                        None if !inside => {}
                        _ => return Err("missing or extra mesh edge".into()),
                    }
                }
            }
            if coords.len() != 128 || coords.values().collect::<BTreeSet<_>>().len() != 128 {
                return Err("mesh coverage".into());
            }
        }
    }
    if chips != expected {
        return Err("chip count".into());
    }
    Ok(())
}

// The generic engine allows disconnected internal components. This execution
// profile additionally requires every chip's authored host anchor to have the
// exact bridge -> root -> NIC attachment chain; membership is not connectivity.
pub(crate) fn check_host_paths(topology: &Value) -> Result<(), String> {
    for instance in topology["instances"].as_array().unwrap() {
        let parts: BTreeMap<&str, &Value> = instance["topology"]["components"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| (c["id"].as_str().unwrap(), c))
            .collect();
        let links = instance["topology"]["links"].as_array().unwrap();
        let mut attachment: BTreeMap<(&str, &str), (&str, &str)> = BTreeMap::new();
        for edge in parts.values().filter(|c| c["kind"] == "internal_link") {
            let id = edge["id"].as_str().unwrap();
            let ends: Vec<_> = links
                .iter()
                .filter_map(|l| {
                    if l["from"]["component"] == id && l["to"]["component"] != id {
                        Some(&l["to"])
                    } else if l["to"]["component"] == id && l["from"]["component"] != id {
                        Some(&l["from"])
                    } else {
                        None
                    }
                })
                .collect();
            if ends.len() != 2 {
                return Err("transport link attachment count".into());
            }
            let a = (
                ends[0]["component"].as_str().unwrap(),
                ends[0]["port"].as_str().unwrap(),
            );
            let b = (
                ends[1]["component"].as_str().unwrap(),
                ends[1]["port"].as_str().unwrap(),
            );
            if attachment.insert(a, b).is_some() || attachment.insert(b, a).is_some() {
                return Err("transport terminal attached twice".into());
            }
        }
        for chip in parts.values().filter(|c| c["kind"] == "cpu_package") {
            let id = chip["id"].as_str().unwrap();
            let board = chip["parent_component"].as_str().unwrap();
            let anchors: Vec<_> = parts
                .values()
                .filter(|c| c["kind"] == "core" && c["parent_component"] == id)
                .filter_map(|c| attachment.get(&(c["id"].as_str().unwrap(), "ingress")))
                .collect();
            if anchors.len() != 1 {
                return Err("transport anchor count".into());
            }
            let bridge = *anchors[0];
            if bridge.1 != "host"
                || parts[bridge.0]["kind"] != "pcie_bridge"
                || parts[bridge.0]["parent_component"] != board
            {
                return Err("transport host bridge".into());
            }
            let root = attachment
                .get(&(bridge.0, "pcie"))
                .ok_or("transport missing chip-to-root attachment")?;
            if !matches!(root.1, "chip0" | "chip1")
                || parts[root.0]["kind"] != "pcie_root_complex"
                || parts[root.0]["parent_component"] != board
            {
                return Err("transport PCIe root attachment".into());
            }
            let nic = attachment
                .get(&(root.0, "nic"))
                .ok_or("transport missing root-to-NIC attachment")?;
            if nic.1 != "pcie"
                || parts[nic.0]["kind"] != "nic"
                || parts[nic.0]["parent_component"] != board
            {
                return Err("transport NIC attachment".into());
            }
            if !instance["bindings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|b| b["endpoint"]["component"] == nic.0 && b["endpoint"]["port"] == "network0")
            {
                return Err("transport missing NIC fabric binding".into());
            }
        }
    }
    Ok(())
}
